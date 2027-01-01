"""Модуль saa: песни для SAA1099.

Записи в регистры сверены с проигрывателем SAA.ELF для платы ESP32-S3 — на настоящих песнях и на случайных из `saatunes.py`, а звук микросхемы — с
SAASound. Самих песен и тех программ в репозитории нет, поэтому здесь лежат ОТПЕЧАТКИ сверенного звука — `saatunes.json`. Новые отпечатки (после
сверки с эталоном!):

  python test_saa.py --new
"""
import random
import struct
import sys
import unittest

import saatunes
from bench import ABI, F32, HERE, LEVELS, PrintsTest, np, renew
from host import OsError
from test_ay import RATE, loudest, power

SAA, CHIP, WAIT = ABI["EVO_CARD_SAA"], ABI["SOUND_SAA"], ABI["SOUND_WAIT"]


def song(voices: dict, *more: bytes, rows: int = 64, samples: tuple = ((0x11, 0, 0xFF),)) -> bytes:
    """Простая песня: у голоса — команды первой строки, дальше он молчит. Образец — (что звучит и бит изгиба, изгиб, громкость), без конца."""
    data = bytearray(b"\0" * 10 + b"ETracker (C) BY ESI.")

    def add(block: bytes) -> int:
        data.extend(block)
        return len(data) - len(block)
    places = [add(b"\xFE" + bytes((flags, bend, loud)) + b"\xFC") for flags, bend, loud in samples]
    tracks = [add(voices.get(voice, b"") + bytes([0xD2 + min(rows - 1, 45)]) + (bytes([0xD2 + rows - 47]) if rows > 46 else b"") + b"\x51") for voice in range(6)]
    empty = add(b"\xFF")
    order = add(b"\0\xFF")
    tables = [add(struct.pack(f"<{len(table)}H", *table)) for table in (tracks, places, [empty] * 32)]
    data[:10] = struct.pack("<5H", order, *tables, add(b"\x55\0"))
    return bytes(data)


NOTE = lambda number, sample=0: bytes([0x52 + sample, 0x72 + number])                      # выбрать образец и взять ноту
TONES = (5, 0x21, 0x3C, 0x55, 0x6D, 0x84, 0x99, 0xAD, 0xC0, 0xD2, 0xE3, 0xF3)


def hertz(note: int) -> float:
    """Высота ноты: формула из описания микросхемы."""
    return 15625 * 2 ** (note // 12) / (511 - TONES[note % 12])


class SaaTest(PrintsTest):
    MODULES = ("saa",)
    PRINTS = HERE / "saatunes.json"
    MAKERS = saatunes.MAKERS
    SEEDS = {"saa": range(16)}

    def test_songs(self) -> None:
        self.same("saa")

    def test_about(self) -> None:
        data = saatunes.etracker(2)
        for mode in ("PCM", "ABOUT"):
            one = self.open("a.cop", data, mode=mode)
            self.assertEqual((one.length, one.loop, one.voices, one.songs, one.instruments, one.chip, one.cards), (11700, 4960, 6, 1, 2, "SAA1099", SAA))
        self.assertIn("E-Tracker", one.name)
        self.assertEqual(self.open("a.txt", data, mode="ABOUT").length, 11700)             # узнаём по содержимому, имя ни при чём

    def test_tone_and_side(self) -> None:
        """Нота звучит на своей высоте, а громкость слева и справа у каждого голоса своя."""
        for voice, note, loud, sides in ((0, 45, 0x0F, (1, 0)), (3, 57, 0xF0, (0, 1)), (5, 33, 0xFF, (1, 1))):
            one, sound = self.whole("a.saa", song({voice: NOTE(note)}, samples=((0x11, 0, loud),)))
            self.assertEqual((one.length, one.rate, one.sample, len(sound)), (7680, RATE, F32, round(7.68 * RATE)))
            part = sound[RATE:3 * RATE]
            for side, wanted in enumerate(sides):
                if wanted:
                    self.assertAlmostEqual(loudest(part[:, side]), hertz(note), delta=.6)
                    self.assertGreater(power(part[:, side]), .1)
                else:
                    self.assertLess(power(part[:, side]), 1e-6)

    def test_square(self) -> None:
        """Гудок — ровные ступеньки: одни нечётные обертона, каждый слабее в свой номер раз, и никакого лишнего писка."""
        _, sound = self.whole("b.saa", song({0: NOTE(48)}))
        base = hertz(48)
        found = np.abs(np.fft.rfft(sound[RATE:2 * RATE, 0] * np.blackman(RATE))) ** 2
        peak = [np.sqrt(found[int(base * n) - 4:int(base * n) + 6].sum()) for n in range(1, 20)]
        for n in range(1, 20):
            if n % 2:
                self.assertAlmostEqual(peak[0] / peak[n - 1] / n, 1, delta=.01)
            else:
                self.assertLess(peak[n - 1], peak[0] * 1e-3)
        found[[int(base * n) + i for n in range(1, int(RATE / 2 / base) + 1) for i in range(-4, 6) if int(base * n) + i < len(found)]] = 0
        self.assertLess(np.sqrt(found[20:20000].max()), peak[0] * 1.5e-3)

    def test_noise(self) -> None:
        """Шум: слышны все частоты сразу. Вчетверо более редкие шаги — и верхние частоты пропали."""
        parts = []
        for source in (0, 2):
            _, sound = self.whole("c.saa", song({0: NOTE(48)}, samples=((0x21 | source << 6, 0, 0xFF),)))
            found = np.abs(np.fft.rfft(sound[RATE:5 * RATE, 0])) ** 2 / 4
            parts.append([found[at * 4:(at + 1000) * 4].mean() for at in (1000, 3000, 5000, 7300, 15000)])
        self.assertLess(max(parts[0]) / min(parts[0]), 4)
        self.assertGreater(parts[1][0] / parts[1][3], 20)

    def test_envelope(self) -> None:
        """Огибающую шагает второй голос тройки, а слышна она на третьем: пила вниз на каждые шестнадцать полуволн."""
        slow = 0                                                                         # самая низкая нота второго голоса
        _, sound = self.whole("d.saa", song({1: NOTE(slow, 1), 2: b"\x24" + NOTE(60)}, samples=((0x11, 0, 0xFF), (0x01, 0, 0))))
        turn = 16 / (2 * hertz(slow)) * RATE                                              # один зубец, отсчётов
        at = 2 * RATE
        loud = [power(sound[int(at + turn * n / 16):int(at + turn * (n + 1) / 16), 0]) for n in range(48)]
        start = max(range(17), key=lambda n: loud[n] - loud[n - 1] if n else 0)
        first, again = loud[start:start + 14], loud[start + 16:start + 30]
        self.assertLess(max(abs(a - b) for a, b in zip(first, again)), .25 * max(first))
        self.assertGreater(first[1], 2.5 * first[9])

    def played(self, song, room: int = 4096) -> list:
        """[(тик, регистр, число)]"""
        raw, tick, found = self.read(song, room=room), 0, []
        for at in range(0, len(raw), 4):
            chip, register, value, more = raw[at:at + 4]
            if chip == WAIT:
                tick += register | value << 8 | more << 16
            else:
                self.assertEqual((chip, more), (CHIP, 0))
                found.append((tick, register, value))
        return found

    def test_card(self) -> None:
        """Карте идут записи в регистры: в первом тике все, а дальше только то, что переменилось. С середины песни — то же, что с начала до неё."""
        data = saatunes.etracker(1)
        one = self.open("a.saa", data, mode="CHIPS", cards=SAA)
        self.assertEqual((one.sample, one.rate, one.step, one.cards, one.length), (0, 50, 1, SAA, 10560))
        found = self.played(one)
        self.assertEqual([register for tick, register, _ in found if tick == 0 and register < 24], [0, 1, 2, 3, 4, 5, 8, 9, 10, 11, 12, 13, 16, 17, 18, 20, 21, 22])
        now, states = {}, {}
        for tick, register, value in found:
            self.assertTrue(register >= 24 or now.get(register) != value)
            now[register] = value
            states[tick] = dict(now)
        for ms in (7000, 100, 0):
            self.assertEqual(self.do("SEEK", one.number, ms)[0][0], ms)
            begin = self.played(one)
            last = max(tick for tick in states if tick <= ms // 20)
            self.assertEqual({register: value for tick, register, value in begin if tick == 0}, states[last])
            rest = [(tick - ms // 20, register, value) for tick, register, value in found if tick > ms // 20]
            self.assertEqual([item for item in begin if item[0]], rest)

    def test_seek(self) -> None:
        """С любого места песня звучит так же, как если бы до него доиграли: разница — только в том, на каком месте волны нота."""
        one, wanted = self.whole("f.saa", song({0: NOTE(45), 4: NOTE(52)}))
        two = self.open("f.saa", song({0: NOTE(45), 4: NOTE(52)}))
        for ms in (5000, 20, 7000):
            self.assertEqual(self.do("SEEK", two.number, ms)[0][0], ms)
            sound = self.samples(two, self.read(two))
            self.assertAlmostEqual(len(sound), len(wanted) - ms * RATE // 1000, delta=1)
            tail = sound[len(sound) // 2:]
            self.assertAlmostEqual(power(tail) / power(wanted[-len(tail):]), 1, delta=.05)
        self.assertEqual(self.do("SEEK", two.number, 1 << 30)[0][0], 7680)
        self.assertEqual(self.read(two), b"")

    def test_levels(self) -> None:
        one = self.open("h.saa", song({0: NOTE(45), 4: NOTE(52, 1)}, samples=((0x11, 0, 0x3F), (0x11, 0, 0x50))))
        self.read(one, RATE * 8)
        _, count, found = LEVELS.unpack(self.do("LEVELS", one.number, room=LEVELS.size)[1])
        self.assertEqual((count, list(found[:6])), (6, [255, 0, 0, 0, 85, 0]))

    def test_spoiled(self) -> None:
        noise, played = random.Random(31), 0
        for turn in range(160):
            bad = bytearray(saatunes.etracker(turn % 8))
            for _ in range(noise.choice((1, 5, 40))):
                bad[noise.randrange(len(bad))] = noise.randrange(256)
            if turn % 4 == 3:
                del bad[noise.randrange(len(bad)):]
            try:
                one = self.open("x.saa", bytes(bad))
                self.assertTrue(np.isfinite(self.samples(one, self.read(one, 600000))).all())
                self.do("SEEK", one.number, noise.randrange(60000))
                self.read(one, 60000)
                self.close(one)
                played += 1
            except OsError as why:
                self.assertIn(why.status, (ABI["OS_E_BAD_VALUE"], ABI["OS_E_NOT_FOUND"]), turn)
        self.assertGreater(played, 20)


if __name__ == "__main__":
    if "--new" in sys.argv:
        renew(SaaTest())
    else:
        unittest.main()
