"""Проигрыватель SDK (os::music::Player): настоящая служба formats, а звук вместо ЦАПа записывается."""
import time
import unittest

import numpy as np
from bench import CACHE, MusicTest, ffmpeg, host, media
from fakes import Audio, Cards, Settings
from host import ABI, Client, Module
from test_ay import psg
from tunes import even_mod, mod

OPEN, NEXT, PAUSE, SEEK, TURN, LEVEL, STOP, STATE, BARS, CARDS, CARD, VOICES = range(1, 13)     # tests/modules/songs
EVEN, RETRY = 14, 15
AY, TURBO, FM, GS = (ABI[f"EVO_CARD_{name}"] for name in ("AY", "TURBO", "FM", "GS"))
PHASES = ("nothing", "opening", "playing", "paused", "ended", "failed")
RATE = 44100


def wave(numbers: np.ndarray, rate: int = RATE) -> bytes:
    """WAV: два канала, 16 разрядов."""
    data = numbers.astype("<i2").tobytes()
    return b"RIFF" + (36 + len(data)).to_bytes(4, "little") + b"WAVEfmt " + (16).to_bytes(4, "little") + bytes([1, 0, 2, 0]) + rate.to_bytes(4, "little") \
        + (rate * 4).to_bytes(4, "little") + bytes([4, 0, 16, 0]) + b"data" + len(data).to_bytes(4, "little") + data


def ladder(seconds: float, first: int = 0, rate: int = RATE) -> np.ndarray:
    """Звук, по которому видно место: каждый кадр — своя пара чисел."""
    at = np.arange(int(seconds * rate)) + first
    return np.stack([at % 32749, -(at // 32749) - 1], axis=1)


class Bench(MusicTest):
    MODULES = ("wav", "mp3")
    speed = 4.0

    def setUp(self) -> None:
        super().setUp()
        self.audio = Audio(self.speed)
        self.settings = Settings()
        self.songs = Module("songs", folder=host.HERE.parent / "modules" / "songs")
        self.addCleanup(self.audio_stop)
        self.link = self.app.open("test.songs")

    def audio_stop(self) -> None:
        self.assertEqual(self.songs.faults(), 0, host.journal())
        self.songs.stop()
        self.settings.stop()
        self.audio.stop()

    def tell(self, code: int, *args, path: str = "") -> None:
        self.app.call(self.link, code, *args, data=path.encode())

    def put(self, name: str, data: bytes) -> str:
        self.files.files[f"/evo/{name}"] = data
        return f"/evo/{name}"

    def state(self) -> dict:
        ret, title = self.app.call(self.link, STATE, room=200)
        return dict(phase=PHASES[ret[0] & 255], cover=ret[0] >> 8, id=ret[1], at=ret[2], why=host.ERRORS.get(ret[3] - (1 << 32) if ret[3] >> 31 else ret[3]), title=title.split(b"\0")[0].decode())

    def until(self, seconds: float = 8, **want) -> dict:
        end = time.time() + seconds
        while time.time() < end:
            state = self.state()
            if all(value(state[key]) if callable(value) else state[key] == value for key, value in want.items()):
                return state
            time.sleep(0.004)
        self.fail(f"не дождались {want}: {self.state()} {host.journal()[-5:]}")

    def soon(self, check) -> None:
        end = time.time() + 5
        while not check():
            self.assertLess(time.time(), end)
            time.sleep(0.004)

    def heard(self) -> list:
        return [(rate, np.frombuffer(raw, "<i2").reshape(-1, 2)) for rate, raw in self.audio.heard()]


class PlayerTest(Bench):
    def test_whole(self) -> None:
        """Песня звучит вся, отсчёт в отсчёт, и потом кончается; «играть» — начинает её снова."""
        song = ladder(4)
        self.tell(OPEN, 7, path=self.put("a.wav", wave(song)))
        middle = self.until(phase="playing", at=lambda at: at > 1500)
        self.assertEqual(middle["id"], 7)
        end = self.until(phase="ended")
        self.assertEqual((end["at"], end["id"]), (4000, 7))
        (rate, sound), = self.heard()
        self.assertEqual((rate, len(sound)), (RATE, len(song)))
        self.assertTrue((sound == song).all())
        self.assertEqual(self.audio.streams, {})                                        # молчащего потока не осталось
        self.tell(PAUSE, 0)
        self.until(phase="playing", at=lambda at: 0 < at < 2000)

    def test_next(self) -> None:
        """Следующая песня идёт за прежней без единого лишнего отсчёта, а подписи меняются, когда её слышно."""
        first, second = ladder(3), ladder(3, 500_000)
        self.tell(OPEN, 1, path=self.put("a.wav", wave(first)))
        self.tell(NEXT, 2, path=self.put("b.wav", wave(second)))
        self.until(phase="playing")
        while self.state()["id"] == 1:
            state = self.state()
            self.assertEqual(state["phase"], "playing")
            time.sleep(0.01)
        self.assertLess(self.state()["at"], 900)
        self.until(phase="ended", id=2)
        (_, sound), = self.heard()
        self.assertTrue(np.array_equal(sound, np.concatenate([first, second])))
        self.assertEqual(len(self.audio.opened), 1)

    def test_other_rate(self) -> None:
        """У следующей другая частота: прежняя доигрывает до конца, и только потом открывается новый поток."""
        first, second = ladder(2), ladder(2, 9000, 48000)
        self.tell(OPEN, 1, path=self.put("a.wav", wave(first)))
        self.tell(NEXT, 2, path=self.put("b.wav", wave(second, 48000)))
        self.until(phase="ended", id=2)
        got = self.heard()
        self.assertEqual([rate for rate, _ in got], [RATE, 48000])
        self.assertTrue(np.array_equal(got[0][1], first) and np.array_equal(got[1][1], second))

    def test_seek_and_pause(self) -> None:
        song = ladder(60)
        self.tell(OPEN, 1, 0, 20_000, path=self.put("a.wav", wave(song)))               # сразу с двадцатой секунды
        self.until(phase="playing", at=lambda at: at > 20_300)
        self.tell(SEEK, 40_000)
        self.until(at=lambda at: 40_100 < at < 45_000)
        self.tell(PAUSE, 1)
        still = self.until(phase="paused")["at"]
        time.sleep(0.2)
        self.assertEqual(self.state()["at"], still)
        self.tell(SEEK, 10_000)                                                         # на паузе перемотка паузу не снимает
        self.assertEqual(self.until(at=10_000)["phase"], "paused")
        self.tell(PAUSE, 0)
        self.until(phase="playing", at=lambda at: at > 10_300)
        self.tell(STOP)
        self.until(phase="nothing")
        starts = [int(sound[0][0]) + (-int(sound[0][1]) - 1) * 32749 for _, sound in self.heard()]
        self.assertEqual(starts, [20 * RATE, 40 * RATE, 10 * RATE])

    def test_back_from_next(self) -> None:
        """Наперёд уже читается следующая, а человек перематывает нынешнюю: она продолжается, и следующая всё равно придёт за ней."""
        first, second = ladder(3), ladder(1, 700_000)
        self.tell(OPEN, 1, path=self.put("a.wav", wave(first)))
        self.tell(NEXT, 2, path=self.put("b.wav", wave(second)))
        self.until(id=1, at=lambda at: at > 2300)                                       # запас — полторы секунды: вторая уже в нём
        self.tell(SEEK, 1000)
        self.until(id=1, at=lambda at: 1000 <= at < 1800)
        self.until(phase="ended", id=2)
        _, sound = self.heard()[-1]
        self.assertTrue(np.array_equal(sound, np.concatenate([first[RATE:], second])))

    def test_another_next(self) -> None:
        """Следующая уже открыта и ждёт конца нынешней, а её заменили другой: прежней не слышно ни отсчёта."""
        first, wrong, right = ladder(3), ladder(1, 300_000), ladder(1, 700_000)
        for number, rate in ((1, 48000), (11, RATE)):                                   # своя частота — ждёт отдельно, та же — уже в запасе
            with self.subTest(rate=rate):
                self.tell(OPEN, number, path=self.put("a.wav", wave(first)))
                self.tell(NEXT, number + 1, path=self.put("b.wav", wave(wrong, rate)))
                self.until(id=number, at=lambda at: at > 2300)
                self.tell(NEXT, number + 2, path=self.put("c.wav", wave(right)))
                self.assertEqual(self.state()["id"], number)
                self.until(phase="ended", id=number + 2)
                _, sound = self.heard()[-1]
                start = len(first) + len(right) - len(sound)                            # нынешнюю могли прочитать заново — с того места, где она звучала
                self.assertTrue(0 <= start < len(first))
                self.assertTrue(np.array_equal(sound, np.concatenate([first[start:], right])))

    def test_troubles(self) -> None:
        self.tell(OPEN, 1, path="/evo/none.wav")
        self.assertEqual(self.until(phase="failed")["why"], "OS_E_NOT_FOUND")
        self.tell(OPEN, 2, path=self.put("a.wav", b"not music at all" * 9))
        self.assertEqual(self.until(phase="failed", id=2)["why"], "OS_E_BAD_VALUE")
        self.tell(OPEN, 3, path=self.put("b.wav", wave(ladder(2))))                     # следующая не откроется — а эта доиграет
        self.tell(NEXT, 4, path="/evo/none.wav")
        self.until(phase="playing", id=3)
        self.assertEqual(self.until(phase="failed")["id"], 4)
        self.assertEqual(sum(len(sound) for _, sound in self.heard()), 2 * RATE)

    def test_hurry(self) -> None:
        """Песни листают быстро: звучит последняя."""
        path = self.put("a.wav", wave(ladder(5)))
        for number in range(1, 30):
            self.tell(OPEN, number, path=path)
        self.until(phase="playing", id=29)
        self.assertLess(len(self.audio.opened), 20)

    def test_headphones_lost(self) -> None:
        self.tell(OPEN, 1, path=self.put("a.wav", wave(ladder(20))))
        self.until(phase="playing", at=lambda at: at > 200)
        self.audio.move(lost=False)                                                     # перешли на другой выход сами — играем дальше
        time.sleep(0.2)
        self.assertEqual(self.state()["phase"], "playing")
        self.audio.move(lost=True)
        self.until(phase="paused")
        self.tell(PAUSE, 0)
        self.until(phase="playing")

    def test_service_restarts(self) -> None:
        """Служба звука упала и запустилась снова: песня продолжается с того же места."""
        self.tell(OPEN, 1, path=self.put("a.wav", wave(ladder(60))))
        at = self.until(phase="playing", at=lambda at: at > 3000)["at"]
        self.audio.stop(restart=True)
        self.audio = Audio(self.speed)
        now = self.until(phase="playing", at=lambda now: now > at + 800)                # полсекунды время идёт по часам и без службы
        self.assertLess(now["at"], at + 6000)
        self.assertGreater(self.heard()[0][1][0][0], 2500 * RATE // 1000 % 32749 - 32749)
        self.assertTrue(self.audio.opened)

    def test_words_and_cover(self) -> None:
        cover = ffmpeg("-f", "lavfi", "-i", "color=red:size=32x32", "-frames:v", "1", "-f", "image2pipe", "-c:v", "png", "-")
        picture = CACHE / "player_cover.png"
        CACHE.mkdir(parents=True, exist_ok=True)
        picture.write_bytes(cover)
        song = media("cover.mp3", "-i", picture, "-map", "0:a", "-map", "1:v", "-c:v", "copy", "-disposition:v", "attached_pic", "-id3v2_version", "3", "-metadata", "title=Радуга")
        self.tell(OPEN, 1, path=self.put("a.mp3", song))
        state = self.until(phase="playing")
        self.assertEqual((state["title"], state["cover"]), ("Радуга", len(cover)))


def steps(seconds: float) -> bytes:
    """Песня AY, по которой видно место: в регистрах 0 и 1 — номер тика, их пятьдесят в секунде."""
    return psg(*({0: tick & 255, 1: tick >> 8, 8: 12} for tick in range(int(seconds * 50))))


class EvenTest(Bench):
    """Нормализатор выключают посреди песни."""
    MODULES = ("wav", "ay")

    def tone(self, seconds: int) -> bytes:
        """Тихий ровный гудок: нормализатор его усиливает."""
        return psg({0: 100, 1: 0, 7: 0x3E, 8: 7}, *({} for _ in range(int(seconds * 50) - 1)))

    def pieces(self) -> list:
        """Громкость каждого куска, который дошёл до службы звука. Начало не в счёт: там ещё устанавливается ноль."""
        sounds = [np.frombuffer(raw, "<f4") for _, raw in self.audio.heard() if raw]
        return [float(np.abs(sound[len(sound) // 2:]).max()) for sound in sounds]

    def test_switch(self) -> None:
        self.tell(OPEN, 1, path=self.put("a.psg", self.tone(60)))
        self.until(phase="playing", at=lambda at: at > 2000)
        self.tell(EVEN, 0)
        before = self.state()["at"]
        after = self.until(phase="playing", at=lambda at: at > before + 500)            # место то же, играет дальше
        self.assertLess(after["at"], before + 2500)
        self.tell(EVEN, 0)                                                              # уже выключен — ничего не происходит
        self.tell(PAUSE, 1)
        still = self.until(phase="paused")["at"]
        self.tell(EVEN, 1)                                                              # на паузе песня остаётся на паузе
        time.sleep(0.3)
        state = self.state()
        self.assertEqual(state["phase"], "paused")
        self.assertLess(abs(state["at"] - still), 50)
        self.tell(PAUSE, 0)
        self.until(phase="playing", at=lambda at: at > still + 500)
        self.tell(STOP)
        self.until(phase="nothing")
        loud, quiet, again = self.pieces()
        self.assertGreater(loud, quiet * 1.3)
        self.assertLess(abs(loud / again - 1), .05)

    def test_chosen_before(self) -> None:
        """Выключили до песни — она с самого начала играет без него. Записанный звук ровняет служба звука: сами отсчёты те же."""
        self.tell(EVEN, 0)
        self.tell(OPEN, 1, path=self.put("a.psg", self.tone(3)))
        self.tell(NEXT, 2, path=self.put("b.wav", wave(ladder(2))))
        self.until(phase="playing", id=2)
        self.tell(EVEN, 1)
        self.until(phase="ended", id=2)
        self.tell(OPEN, 3, path="/evo/a.psg")
        self.until(phase="ended", id=3)
        quiet, record, loud = self.audio.heard()
        song, ready = ABI["AUDIO_EVEN_SONG"], ABI["AUDIO_EVEN_READY"]
        # Первая — музыка микросхем, её громкость дело модуля; запись — дело службы, и включили нормализатор, пока она звучит; третья — опять музыка.
        self.assertEqual([order for _, *order in self.audio.even], [[0, song | ready], [0, song], [1, 0], [1, song | ready]])
        self.assertTrue(np.array_equal(np.frombuffer(record[1], "<i2").reshape(-1, 2), ladder(2)))
        level = lambda one: np.abs(np.frombuffer(one[1], "<f4")).max()                  # noqa: E731
        self.assertGreater(level(loud), level(quiet) * 1.3)
        self.assertEqual(len(loud[1]), len(quiet[1]))


class CardTest(Bench):
    """Музыка микросхем — на звуковую карту Evo, остальная — туда же, куда и раньше."""
    MODULES = ("wav", "ay")

    def setUp(self) -> None:
        super().setUp()
        self.cards = Cards(AY | TURBO | FM, self.speed)

    def audio_stop(self) -> None:
        super().audio_stop()
        self.cards.stop()

    def card(self) -> int:
        return self.app.call(self.link, CARD)[0][0]

    def ticks(self, song: int = -1) -> list:
        """Номера тиков, которые карта получила."""
        found, low = [], 0
        for chip, register, value, _ in self.cards.songs[song][3]:
            if chip == ABI["SOUND_AY0"] and register == 0:
                low = value
            elif chip == ABI["SOUND_AY0"] and register == 1:
                found.append(low | value << 8)
        return found

    def test_whole(self) -> None:
        """Карта получает всю песню, а служба звука о ней и не слышит. Песня кончилась — карта свободна для других."""
        self.tell(CARDS, AY)
        self.tell(OPEN, 5, path=self.put("a.psg", steps(12)))
        self.until(phase="playing", at=lambda at: at > 2000)
        self.assertEqual(self.card(), AY)
        self.assertEqual(self.app.call(self.link, VOICES, room=32)[1][:3], bytes((12 * 17, 0, 0)))
        self.assertLess(len(self.ticks()), 12 * 50)                                     # наперёд карта берёт не всё: ждём места
        self.assertEqual((lambda end: (end["at"], end["id"]))(self.until(phase="ended")), (12000, 5))
        self.assertEqual(self.ticks(), list(range(600)))
        end = time.monotonic() + 5                                                      # отпускают её сразу после слов «песня кончилась»
        while self.cards.owner and time.monotonic() < end:
            time.sleep(0.01)
        self.assertEqual((self.cards.owner, self.audio.opened, len(self.cards.songs)), (0, [], 1))
        self.assertEqual(self.cards.songs[0][0], AY)
        self.tell(PAUSE, 0)                                                             # «играть» — с начала
        self.until(phase="playing", at=lambda at: 0 < at < 3000)

    def test_not_for_cards(self) -> None:
        """Запись карта не сыграет, а музыку двух AY не сыграет карта с одной."""
        self.tell(CARDS, AY)
        self.tell(OPEN, 1, path=self.put("a.wav", wave(ladder(1))))
        self.until(phase="ended")
        self.assertEqual((self.card(), len(self.heard()), self.cards.songs), (0, 1, []))

    def test_queue(self) -> None:
        """Песни для карты и для ЦАПа идут вперемежку: каждая звучит на своём месте, и ни одна не обрезана."""
        self.tell(CARDS, AY | FM)
        sound = ladder(2)
        self.tell(OPEN, 1, path=self.put("a.psg", steps(3)))
        self.tell(NEXT, 2, path=self.put("b.wav", wave(sound)))
        self.until(phase="playing", id=2)
        self.assertEqual((self.card(), self.ticks(), self.cards.owner), (0, list(range(150)), 0))
        self.tell(NEXT, 3, path=self.put("c.psg", steps(2)))
        self.until(phase="ended", id=3)
        self.assertEqual(self.ticks(), list(range(100)))
        self.assertTrue(np.array_equal(self.heard()[0][1], sound))

    def test_seek_and_pause(self) -> None:
        self.tell(CARDS, AY)
        self.tell(OPEN, 1, 0, 0, 1, path=self.put("a.psg", steps(60)))                  # открыть, но не играть
        self.until(phase="paused")
        time.sleep(0.1)
        self.assertNotIn("PLAY", self.cards.orders)
        self.tell(PAUSE, 0)
        self.until(phase="playing", at=lambda at: at > 1000)
        self.tell(SEEK, 40_000)
        self.until(at=lambda at: 40_100 < at < 45_000)
        self.assertEqual(self.ticks()[:3], [1999, 2000, 2001])                          # сначала — что стояло в регистрах до этого места
        self.tell(PAUSE, 1)
        still = self.until(phase="paused")["at"]
        time.sleep(0.1)
        self.assertEqual((self.state()["at"], self.cards.state), (still, "PAUSED"))
        self.tell(SEEK, 10_000)
        self.assertEqual(self.until(at=10_000)["phase"], "paused")
        self.tell(PAUSE, 0)
        self.until(phase="playing", at=lambda at: at > 10_300)
        self.assertEqual(self.ticks()[1], 500)
        self.tell(STOP)
        self.until(phase="nothing")
        self.assertEqual(self.cards.owner, 0)

    def test_changing_the_place(self) -> None:
        """Карту выбрали посреди песни, а потом передумали: песня продолжается с того же места."""
        self.tell(OPEN, 1, path=self.put("a.psg", steps(120)))
        at = self.until(phase="playing", at=lambda at: at > 3000)["at"]
        self.tell(CARDS, AY)
        self.until(phase="playing", at=lambda now: now > at + 300)
        self.assertEqual((self.card(), self.audio.streams), (AY, {}))
        self.assertAlmostEqual(self.ticks()[0] * 20, at, delta=2500)
        at = self.state()["at"]
        self.tell(CARDS, 0)
        self.until(phase="playing", at=lambda now: now > at + 300)
        self.assertEqual((self.card(), self.cards.owner, len(self.audio.streams)), (0, 0, 1))
        self.assertLess(self.state()["at"], at + 6000)
        self.tell(PAUSE, 1)
        at = self.until(phase="paused")["at"]
        self.tell(CARDS, AY)                                                            # и на паузе: пауза остаётся
        time.sleep(0.3)
        self.assertEqual((self.card(), self.state()["phase"]), (AY, "paused"))
        self.assertAlmostEqual(self.state()["at"], at, delta=21)

    def test_card_is_taken(self) -> None:
        """На карте играет другая программа: песня звучит как обычно. Карта освободилась — следующая песня уже на ней."""
        other = Client("other")
        self.addCleanup(other.stop)
        link = other.open("evo.sound")
        other.call(link, ABI["SOUND_OPEN"], AY, 50, 1)
        self.tell(CARDS, AY)
        self.tell(OPEN, 1, path=self.put("a.psg", steps(4)))
        self.until(phase="playing", at=lambda at: at > 200)
        self.assertEqual((self.card(), len(self.audio.streams)), (0, 1))
        other.call(link, ABI["SOUND_CLOSE"])
        self.tell(NEXT, 2, path="/evo/a.psg")
        self.until(phase="playing", id=2)
        self.assertEqual(self.card(), AY)

    def test_evo_is_gone(self) -> None:
        """Evo сбросили посреди песни: она продолжается обычным звуком с того же места."""
        self.tell(CARDS, AY)
        self.tell(OPEN, 1, path=self.put("a.psg", steps(120)))
        at = self.until(phase="playing", at=lambda at: at > 3000)["at"]
        self.cards.broken = True
        self.until(phase="playing", at=lambda now: now > at + 500)
        self.assertEqual((self.card(), len(self.audio.streams)), (0, 1))
        self.assertLess(self.state()["at"], at + 6000)

    def places(self, seconds: float) -> list:
        """Время песни, как его видит человек: смотрим так часто, как можем."""
        seen, end = [], time.time() + seconds
        while time.time() < end:
            state = self.state()
            seen.append(state["at"])
        return seen

    def test_seeking_is_smooth(self) -> None:
        """Перемотали — время сразу там, куда просили, и дальше только растёт: ни к прежнему месту, ни к началу оно не прыгает. Перематывают и
        несколько раз подряд, и пока песня идёт с карты, и пока звуком, и когда диск отвечает не сразу."""
        path = self.put("a.psg", steps(120))
        for cards in (AY, 0):
            self.tell(CARDS, cards)
            self.tell(OPEN, 1 + cards, path=path)
            self.until(phase="playing", id=1 + cards, at=lambda at: 1500 < at < 8000)
            for wanted in ((60_000,), (20_000,), (70_000, 80_000, 90_000), (10_000,)):
                with self.subTest(cards=cards, wanted=wanted):
                    for ms in wanted:
                        self.tell(SEEK, ms)
                    seen = self.places(1.0)
                    self.assertGreaterEqual(min(seen), wanted[-1] - 21, seen[:40])
                    self.assertLess(max(seen), wanted[-1] + 6000)
                    back = [(a, b) for a, b in zip(seen, seen[1:]) if b < a - 1]
                    self.assertFalse(back)

    def test_retry(self) -> None:
        """Песня оборвалась, а потом её файл снова читается: она продолжается с того же места, а кто стоял на паузе — на ней и остаётся."""
        self.tell(CARDS, AY)
        path = self.put("a.psg", steps(120))
        self.tell(OPEN, 1, path=path)
        at = self.until(phase="playing", at=lambda at: at > 3000)["at"]
        data = self.files.files.pop(path)
        self.cards.broken = True                                                        # карты нет, и звуком не сыграть: файла тоже нет
        self.until(phase="failed", id=1)
        self.cards.broken, self.cards.owner = False, 0
        self.files.files[path] = data
        self.tell(RETRY, 0)
        now = self.until(phase="playing", at=lambda now: now > at + 200)["at"]
        self.assertLess(now, at + 6000)
        self.assertEqual(self.card(), AY)
        self.tell(RETRY, 0)                                                             # играет и так
        time.sleep(0.2)
        self.assertGreater(self.until(phase="playing")["at"], now)

        self.files.files.pop(path)
        self.cards.broken = True
        self.until(phase="failed", id=1)
        self.cards.broken, self.cards.owner = False, 0
        self.files.files[path] = data
        self.tell(RETRY, 1)
        still = self.until(phase="paused")["at"]
        self.assertGreaterEqual(still, now)
        time.sleep(0.2)
        self.assertEqual((self.state()["at"], self.cards.state), (still, "PAUSED"))
        self.tell(PAUSE, 0)
        self.until(phase="playing", at=lambda at: at > still)

    def test_level(self) -> None:
        """Громкость помнит проигрыватель: карта узнаёт её, как только песня придёт к ней."""
        self.tell(CARDS, AY)
        self.tell(LEVEL, 40)
        self.tell(OPEN, 1, path=self.put("a.psg", steps(60)))
        self.until(phase="playing")
        self.assertEqual(self.cards.level, 40)
        self.tell(LEVEL, 70)
        self.soon(lambda: self.cards.level == 70)

    def test_hurry(self) -> None:
        path = self.put("a.psg", steps(5))
        self.tell(CARDS, AY)
        for number in range(1, 30):
            self.tell(OPEN, number, path=path)
        self.until(phase="playing", id=29)
        self.until(phase="ended", id=29)
        self.assertEqual(self.ticks(), list(range(250)))


class VoicesTest(Bench):
    """Громкость дорожек у песен, которые идут одна за другой."""
    MODULES = ("tracker", "wav")

    def voices(self) -> list:
        ret, levels = self.app.call(self.link, VOICES, room=32)
        return list(levels[:ret[0]])

    def test_next_song(self) -> None:
        """Песня сменилась сама, а на громкость прошлой в это время никто не смотрел (окно было свёрнуто): у новой столбики живые, и у той же песни по
        второму кругу — тоже. У записи дорожек нет вовсе."""
        path = self.put("a.mod", even_mod())
        self.tell(OPEN, 1, path=path)
        self.until(phase="playing")
        for number, kind in ((2, path), (2, path), (3, self.put("b.wav", wave(ladder(3)))), (4, path)):
            before = self.state()
            self.tell(NEXT, number, path=kind)
            self.until(30, phase="playing", at=lambda at: at > 1000)
            self.until(30, id=number, at=lambda at: at < 900 or before["id"] != number)
            self.until(30, at=lambda at: at > 200)
            most = [0] * 4
            end = time.time() + .3
            while time.time() < end:
                levels = self.voices()
                self.assertEqual(len(levels), 0 if number == 3 else 4)
                most = [max(pair) for pair in zip(most, levels)] or most
                time.sleep(0.005)
            self.assertEqual(max(most) > 40, number != 3, (number, most))


class GeneralSoundTest(Bench):
    """MOD играет сама карта: проигрыватель отдаёт ей файл, а время и громкость дорожек рассказывает модуль."""
    MODULES = ("tracker",)

    def setUp(self) -> None:
        super().setUp()
        self.cards = Cards(GS, self.speed)
        self.module = even_mod()

    def audio_stop(self) -> None:
        super().audio_stop()
        self.cards.stop()

    def got(self, song: int = -1) -> tuple:
        """(файл, откуда играть, сколько мс рассказано)."""
        items = self.cards.songs[song][3]
        size = sum(int.from_bytes(bytes(item[1:]), "little") for item in items if item[0] == ABI["SOUND_GS_SIZE"])
        file = b"".join(bytes(item[1:]) for item in items if item[0] == ABI["SOUND_GS_FILE"])[:size]
        told = sum(int.from_bytes(bytes(item[1:]), "little") for item in items if item[0] == ABI["SOUND_WAIT"])
        return file, [item[1:] for item in items if item[0] == ABI["SOUND_GS_PLAY"]], told / 1000

    def test_whole(self) -> None:
        self.tell(CARDS, GS)
        self.tell(OPEN, 5, path=self.put("a.mod", self.module))
        self.until(phase="playing", at=lambda at: at > 1000)
        self.assertEqual(self.app.call(self.link, CARD)[0][0], GS)
        self.assertEqual(self.app.call(self.link, VOICES, room=32)[0][0], 4)
        end = self.until(30, phase="ended")
        file, places, told = self.got()
        self.assertEqual((file, places), (self.module, [(0, 6, 125)]))
        self.assertEqual((self.cards.owner, self.audio.opened, len(self.cards.songs)), (0, [], 1))
        # Рассказано ровно столько, сколько песня идёт без карты.
        self.tell(CARDS, 0)
        self.tell(OPEN, 6, path="/evo/a.mod")
        self.until(phase="playing")
        self.assertEqual(self.until(30, phase="ended")["at"], end["at"])
        self.assertAlmostEqual(told, sum(len(sound) // 8 for _, sound in self.audio.heard()) * 1000 / RATE, delta=30)

    def test_voices(self) -> None:
        """Дорожки «звучат» и тогда, когда играет карта (сами числа сверяет test_tracker.py)."""
        self.tell(CARDS, GS)
        self.tell(OPEN, 1, path=self.put("a.mod", self.module))
        self.until(phase="playing")
        most = [0] * 4
        while self.state()["phase"] == "playing":
            ret, levels = self.app.call(self.link, VOICES, room=32)
            most = [max(one, two) for one, two in zip(most, levels[:ret[0]])] or most
        self.assertGreater(min(most), 40, most)

    def test_seek_and_pause(self) -> None:
        """Карта переходит только на начало позиции, а файл помнит: второй раз его не шлют."""
        self.tell(CARDS, GS)
        self.tell(OPEN, 1, path=self.put("a.mod", self.module))
        self.until(phase="playing", at=lambda at: at > 500)
        self.tell(SEEK, 20_000)
        self.until(phase="playing", at=lambda at: 15_360 < at < 17_000)                 # сперва 20-я секунда: карта ещё не ответила, куда перешла
        file, places, _ = self.got()
        self.assertEqual((file, self.cards.orders.count("OPEN"), len(self.cards.songs), places), (b"", 1, 2, [(2, 6, 125)]))
        self.assertLess(self.state()["at"], 17_000)
        self.tell(PAUSE, 1)
        self.until(phase="paused")
        self.tell(SEEK, 0)
        self.until(phase="paused", at=0)
        time.sleep(0.1)
        self.assertEqual(self.cards.state, "PAUSED")
        self.tell(PAUSE, 0)
        self.until(phase="playing", at=lambda at: at > 300)
        self.assertEqual(self.got()[:2], (b"", [(0, 6, 125)]))

    def test_while_it_loads(self) -> None:
        """Файл ещё идёт к карте: песни не слышно, но паузу, перемотку и отказ от карты слушаются."""
        self.tell(CARDS, GS)
        self.cards.flows.clear()
        self.tell(OPEN, 1, path=self.put("a.mod", self.module))
        self.soon(lambda: self.cards.songs)
        time.sleep(0.1)
        self.assertEqual({key: self.state()[key] for key in ("phase", "id", "at")}, dict(phase="opening", id=1, at=0))
        self.tell(PAUSE, 1)
        time.sleep(0.05)
        self.cards.flows.set()
        self.until(phase="paused")
        time.sleep(0.1)
        self.assertEqual((self.state()["at"], self.cards.state), (0, "PAUSED"))
        self.tell(PAUSE, 0)
        self.until(phase="playing", at=lambda at: at > 300)
        self.cards.flows.clear()
        self.tell(OPEN, 2, path="/evo/a.mod")
        self.until(phase="opening", id=2)
        time.sleep(0.1)
        self.tell(SEEK, 20_000)                                                         # не догрузился — с начала, но сразу на нужное место
        self.soon(lambda: "FLUSH" in self.cards.orders and self.cards.orders[-1] != "FLUSH")
        self.cards.flows.set()
        self.until(phase="playing", at=lambda at: at > 15_360)
        self.assertEqual(self.got()[:2], (self.module, [(2, 6, 125)]))
        self.cards.flows.clear()
        self.tell(OPEN, 3, path="/evo/a.mod")
        self.until(phase="opening", id=3)
        time.sleep(0.1)
        self.tell(CARDS, 0)
        self.until(phase="playing", id=3, at=lambda at: at > 100)
        self.assertEqual((self.app.call(self.link, CARD)[0][0], self.cards.owner), (0, 0))

    def test_no_room(self) -> None:
        self.cards.memory = 5000
        self.tell(CARDS, GS)
        self.tell(OPEN, 1, path=self.put("a.mod", self.module))
        self.until(phase="playing", at=lambda at: at > 300)
        self.assertEqual((self.app.call(self.link, CARD)[0][0], len(self.audio.streams)), (0, 1))

    def test_not_for_the_card(self) -> None:
        """Шесть дорожек и незнакомую метку карта не понимает — с ними она виснет. Такие песни звучат как обычно."""
        self.tell(CARDS, GS)
        strange = self.module[:1080] + b"N.T." + self.module[1084:]
        for number, song in enumerate((mod(5, 6), strange), 1):
            self.tell(OPEN, number, path=self.put(f"{number}.mod", song))
            self.until(phase="playing", id=number)
            self.assertEqual((self.app.call(self.link, CARD)[0][0], self.cards.songs), (0, []))


class BarsTest(Bench):
    speed = 1.0

    def test_bars(self) -> None:
        """Столбики спектра: тон виден там, где он есть, полная громкость — почти весь столбик, тишина — ноль."""
        time_ = np.arange(6 * RATE) / RATE
        for number, hertz in enumerate((100, 1000, 8000), 1):
            tone = np.sin(2 * np.pi * hertz * time_) * 32000
            self.tell(OPEN, number, path=self.put(f"{hertz}.wav", wave(np.stack([tone, tone], axis=1))))
            self.until(phase="playing", id=number, at=lambda at: at > 100)
            bars = self.app.call(self.link, BARS, room=32)[1]
            # Слева столбики стоят чаще, чем их различает окно в 1024 отсчёта (43 Гц): там каждый — просто следующие 43 Гц.
            want = max(np.log(hertz / 40) / np.log(500) * 32, 0) if hertz > 600 else hertz / (RATE / 1024) - 1
            with self.subTest(hertz=hertz):
                self.assertLessEqual(abs(int(np.argmax(np.frombuffer(bars, np.uint8))) - want), 1.6, list(bars))
                self.assertGreater(max(bars), 245)
                self.assertLess(sorted(bars)[16], 60)
        self.tell(PAUSE, 1)
        self.until(phase="paused")
        self.assertEqual(max(self.app.call(self.link, BARS, room=32)[1]), 0)


if __name__ == "__main__":
    unittest.main()
