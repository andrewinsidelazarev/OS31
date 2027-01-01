"""Модуль midi: ноты из файла MIDI играет банк инструментов SoundFont.

Звук сверен с проигрывателем MIDI.ELF для платы ESP32-S3 (он построен на TinySoundFont): на 180 настоящих песнях с четырьмя банками и на
сочинённых здесь. Эффекты — реверберация, хор, эхо — и общая громкость сделаны заново. Самой программы и песен в репозитории нет, поэтому здесь
лежат ОТПЕЧАТКИ звука — `miditunes.json`. Новые отпечатки (после сверки с эталоном!):

  python test_midi.py --new
"""
import random
import struct
import sys
import unittest

import miditunes
from bench import ABOUT, HERE, LEVELS, MusicTest, PrintsTest, about, np, renew
from host import ABI, OsError
from miditunes import Track, song
from test_ay import RATE, loudest, power

BANK = "/sys/SYSTEM31/SOUNDFONTS/bank.sf2"
MIDI, WAIT = ABI["SOUND_MIDI"], ABI["SOUND_WAIT"]


def note(key: int = 69, long: int = 1920, force: int = 100, **more) -> bytes:
    """Одна нота. Доля — полсекунды, в ней 480 шагов."""
    track = Track()
    track.note(0, long, key, force)
    return song(track, **more)


class Synth:
    """Синтезатор карты: что он услышал и как теперь стоят его ручки. Начинает со сброса в General MIDI."""

    def __init__(self) -> None:
        self.told: list[tuple[int, bytes]] = []                                         # (мс, сообщение)
        self.special: list[bytes] = []
        self.hands = [{7: 100, 10: 64, 11: 127, 91: 40} for _ in range(16)]
        self.programs, self.bends, self.press = [0] * 16, [8192] * 16, [0] * 16
        self.chosen, self.parameters = [(False, 127, 127)] * 16, [{} for _ in range(16)]
        self.notes: set = set()

    def hear(self, at: int, one: bytes) -> None:
        self.told.append((at, one))
        kind, channel = one[0] >> 4, one[0] & 15
        if one[0] == 0xF0:
            assert one[-1] == 0xF7 and not any(b & 0x80 for b in one[1:-1]), one.hex()
            self.special.append(one)
            return
        assert len(one) == (2 if kind in (0xC, 0xD) else 3) and not any(b & 0x80 for b in one[1:]), one.hex()
        if kind in (8, 9):
            (self.notes.add if kind == 9 and one[2] else self.notes.discard)((channel, one[1]))
        elif kind == 0xC:
            self.programs[channel] = one[1]
        elif kind == 0xD:
            self.press[channel] = one[1]
        elif kind == 0xE:
            self.bends[channel] = one[1] | one[2] << 7
        elif kind == 0xB:
            number, value = one[1:]
            own, high, low = self.chosen[channel]
            if number in (6, 38):
                if (high, low) != (127, 127):
                    self.parameters[channel].setdefault((own, high, low), [0, 0])[number == 38] = value
            elif 98 <= number <= 101:
                self.chosen[channel] = (number < 100, value, low) if number & 1 else (number < 100, high, value)
            elif number == 121:
                for hand in (1, 64, 65, 66, 67):
                    self.hands[channel].pop(hand, None)
                self.hands[channel][11], self.bends[channel], self.press[channel], self.chosen[channel] = 127, 8192, 0, (False, 127, 127)
            elif number >= 120:
                self.notes = {note for note in self.notes if note[0] != channel}
            elif number not in (96, 97):
                self.hands[channel][number] = value

    def state(self) -> tuple:
        """Как стоят ручки: только то, что повёрнуто не как обычно."""
        hands = [{number: value for number, value in one.items() if value or number in (7, 10, 11, 91)} for one in self.hands]
        usual = lambda number: (2, 0) if number == (False, 0, 0) else (64, 0)
        parameters = [{number: tuple(value) for number, value in one.items() if tuple(value) != usual(number)} for one in self.parameters]
        return list(zip(hands, self.programs, self.bends, self.press, self.chosen, parameters))


class CardBench(MusicTest):
    """Песню играет синтезатор карты Evo: модуль отдаёт ему ноты."""
    MODULES = ("midi",)
    CARD = ABI["EVO_CARD_MIDI"]

    def card(self, data: bytes, song: int = 0):
        return self.open("a.mid", data, mode="CHIPS", cards=self.CARD, song=song)

    def listen(self, one, most: int = 1 << 30, synth: Synth | None = None, start: int = 0) -> tuple[Synth, int]:
        """Прочесть песню. Ответ — синтезатор и сколько прошло мс."""
        synth, units, message = synth or Synth(), 0, b""
        raw = self.read(one, most)
        self.assertEqual(len(raw) % 4, 0)
        for at in range(0, len(raw), 4):
            chip, *three = raw[at:at + 4]
            if chip == WAIT:
                self.assertFalse(message, "ждут посреди сообщения")
                units += int.from_bytes(bytes(three), "little")
            else:
                self.assertIn(chip - MIDI, (1, 2, 3))
                message += bytes(three[:chip - MIDI])
                if message[0] != 0xF0 or message[-1] == 0xF7:
                    synth.hear(start + units * 1000 // one.rate, message)
                    message = b""
        return synth, start + units * 1000 // one.rate


class SynthCardTest(CardBench, PrintsTest):
    def test_notes(self) -> None:
        """Ноты и ручки доходят как есть и вовремя, а банк инструментов не нужен."""
        track = Track()
        track.tempo(0, 120)
        track.add(0, 0xC0, 24)
        track.turn(0, (7, 90), (7, 90), (10, 20))                                       # повтор не нужен
        track.note(480, 480, 60, 111)
        track.bend(960, 9000)
        track.add(1200, 0xD0, 55)
        track.add(1200, 0xA0, 60, 5)                                                    # давления на одну клавишу синтезатор не знает
        track.note(1440, 100000, 72, 50, channel=9)                                     # эту отпускают после конца
        one = self.card(song(track))
        self.assertEqual((one.format, one.cards, one.voices, one.instruments, one.chip, one.sample), ("midi", self.CARD, 2, 2, "SAM2695", 0))
        self.assertEqual(self.open("a.mid", song(track), mode="ABOUT").cards, self.CARD)
        synth, end = self.listen(one)
        self.assertEqual(synth.told[:2], [(0, b"\xB0\x0B\x5A"), (0, b"\xB9\x0B\x5A")])     # запас громкости: 90 вместо 127
        self.assertEqual(synth.told[2:11], [(0, b"\xC0\x18"), (0, b"\xB0\x07\x5A"), (0, b"\xB0\x0A\x14"), (500, b"\x90\x3C\x6F"), (1000, b"\x80\x3C\x40"),
                                          (1000, b"\xE0\x28\x46"), (1250, b"\xD0\x37"), (1500, b"\x99\x48\x32"), (1500 + 104166, b"\x89\x48\x40")])
        self.assertFalse(synth.notes)
        self.assertAlmostEqual(end, one.length, delta=2)

    def test_forgotten_note(self) -> None:
        """Песня кончилась, а клавишу не отпустили: отпускаем мы."""
        track = Track()
        track.turn(0, (64, 127), channel=2)
        track.add(0, 0x92, 60, 100)
        track.note(0, 480, 64)
        synth, end = self.listen(self.card(song(track)))
        self.assertFalse(synth.notes)
        self.assertEqual(synth.told[-4:], [(500, b"\xB0\x40\x00"), (500, b"\xB0\x7B\x00"), (500, b"\xB2\x40\x00"), (500, b"\xB2\x7B\x00")])
        self.assertEqual(end, 2000)

    def test_volume_and_reset(self) -> None:
        """Общая громкость песни — ручкой 11, сброс — ручками: громкостью синтезатора распоряжается ползунок."""
        track = Track()
        track.special(0, 0x7E, 0x7F, 9, 1)                                              # в начале и так всё с начала
        track.roland(0, 0, 0x7F, 0)
        track.roland(10, 1, 0x30, 3)                                                    # вид отзвука: это синтезатор знает сам
        track.special(10, 0x41, 0x10, 0x45, 0x12, 0x10, 0, 0, 0x41, 0x20)               # надпись на экране чужого синтезатора
        track.turn(10, (11, 100))
        track.note(20, 480, 60)
        track.special(480, 0x7F, 0x7F, 4, 1, 0, 64)
        track.turn(960, (11, 60))
        track.roland(1440, 0, 4, 127)
        track.special(1920, 0x7E, 0x7F, 9, 1)
        track.note(2400, 480, 62)
        synth, _ = self.listen(self.card(song(track)))
        loud = [(at, one[2]) for at, one in synth.told if one[:2] == b"\xB0\x0B"]
        self.assertEqual(loud, [(0, 90), (10, 71), (500, 36), (1000, 21), (1500, 43), (2000, 90)])
        self.assertEqual(len(synth.special), 1)
        self.assertEqual(synth.special[0][:8].hex(), "f04110421240" + "0130")
        self.assertEqual({one[0] & 15 for at, one in synth.told if at == 2000 and one[1] == 120}, set(range(16)))

    def test_seek(self) -> None:
        """Перемотали — синтезатор сброшен, и всё, что песня накрутила к этому месту, говорят ему снова: ручки стоят так же, как если
        бы её слушали с начала."""
        for maker, seed in [(name, seed) for name in ("tune", "handles", "system") for seed in range(5)]:
            data = miditunes.MAKERS[maker](seed)
            one = self.card(data)
            whole, _ = self.listen(one)
            for ms in (0, one.length // 3, one.length // 2, one.length - 1600):
                with self.subTest(maker=maker, seed=seed, ms=ms):
                    self.assertEqual(self.do("SEEK", one.number, ms)[0][0], ms)
                    again, end = self.listen(one, start=ms)
                    self.assertAlmostEqual(end, one.length, delta=2)
                    rest = [message for at, message in whole.told if at >= ms]
                    extra = len(again.told) - len(rest)
                    self.assertEqual([message for _, message in again.told[extra:]], rest)
                    before, reminded = Synth(), Synth()
                    for at, message in whole.told:
                        if at < ms:
                            before.hear(at, message)
                    for at, message in again.told[:extra]:
                        self.assertEqual(at, ms)
                        self.assertNotIn(message[0] >> 4, (8, 9), "нота, которой не было")
                        reminded.hear(at, message)
                    plays = {message[0] & 15 for _, message in whole.told if message[0] >> 4 == 9}
                    for channel, (now, wanted) in enumerate(zip(reminded.state(), before.state())):
                        if channel in plays:
                            self.assertEqual(now, wanted, channel)
                    self.assertEqual(reminded.special, before.special[len(before.special) - len(reminded.special):])
            self.close(one)

    def test_bars(self) -> None:
        """Столбик канала подпрыгивает от ноты и опадает."""
        track = Track()
        track.note(480, 960, 60, 127)
        track.note(480, 60, 40, 60, channel=9)
        one = self.card(song(track))
        self.read(one)
        raw = self.do("LEVELS", one.number, room=LEVELS.size * 400)[1]
        rows = [LEVELS.unpack_from(raw, at) for at in range(0, len(raw), LEVELS.size)]
        self.assertEqual({count for _, count, _ in rows}, {2})
        bars = {ms: bars[:2] for ms, _, bars in rows}
        self.assertEqual(bars[490], b"\0\0")
        self.assertGreater(bars[510][0], 180)
        self.assertGreater(bars[510][1], 60)
        self.assertGreater(bars[510][0], bars[1000][0])
        self.assertGreater(bars[1000][0], 40)
        self.assertEqual(bars[1000][1], 0)
        self.assertEqual(bars[2500][0], 0)


class MidiTest(PrintsTest):
    MODULES = ("midi",)
    PRINTS = HERE / "miditunes.json"
    MAKERS = miditunes.MAKERS
    SEEDS = {"tune": range(6), "handles": range(6), "system": range(8)}
    SECONDS = 6

    def bank(self, data: bytes) -> None:
        self.files.files[BANK] = data

    def setUp(self) -> None:
        super().setUp()
        self.bank(miditunes.rich())

    def play(self, data: bytes, rate: int = 0, bank: bytes | None = None) -> np.ndarray:
        self.bank(bank or miditunes.sines())
        one = self.open("a.mid", data, rate=rate)
        sound = self.samples(one, self.read(one))
        self.close(one)
        return sound

    def test_tunes(self) -> None:
        self.same("tune")

    def test_handles(self) -> None:
        self.same("handles")

    def test_system(self) -> None:
        self.same("system")

    def test_about(self) -> None:
        head, first, second = Track(), Track(), Track()
        head.meta(0, 3, "Лунная соната".encode())
        head.tempo(0, 60)                                                               # четверть — секунда
        first.meta(0, 3, b"Piano")
        first.note(0, 480, 60)
        second.note(480, 960, 64, channel=3)
        second.note(0, 90, 36, channel=9)
        data = song(head, first, second)
        for mode in ("PCM", "ABOUT"):
            one = self.open("a.mid", data, mode=mode)
            self.assertEqual((one.format, one.title, one.songs, one.song, one.rate, one.step), ("midi", "Лунная соната", 1, 0, 44100, 0))
            self.assertTrue(2500 <= one.length <= 6500, one.length)              # с банком известно, когда на самом деле стихнет последняя нота
            self.assertEqual((one.chip, one.voices), ("Rich bank", 3) if mode == "PCM" else ("", 0))
        self.assertEqual(self.open("a.mid", data, rate=48000).rate, 48000)
        self.assertEqual(self.open("a.rmi", b"RIFF" + struct.pack("<I", len(data) + 12) + b"RMIDdata" + struct.pack("<I", len(data)) + data).title, "Лунная соната")
        for word in (b"untitled", b"Mixdown"):                                          # имя единственной дорожки — не название песни
            named = Track()
            named.meta(0, 3, word)
            named.note(0, 10, 60)
            self.assertEqual(self.open("a.mid", song(named)).title, "")

    def test_no_bank(self) -> None:
        """Без банка песню можно узнать, но не сыграть; отказ особый — по нему «Музыка» скажет, чего не хватает."""
        del self.files.files[BANK]
        self.assertEqual(self.refused("a.mid", note()), "OS_E_NO_MEDIA")
        self.assertGreater(self.open("a.mid", note(), mode="ABOUT").length, 2000)
        self.files.files["/evo/SYSTEM31/SOUNDFONTS/Second.SF2"] = miditunes.sines("Second")   # банк на любом диске, имя любое
        self.assertEqual(self.open("a.mid", note()).chip, "Second")
        self.files.files["/evo/SYSTEM31/SOUNDFONTS/first.sf2"] = miditunes.sines("First")
        self.assertEqual(self.open("a.mid", note()).chip, "First")                      # их несколько — первый по алфавиту
        self.bank(miditunes.sines("Main"))
        self.assertEqual(self.open("a.mid", note()).chip, "Main")                       # на диске ОС — главнее

    def test_bad_bank(self) -> None:
        """Испорченный банк — отказ или другой звук, но не падение."""
        good, noise, played = miditunes.rich(), random.Random(31), 0
        tables = good.index(b"pdta")
        for turn in range(60):
            bad = bytearray(good)
            for _ in range(noise.choice((1, 8, 60))):
                bad[noise.randrange(tables, len(bad)) if turn % 3 else noise.randrange(200)] = noise.randrange(256)
            if turn % 5 == 4:
                del bad[noise.randrange(len(bad)):]
            self.bank(bytes(bad))
            try:
                one = self.open("a.mid", miditunes.tune(turn % 4))
                self.assertTrue(np.isfinite(self.samples(one, self.read(one, 300000))).all(), turn)
                self.close(one)
                played += 1
            except OsError as why:
                self.assertIn(why.status, (ABI["OS_E_BAD_VALUE"], ABI["OS_E_NOT_FOUND"]), turn)
        self.assertGreater(played, 25)
        for bad in (b"", b"RIFF", b"\0" * 5000, good[:tables]):
            self.bank(bad)
            self.refused("a.mid", note())

    def test_pitch(self) -> None:
        """Нота звучит на своей высоте при любой частоте вывода; колесо и общая настройка её сдвигают."""
        for rate in (22050, 44100, 48000):
            for key, wanted in ((69, 441), (57, 220.5), (93, 1764)):
                sound = self.play(note(key), rate)
                self.assertAlmostEqual(loudest(sound[rate // 5:rate, 0], rate), wanted, delta=1.5, msg=(rate, key))
        track = Track()
        track.turn(0, (101, 0), (100, 0), (6, 12))
        track.bend(0, 16383)
        track.note(0, 1920, 69)
        self.assertAlmostEqual(loudest(self.play(song(track))[RATE // 5:RATE, 0], RATE), 882, delta=1.5)

    def test_time(self) -> None:
        """Ноты начинаются вовремя и при смене темпа, и когда время записано кадрами кино."""
        track, wanted = Track(), []
        track.turn(0, (91, 0))                                                          # отзвук зала соединил бы ноты
        track.tempo(0, 120)
        track.tempo(960, 60)
        for at, second in ((0, 0), (480, .5), (960, 1), (1440, 2), (1680, 2.5)):
            track.note(at, 60, 81)
            wanted.append(second)
        film = Track()
        film.turn(0, (91, 0))
        for second in wanted:
            film.note(round(second * 1000), 90, 81)
        for data in (song(track), song(film, beat=(256 - 25) << 8 | 40)):               # 25 кадров по 40 долей — миллисекунды
            sound = np.abs(self.play(data)[:, 0])
            loud = sound > .02
            starts = [at for at in np.nonzero(loud)[0] if not loud[max(0, at - 2000):at].any()]
            self.assertEqual(len(starts), 5)
            for at, second in zip(starts, wanted):
                self.assertAlmostEqual((at - 256) / RATE, second, delta=.002)             # на 256 кадров звук задерживает ограничитель

    def test_sides(self) -> None:
        # Ручка идёт от 0 до 127, а середина у неё 64: вправо до упора ей не хватает одного деления.
        for place, left, right in ((0, 1, 0), (64, .707, .707), (127, .088, .996)):
            track = Track()
            track.turn(0, (10, place), (91, 0), (93, 0))
            track.note(0, 960, 69)
            sound = self.play(song(track))[RATE // 5:RATE // 2]
            loud = np.array([power(sound[:, 0]), power(sound[:, 1])])
            for got, want in zip(loud / np.sqrt((loud ** 2).sum()), (left, right)):
                self.assertAlmostEqual(got, want, delta=.005)

    def test_hall(self) -> None:
        """Реверберация: нота смолкла, а зал ещё звучит — и тем громче, чем больше её просили."""
        found = []
        for send in (0, 40, 127):
            track = Track()
            track.turn(0, (91, send))
            track.note(0, 240, 81)
            sound = self.play(song(track, end=1920))
            found.append(power(sound[RATE // 2:RATE]) / power(sound[:RATE // 4]))
        self.assertLess(found[0], 1e-3)
        self.assertGreater(found[1], .002)
        self.assertGreater(found[2], found[1] * 2)

    def test_loudness(self) -> None:
        """Тихая и громкая песни звучат похоже громко, и ни одна не перегружается."""
        found = []
        for force in (45, 127):
            track = Track()
            for at in range(0, 9600, 480):
                for key in (57, 61, 64, 69):
                    track.note(at, 400, key, force)
            sound = self.play(song(track))
            found.append(power(sound[:4 * RATE]))
            self.assertLess(np.abs(sound).max(), .95)
        self.assertLess(abs(20 * np.log10(found[1] / found[0])), 3)
        self.assertGreater(found[0], .06)

    def test_length(self) -> None:
        for data in (note(), miditunes.tune(1)):
            one, sound = self.whole("a.mid", data)
            self.assertAlmostEqual(len(sound) / RATE, one.length / 1000, delta=.02)
            self.assertLess(np.abs(sound[-RATE // 100:]).max(), .003)                   # песня кончается тишиной, а не обрывом

    def bars(self, one, seconds: float = 1e9) -> dict:
        """Сыграть и собрать столбики: миллисекунда → громкость каждого канала."""
        found, left = {}, seconds
        while left > 0 and self.read(one, RATE * 8 // 5):
            raw = self.do("LEVELS", one.number, room=LEVELS.size * 100)[1]
            for at in range(0, len(raw), LEVELS.size):
                ms, count, levels = LEVELS.unpack_from(raw, at)
                found[ms] = np.frombuffer(levels, "u1", count).astype(int)
            left -= .2
        return found

    def test_seek(self) -> None:
        """С любого места ноты звучат так же, как если бы до него доиграли. Сравниваем столбики, а не звук: фаза волн после перемотки другая, и
        две расстроенные струны складываются иначе."""
        for seed in (1, 2, 3):
            data = miditunes.handles(seed)
            one, two = self.open("a.mid", data), self.open("a.mid", data)
            whole = self.bars(one)
            times = np.array(sorted(whole))
            for ms in (7000, 40, 5210, 1500, 0):
                self.assertEqual(self.do("SEEK", two.number, ms)[0][0], ms)
                found = self.bars(two, 2)
                self.assertGreaterEqual(min(found), ms)
                far = [np.abs(levels - whole[times[np.abs(times - at).argmin()]]).max() for at, levels in found.items()]
                self.assertLess(np.median(far), 6, (seed, ms))
                self.assertLess(np.mean(np.array(far) > 25), .15, (seed, ms))           # у начала ноты сетка времени другая
            self.assertEqual(self.do("SEEK", two.number, 1 << 30)[0][0], one.length)
            self.assertLess(len(self.read(two)), RATE)
            self.close(one)
            self.close(two)

    def test_songs(self) -> None:
        """В файле второго рода каждая дорожка — отдельная песня."""
        tracks = [Track() for _ in range(3)]
        for number, (track, key) in enumerate(zip(tracks, (69, 81, 57))):
            track.meta(0, 3, b"Song %d" % number)
            track.note(0, 960 * (number + 1), key)
        data = song(*tracks, kind=2)
        self.bank(miditunes.sines())
        one = self.open("a.mid", data, song=1)
        self.assertEqual((one.songs, one.song, one.title), (3, 1, "Song 1"))
        pitch = lambda: loudest(self.samples(one, self.read(one, RATE * 8))[RATE // 5:, 0], RATE)
        self.assertAlmostEqual(pitch(), 882, delta=2)
        for number, wanted in ((2, 220.5), (0, 441), (1, 882), (1, 882)):
            found = about(self.do("SONG", one.number, number, room=ABOUT.size, timeout=60000)[1])
            self.assertEqual((found.song, found.title), (number, f"Song {number}"))
            self.assertAlmostEqual(pitch(), wanted, delta=2)
        with self.assertRaises(OsError):
            self.do("SONG", one.number, 3, room=ABOUT.size)
        self.assertEqual(self.refused("a.mid", data, song=3), "OS_E_BAD_VALUE")

    def test_levels(self) -> None:
        track = Track()
        track.note(0, 1920, 69, channel=2)
        track.note(960, 960, 57, channel=5)
        self.bank(miditunes.sines())
        one = self.open("a.mid", song(track))
        found = self.bars(one)
        self.assertEqual({len(levels) for levels in found.values()}, {2})               # столбики — у каналов, где есть ноты
        near = lambda ms: found[min(found, key=lambda at: abs(at - ms))]
        self.assertGreater(near(500)[0], 60)
        self.assertEqual(near(500)[1], 0)
        self.assertGreater(min(near(1500)), 60)

    def test_many_notes(self) -> None:
        """Нот больше, чем голосов: лишние уступают новым, а песня звучит."""
        track = Track()
        for step in range(120):
            track.note(step * 4, 1920, 24 + step % 96, channel=step % 9)
        sound = self.play(song(track), bank=miditunes.rich())
        self.assertTrue(np.isfinite(sound).all())
        self.assertGreater(power(sound[RATE // 2:RATE]), .03)

    def test_strangers(self) -> None:
        good = note()
        for bad in (good[:14], good[:9], b"MThd" + bytes(200), song(), b"RIFF\0\0\0\0RMID", song(Track())):
            self.assertIn(self.refused("a.mid", bad), ("OS_E_BAD_VALUE", "OS_E_NOT_FOUND"))

    def test_spoiled(self) -> None:
        noise, played = random.Random(31), 0
        for turn in range(90):
            bad = bytearray((miditunes.tune, miditunes.handles, miditunes.system)[turn % 3](turn % 5))
            for _ in range(noise.choice((1, 5, 40, 300))):
                bad[noise.randrange(4, len(bad))] = noise.randrange(256)
            if turn % 4 == 3:
                del bad[noise.randrange(len(bad)):]
            try:
                one = self.open("x.mid", bytes(bad))
                self.assertTrue(np.isfinite(self.samples(one, self.read(one, 400000))).all())
                self.do("SEEK", one.number, noise.randrange(60000), timeout=60000)
                self.read(one, 60000)
                self.close(one)
                played += 1
            except OsError as why:
                self.assertIn(why.status, (ABI["OS_E_BAD_VALUE"], ABI["OS_E_NOT_FOUND"]), turn)
        self.assertGreater(played, 40)


if __name__ == "__main__":
    if "--new" in sys.argv:
        renew(MidiTest())
    else:
        unittest.main()
