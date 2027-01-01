"""Модуль ay: песни TFM Music Maker. Что стоит в клетках узора, то и должно прийти в регистры двух YM2203."""
import struct
import unittest

from aytunes import tfe_of, voice_of
from bench import MusicTest
from test_ay import FM, FM0, FM1, RATE, WAIT, loudest

NOTES = (707, 749, 793, 840, 890, 943, 999, 1059, 1122, 1189, 1259, 1334, 1413)


def pitch(tone: float) -> int:
    """Что записано в паре регистров высоты для ноты: полутонов от самой низкой, доли — тридцать вторые."""
    note, part = divmod(round(tone * 32), 32)
    return note // 12 * 2048 + NOTES[note % 12] + (NOTES[note % 12 + 1] - NOTES[note % 12]) * part // 32


class TfeTest(MusicTest):
    MODULES = ("ay",)

    def play(self, patterns: dict, order: tuple = (0,), instruments: tuple = (voice_of(),), **more) -> tuple:
        """Записи по тикам: [(регистр, значение), …], вторая микросхема — регистры с 256."""
        one = self.open("a.tfe", tfe_of(list(order), patterns, list(instruments), **more), mode="CHIPS", cards=FM)
        ticks = [[]]
        for chip, register, value, _ in struct.iter_unpack("<4B", self.read(one)):
            if chip == WAIT:
                ticks.append([])
            else:
                ticks[-1].append((register + 256 * (FM0, FM1).index(chip), value))
        return one, ticks[:-1]

    @staticmethod
    def pitches(ticks: list, voice: int = 0) -> list:
        """Высота голоса на каждом тике."""
        found, regs = [], {}
        for tick in ticks:
            regs.update(tick)
            found.append(regs.get(0xA4 + voice, 0) << 8 | regs.get(0xA0 + voice, 0))
        return found

    @staticmethod
    def keys(ticks: list, voice: int = 0) -> list:
        """Когда нажимали (+) и отпускали (-) клавишу: [(тик, знак)]"""
        chip, number = divmod(voice, 3)
        return [(at, "+" if value >> 4 else "-") for at, tick in enumerate(ticks) for register, value in tick if register == 0x28 + 256 * chip and value & 3 == number]

    def test_instrument(self) -> None:
        """Запись инструмента по регистрам. Шесть голосов — три на первой микросхеме и три на второй."""
        voice = [4, 5] + [3, 253, 100, 2, 1, 2, 3, 4, 6, 0] + [1, 2, 90, 0, 31, 31, 31, 15, 15, 0] * 3
        one, ticks = self.play({0: (4, {(4, 0): (57, 31, 1)})}, instruments=(voice,), title="Песня", author="Кто-то")
        self.assertEqual((one.title, one.artist, one.length, one.format, one.voices), ("Песня", "Кто-то", 4 * 6 * 20, "tfe", 6))
        regs = {}
        for register, value in ticks[0]:
            regs[register] = value
        base = 256 + 1
        self.assertEqual(regs[base + 0xB0], 4 | 5 << 3)
        self.assertEqual([regs[base + register] for register in (0x30, 0x50, 0x60, 0x70, 0x80)], [7 << 4 | 3, 2 << 6 | 30, 29, 28, 6 << 4 | 11])
        self.assertEqual([regs[base + register] for register in (0x34, 0x54, 0x64, 0x74, 0x84)], [2 << 4 | 1, 0, 0, 0, 15 << 4])
        self.assertEqual([regs[base + 0x40 + 4 * number] for number in range(4)], [27, 37, 37, 37])
        self.assertEqual(regs[base + 0xA4] << 8 | regs[base + 0xA0], pitch(57))
        self.assertEqual(self.keys(ticks, 4), [(0, "-"), (0, "+")])
        self.assertEqual(self.keys(ticks, 0), [])

    def test_sound(self) -> None:
        """Нота ля первой октавы — 440 Гц."""
        one = self.open("b.tfe", tfe_of([0], {0: (16, {(0, 0): (57, 31, 1)})}, [voice_of(7)]))
        self.assertAlmostEqual(loudest(self.samples(one, self.read(one))[RATE // 4:, 0]), 440, delta=3)

    def test_volume(self) -> None:
        """Громкость голоса меняет только операторы, которые слышны сами: у схемы 4 это третий и четвёртый."""
        cells = {(0, 0): (40, 31, 1), (0, 1): (None, 16, 0), (0, 2): (None, 0, 0, 10, 0x08)}
        _, ticks = self.play({0: (3, cells)}, instruments=(voice_of(4, total=107),))
        totals = lambda tick: [dict(ticks[tick])[0x40 + 4 * number] for number in range(4)]
        self.assertEqual(totals(0), [20] * 4)
        soft = 127 - 107 * 0x6E // 127
        self.assertEqual(totals(6), [20, 20, soft, soft])
        soft = 127 - 107 * 0x64 // 127                                                   # шесть тиков по восьми восьмых — на шесть ступеней тише
        self.assertEqual(totals(17), [20, 20, soft, soft])

    def test_tempo(self) -> None:
        """Строки с чётной и нечётной скоростью идут попеременно, а команда меняет обе."""
        cells = {(0, line): (20 + line, 31, 1) for line in range(8)}
        cells[1, 4] = (None, 0, 0, 15, 0x31, 15, 0x01)
        one, ticks = self.play({0: (8, cells)}, speeds=(5, 2, 2))
        # Две строки по 5, две по 2; с пятой — 3 и 1, меняются через строку: её номер в круге — 4 % 4 = 0.
        self.assertEqual([at for at, sign in self.keys(ticks) if sign == "+"], [0, 5, 10, 12, 14, 17, 18, 21])
        self.assertEqual(one.length, 22 * 20)

    def test_order_and_loop(self) -> None:
        """Порядок, место повтора и повтор куска внутри узора."""
        first = {(0, 0): (10, 31, 1), (0, 1): (11, 31, 1, 14, 0x60), (0, 2): (12, 31, 1, 14, 0x62)}
        one, ticks = self.play({7: (4, first), 200: (2, {(0, 0): (30, 31, 1)})}, order=(7, 200, 7), speeds=(2, 2, 1), again=1)
        tones = self.pitches(ticks)
        # Узор 7: строка 0, потом трижды строки 1 и 2, потом 3; узор 200; снова 7 — и повторы внутри него снова.
        self.assertEqual(tones[::2][:8], [pitch(note) for note in (10, 11, 12, 11, 12, 11, 12, 12)])
        self.assertEqual(tones[16], pitch(30))
        self.assertEqual(one.loop, 16 * 20)
        self.assertEqual(one.length, (16 + 4 + 16) * 20)

    def test_bends(self) -> None:
        """Скольжение, переход к ноте, дрожание и аккорд."""
        cells = {(0, 0): (40, 31, 1, 1, 16), (0, 1): (None, 0, 0), (0, 2): (43, 0, 0, 3, 32), (0, 3): (None, 0, 0, 0, 0x47), (0, 4): (None, 0, 0, 0, 0xFF), (0, 5): (50, 0, 0, 4, 0x48)}
        _, ticks = self.play({0: (6, cells)}, speeds=(4, 4, 1))
        tones = self.pitches(ticks)
        self.assertEqual(tones[:4], [pitch(40 + .5 * step) for step in (1, 2, 3, 4)])
        self.assertEqual(tones[4:8], [pitch(42)] * 4)
        self.assertEqual(tones[8:12], [pitch(43)] * 4)                                   # дошли и остановились
        self.assertEqual(sorted(set(tones[12:16])), [pitch(43), pitch(47), pitch(50)])
        self.assertEqual(tones[16:20], [pitch(43)] * 4)
        self.assertEqual(tones[20:24], [pitch(50 + shift * 16 // 256 / 32) for shift in (0, 97, 181, 236)])

    def test_note_commands(self) -> None:
        """Повтор ноты, обрыв, задержка и отпускание."""
        cells = {(0, 0): (40, 31, 1, 14, 0x92), (0, 1): (41, 0, 0, 14, 0xC3), (0, 2): (42, 0, 0, 14, 0xD2), (0, 3): (-1, 0, 0)}
        _, ticks = self.play({0: (4, cells)}, speeds=(6, 6, 1))
        found = self.keys(ticks)
        self.assertEqual([at for at, sign in found if sign == "+"], [0, 0, 2, 4, 6, 14])
        self.assertIn((9, "-"), found)
        self.assertEqual(found[-1], (18, "-"))

    def test_third_voice(self) -> None:
        """Особый режим третьего голоса: у каждого оператора своя высота."""
        cells = {(2, 0): (40, 31, 1, 11, 0x01, 11, 0x13, 11, 0x25, 11, 0x37), (2, 1): (41, 0, 0, 11, 0x00)}
        _, ticks = self.play({0: (2, cells)})
        regs = dict(ticks[0])
        self.assertEqual(regs[0x27], 0x40)
        self.assertEqual([regs[low + 4] << 8 | regs[low] for low in (0xA2, 0xA8, 0xAA, 0xA9)], [pitch(note) for note in (40, 43, 45, 47)])
        self.assertEqual(dict(ticks[6])[0x27], 0)

    def test_refused(self) -> None:
        good = tfe_of([0], {0: (4, {(0, 0): (40, 31, 1)})}, [voice_of()])
        for bad in (good[:8], good[:30], b"TFMfmtV2" + b"\x80" * 40):
            self.assertIn(self.refused("c.tfe", bad), ("OS_E_BAD_VALUE", "OS_E_NOT_FOUND"))


if __name__ == "__main__":
    unittest.main()
