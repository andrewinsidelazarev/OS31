"""Нормализатор службы звука: тихие и громкие записи звучат с одной громкостью, а сам звук не портится."""
import re
import unittest

import numpy as np

from bench import A, AudioTest, Headphones, Player, SHIFT
from ffmpeg import ffmpeg

RATE = 48000
SONG, READY = A["EVEN_SONG"], A["EVEN_READY"]


def loudness(sound: np.ndarray, rate: int = RATE) -> float:
    """Громкость на слух, LUFS, — как её считает ffmpeg."""
    raw = sound.astype("<f4").tobytes()
    text = ffmpeg("-f", "f32le", "-ar", rate, "-ac", 2, "-i", "-", "-af", "ebur128=metadata=1,ametadata=print:key=lavfi.r128.I:file=-", "-f", "null", "-", data=raw)
    return float(re.findall(rb"r128\.I=(-?[\d.]+)", text)[-1])


def music(seconds: float, loud: float, rate: int = RATE, seed: int = 1, dense: bool = False) -> np.ndarray:
    """Похоже на музыку: аккорды с ударами. `loud` — самый громкий отсчёт; `dense` — сжата, как пишут теперь: громкая вся."""
    at, random = np.arange(int(seconds * rate)) / rate, np.random.default_rng(seed)
    sides = []
    for shift in (0, 1):
        sound = sum(np.sin(2 * np.pi * hertz * at + shift) / (n + 1) for n, hertz in enumerate((110, 277, 554, 1318, 3520)))
        sides.append(sound * (.35 + .65 * np.exp(-6 * (at % .5))) + random.normal(0, .05, len(at)))
    sound = np.stack(sides, 1)
    if dense:
        sound = np.tanh(sound * 1.5)
    return (np.round(sound * loud / np.abs(sound).max() * 2 ** 20) / 2 ** 20).astype("<f4")      # столько разрядов служба передаёт без потерь


def decibels(new: np.ndarray, old: np.ndarray) -> float:
    return 20 * np.log10(np.sqrt((new ** 2).mean() / (old ** 2).mean()))


class EvenTest(AudioTest):
    def setUp(self) -> None:
        super().setUp()
        self.out = Headphones(rate=RATE)
        self.person.ask("VOLUME", self.out.number, 100)

    def player(self, on: int | None = 1, flags: int = SONG, rate: int = RATE, kind: str = "F32") -> Player:
        player = Player(rate=rate, kind=kind, ms=1500)
        if on is not None:
            player.ask("EVEN", player.number, on, flags)
        return player

    def feed(self, player: Player, sound: np.ndarray, seconds: float | None = None, events: dict | None = None) -> np.ndarray:
        """Играть, как проигрыватель: запас всегда полон. `events` — что сделать, когда отдано столько кадров. Ответ — что вышло, с первого кадра."""
        data, size, gone, out = sound.tobytes(), sound[:1].nbytes, 0, []
        events, wanted = dict(events or {}), int((len(sound) / player.rate if seconds is None else seconds) * RATE) + SHIFT
        while sum(map(len, out)) < wanted:
            stop = min([at for at in events if at * size >= gone], default=len(sound)) * size
            if gone == stop and stop // size in events:
                events.pop(stop // size)()
                continue
            if gone < stop:
                gone += player.write(data[gone:min(stop, gone + 48000 // size * size)], now=True) * size
            if gone * 1.0 / size < min(len(sound), player.rate * 1.2):
                continue                                                                # сначала накопить
            raw = self.out.call(self.out.link, A["PULL"], self.out.number, 0, room=480 * 8)[1]
            out.append(np.frombuffer(raw, "<i4").reshape(-1, 2) / 2 ** 31)
        return np.concatenate(out)[SHIFT:wanted]

    def even(self) -> int:
        return self.person.streams()[0]["even"]

    def test_one_loudness(self) -> None:
        """Записи, у которых громкость разная в восемь раз, к концу звучат почти одинаково — и так громко, как задумано."""
        found = []
        for loud in (.15, .3, .95):
            with self.subTest(loud=loud):
                sound = music(18, loud, dense=loud > .9)
                player = self.player()
                out = self.feed(player, sound)
                own, new = loudness(sound), loudness(out[-5 * RATE:])
                wanted = min(max(-12 - own, -12), 12, -.45 - 20 * np.log10(loud) if own < -12 else 99)
                self.assertLess(abs(new - own - wanted), .6, (own, new))
                self.assertLess(abs(self.even() - wanted), 1)
                found.append(new)
                player.stop()
        self.assertLess(max(found) - min(found), 4)                                     # было около 20

    def test_measure(self) -> None:
        """Громкость меряется как у всех: басы слышны хуже, тишина и тихие места не в счёт. Частота и вид отсчётов ничего не меняют."""
        at = np.arange(12 * RATE) / RATE
        bass = np.stack([np.sin(2 * np.pi * 45 * at)] * 2, 1) * .7
        high = np.stack([np.sin(2 * np.pi * 5000 * at)] * 2, 1) * .5
        holes = music(12, .9) * (at % 4 < 2)[:, None]
        quiet = music(12, .9) * np.where(at % 4 < 2, 1, .03)[:, None]
        for name, sound in dict(bass=bass, high=high, holes=holes, quiet=quiet).items():
            with self.subTest(name):
                player = self.player()
                self.feed(player, sound.astype("<f4"))
                wanted = np.clip(-12 - loudness(sound), -12, 12)
                self.assertLess(abs(self.even() - min(wanted, max(-.45 - 20 * np.log10(np.abs(sound).max()), 0))), 1.1, wanted)
                player.stop()
        for rate, kind in ((44100, "S16"), (22050, "S16+MONO"), (96000, "S32")):
            with self.subTest(rate=rate):
                sound = music(8, .9, rate)
                if "MONO" in kind:
                    sound = np.repeat(sound[:, :1], 2, 1)
                raw = (sound[:, :1] if "MONO" in kind else sound) * (32767 if "16" in kind else 2 ** 31 - 256)
                player = self.player(rate=rate, kind=kind)
                self.feed(player, raw.astype("<i2" if "16" in kind else "<i4"))
                self.assertLess(abs(self.even() - (-12 - loudness(sound, rate))), 1.1)
                player.stop()

    def test_sudden(self) -> None:
        """В тихой песне — громкий удар. Громкость убавлена заранее: верхушка не срезана, и ограничителю делать нечего."""
        sound = music(12, .1)
        hit = slice(9 * RATE, 9 * RATE + 9600)
        sound[hit] = music(.2, .97)
        out = self.feed(self.player(), sound)
        self.assertGreater(decibels(out[8 * RATE - 4800:8 * RATE], sound[8 * RATE - 4800:8 * RATE]), 5)
        self.assertLess(np.abs(out).max(), 1)
        gains = [decibels(out[at:at + 480], sound[at:at + 480]) for at in range(0, len(sound) - 480, 480)]
        self.assertLess(gains[900], .4)                                                 # к удару усиления уже нет
        self.assertLess(np.abs(np.diff(gains[5:])).max(), .35)                          # и всюду громкость менялась плавно

    def test_last_hit(self) -> None:
        """Громкий удар — последнее, что есть в песне; а у той, что за ней, усиление своё."""
        song = music(6.05, .1)
        song[-2000:] = music(2000 / RATE, .97)
        player = self.player()
        end = len(song)
        out = self.feed(player, np.concatenate((song, song)), events={end: lambda: player.ask("EVEN", player.number, 1, SONG)})
        for hit in (slice(end - 2000, end), slice(2 * end - 2000, 2 * end)):
            self.assertLess(np.abs(out[hit]).max(), .98)
            self.assertLess(np.ptp([decibels(out[at:at + 400], np.concatenate((song, song))[at:at + 400]) for at in range(hit.start, hit.stop, 400)]), .1)

    def test_inside(self) -> None:
        """Тихое место внутри песни остаётся тихим: громкость не «дышит»."""
        sound = music(20, .9)
        sound[10 * RATE:15 * RATE] *= .1
        out = self.feed(self.player(), sound)
        inside, around = slice(12 * RATE, 14 * RATE), slice(8 * RATE, 10 * RATE)
        self.assertLess(abs(decibels(out[inside], out[around]) + 20), 1)

    def test_switch(self) -> None:
        """Кнопка слышна сразу, хотя наперёд прислано больше секунды. Выключенный нормализатор не меняет ни одного отсчёта."""
        sound, marks = music(12, .95, dense=True), {}
        player = self.player()
        turn = lambda on: lambda: marks.setdefault(on, (player.state()["heard"], player.ask("EVEN", player.number, on, 0)))[0]       # noqa: E731
        out = self.feed(player, sound, events={6 * RATE: turn(0), 9 * RATE: turn(1)})
        off, on = marks[0][0], marks[1][0]
        self.assertLess(off, 5 * RATE)
        gain = lambda at: decibels(out[at:at + 4800], sound[at:at + 4800])              # noqa: E731
        self.assertLess(gain(off - 9600), -1)
        self.assertTrue(np.array_equal(out[off + 2400:on - 2400].astype("<f4"), sound[off + 2400:on - 2400]))
        self.assertLess(abs(gain(on + 2400) - gain(off - 9600)), .5)
        player.stop()
        for on, flags in ((None, 0), (0, SONG), (1, SONG | READY)):                     # не просили; выключен; громкость уже подобрана
            with self.subTest(on=on, flags=flags):
                player = self.player(on, flags)
                self.assertTrue(np.array_equal(self.feed(player, sound[:3 * RATE]).astype("<f4"), sound[:3 * RATE]))
                self.assertEqual(self.even(), 0)
                player.stop()

    def test_next_song(self) -> None:
        """Вторая песня идёт за первой без паузы, но громкость у неё своя — с первого же мига."""
        loud, quiet = music(8, .95, dense=True), music(8, .15, seed=2)
        player = self.player()
        say = lambda flags: lambda: player.ask("EVEN", player.number, 1, flags)         # noqa: E731
        both = np.concatenate((loud, quiet, loud))
        out = self.feed(player, both, events={8 * RATE: say(SONG), 16 * RATE: say(SONG | READY)})
        gain = lambda second: decibels(out[int(second * RATE):int((second + .3) * RATE)], both[int(second * RATE):int((second + .3) * RATE)])     # noqa: E731
        self.assertLess(gain(7.6), -1)
        self.assertGreater(gain(8.1), 2)
        self.assertGreater(gain(15), 6)
        self.assertTrue(np.array_equal(out[16 * RATE:].astype("<f4"), both[16 * RATE:]))   # с первого же кадра: прежнее усиление оглушило бы

    def test_seek(self) -> None:
        """Перемотали — громкость песни уже известна, и заново её не подбирают."""
        sound = music(12, .15)
        player = self.player()
        self.feed(player, sound)
        known = self.even()
        self.assertGreater(known, 7)
        player.ask("FLUSH", player.number)
        out = self.feed(player, sound[:3 * RATE])
        self.assertLess(abs(decibels(out[4800:9600], sound[4800:9600]) - known), 1)

    def test_silence(self) -> None:
        player = self.player()
        self.assertEqual(np.abs(self.feed(player, np.zeros((3 * RATE, 2), "<f4"))).max(), 0)
        self.assertEqual(self.even(), 0)

    def test_mistakes(self) -> None:
        player, other = self.player(None), self.player(None)
        self.refused("BAD_VALUE", player.ask, "EVEN", player.number, 2)
        self.refused("BAD_VALUE", player.ask, "EVEN", player.number, 1, 4)
        self.refused("NOT_FOUND", player.ask, "EVEN", other.number, 1)


if __name__ == "__main__":
    unittest.main()
