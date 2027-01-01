"""Модуль opl: песни MoonBlaster для карты MoonSound — MWM и MFM.

Записи в микросхему сверены с проигрывателем фирмы Moonsoft на двухстах тридцати семи настоящих песнях и на сотне случайных. Песен и того
проигрывателя в репозитории нет, поэтому здесь лежат отпечатки случайных песен после сверки. Самого ПЗУ YRW801 тоже нет: в проверках вместо него
заголовок первого звука и синус.
"""
import math
import struct
import unittest
import zlib

import moontunes
from bench import ABI, MusicTest, np
from host import OsError
from moontunes import COMMAND, MFM, MWM, SKIP, kit, loop, song
from test_ay import RATE, loudest

OPL4, WAIT = ABI["EVO_CARD_OPL4"], ABI["SOUND_WAIT"]
PARTS = {ABI["SOUND_OPL0"]: 0, ABI["SOUND_OPL1"]: 0x100, ABI["SOUND_WAVE"]: 0x200}
ROM = "/evo/SYSTEM31/SOUNDFONTS/YRW801.ROM"
TICK = 208 * 4 / 49516                                                                  # секунд в тике, 60 раз в секунду
SINE = b"".join(struct.pack(">h", round(20000 * math.sin(2 * math.pi * i / 100))) for i in range(100))
# Набор из одного звука: синус в 441 Гц на ноте 48.
TONE = kit({0: (2 | 0x80, loop(100), SINE)}, [(1, [(255, 0, 12)])])
PRINTS = {"mwm": (0xE7C952DB, 0x5275FBA5, 0xA6C9269E, 0x9C7145FF, 0xC2AFBDCE, 0xD7B97AE3, 0xCC419B52, 0x6563E03C),
          "mfm": (0xCA935349, 0x058B2411, 0xF9117308, 0x02DA59EB, 0xB5CCC5FB, 0x2ED3E199, 0xDE6D34DA, 0x9A173475)}


def rom() -> bytes:
    """Вместо ПЗУ: у всех звуков — один и тот же синус."""
    head = struct.pack(">I", 0x4000 | 2 << 22)[1:] + loop(100)
    return (head * 384).ljust(0x4000, b"\0") + SINE + bytes(0x200000 - 0x4000 - len(SINE))


class MoonTest(MusicTest):
    MODULES = ("opl",)

    def ticks(self, form: dict, *args, **settings) -> tuple:
        """Записи по тикам: [[(регистр, число), …], …]. Регистры второй половины — с 0x100, волн — с 0x200."""
        one = self.open("a.mfm" if form is MFM else "a.mwm", song(form, *args, **settings), mode="CHIPS", cards=OPL4)
        out, time = [[]], 0
        for chip, register, value, more in struct.iter_unpack("<4B", self.read(one)):
            if chip == WAIT:
                time += register | value << 8 | more << 16
                while len(out) <= time // (208 * 4):
                    out.append([])
            else:
                out[-1].append((PARTS[chip] + register, value))
        return one, out

    @staticmethod
    def when(ticks: list, register: int, value: int | None = None) -> list:
        """На каких тиках в регистр писали — это число или любое."""
        return [at for at, tick in enumerate(ticks) for place, number in tick if place == register and value in (None, number)]

    def test_prints(self) -> None:
        """Случайные песни со всеми событиями: записи — те же, что были при сверке."""
        for name, form in (("mwm", MWM), ("mfm", MFM)):
            for seed in range(8):
                one = self.open(f"a.{name}", moontunes.some(form, seed, own=False), mode="CHIPS", cards=OPL4)
                self.assertEqual((name, seed, zlib.crc32(self.read(one))), (name, seed, PRINTS[name][seed]))
                self.close(one)

    def test_about(self) -> None:
        """Название, длина, повтор. Песня, которая повторяется, идёт ещё восемь секунд и стихает."""
        for form, name, title in ((MWM, "mwm", "MoonBlaster Wave"), (MFM, "mfm", "MoonBlaster FM")):
            cells = [{(0, 0): 40, (0, 23): 40}, {(0, 0): 41}, {}]
            data = song(form, cells, order=(0, 1, 2), loop=1, speed=6, name="My song  by Me", begin=[1] * 24)
            step = 16 * 6 * TICK * 1000
            for mode, cards in (("ABOUT", 0), ("CHIPS", OPL4)):
                one = self.open(f"a.{name}", data, mode=mode, cards=cards)
                self.assertEqual((one.format, one.title, one.chip, one.cards), (name, "My song by Me", "YMF278B (OPL4)", OPL4))
                self.assertAlmostEqual(one.length, 3 * step + 8000, delta=60)
                self.assertAlmostEqual(one.loop, step, delta=60)
            once = self.open(f"b.{name}", song(form, cells, order=(0, 1, 2), speed=6, begin=[1] * 24), mode="ABOUT")
            self.assertAlmostEqual(once.length, 3 * step, delta=60)
            self.assertEqual((once.loop, once.title), (0, ""))

    def test_order(self) -> None:
        """Порядок узоров, скорость, сдвиг нот и узор, который кончился раньше. Дорожка 0 — это голос 23."""
        cells = [{(0, 0): 40, (1, COMMAND): SKIP}, {(0, 0): 41, (2, COMMAND): 25 - 3, (4, 0): 97, (5, COMMAND): 52 + 12, (6, 0): 41}]
        for second in (False, True):
            _, ticks = self.ticks(MWM, cells, order=(0, 1), begin=[1] * 24, numbers=[88], second=second)
            self.assertEqual(self.when(ticks, 0x27F, 0x80), [2, 14, 14 + 2 * 6 + 4 * 3])
            self.assertEqual(self.when(ticks, 0x27F, 0x00)[-3:-1], [14 + 2 * 6 + 2 * 3, 14 + 2 * 6 + 4 * 3])
            heights = [dict(tick)[0x237] | dict(tick)[0x24F] << 8 for tick in ticks if 0x237 in dict(tick)]
            self.assertEqual(heights[2] - heights[1], 1 << 12)                          # на октаву выше

    def test_sound(self) -> None:
        """Набор лежит рядом с песней: 441 Гц на ноте 48, 882 — на 60. А без набора песне играть нечем."""
        data = song(MWM, [{(0, 0): 49, (8, 0): 61}], speed=12, begin=[1] * 24, numbers=[176], kit="POWERKIT", volumes=[0])
        with self.assertRaises(OsError) as caught:
            self.open("a.mwm", data)
        self.assertEqual(caught.exception.status, ABI["OS_E_NO_MEDIA"])
        self.assertEqual(self.open("a.mwm", data, mode="ABOUT").cards, 0)               # о песне рассказать можно, а карте набор не загрузить
        self.files.files["/evo/PowerKit.mwk"] = TONE
        for rate in (0, 48000):
            one = self.open("a.mwm", data, rate=rate)
            sound, rate = self.samples(one, self.read(one)), one.rate
            place = lambda seconds: int(seconds * rate)
            for start, pitch in ((.3, 441), (8 * 12 * TICK + .3, 882)):
                self.assertAlmostEqual(loudest(sound[place(start):place(start + 1)][:, 0]) * rate / RATE, pitch, delta=3)
        self.files.files["/evo/PowerKit.mwk"] = TONE[:-1]
        with self.assertRaises(OsError) as caught:
            self.open("a.mwm", data)
        self.assertEqual(caught.exception.status, ABI["OS_E_BAD_VALUE"])

    def test_no_kit(self) -> None:
        """Песня без набора, а играет им: этот голос молчит, остальные звучат."""
        for tracks, silent in (((0,), True), ((0, 1), False)):
            self.files.files[ROM] = rom()
            cells = {(0, track): 40 for track in tracks}
            one = self.open("a.mwm", song(MWM, [cells], begin=[1, 2] + [1] * 22, numbers=[176, 0], volumes=[0, 0]))
            self.assertEqual(np.abs(self.samples(one, self.read(one))).max() < 1e-3, silent)

    def test_rom(self) -> None:
        """Звуки из ПЗУ OPL4: файла с ним нет — играть нечем, а настоящей карте он не нужен. Песне из одних голосов FM — тоже."""
        waves = song(MWM, [{(0, 0): 40}], begin=[1] * 24, numbers=[0])
        with self.assertRaises(OsError) as caught:
            self.open("a.mwm", waves)
        self.assertEqual(caught.exception.status, ABI["OS_E_NO_MEDIA"])
        self.close(self.open("a.mwm", waves, mode="CHIPS", cards=OPL4))
        tone = bytes((0x21, 0x21, 0x3F, 0, 0, 0xF0, 0x0F, 0x0F, 0, 0, 0))
        fm = song(MFM, [{(0, 0): 58}], fm=tone, begin=[1] * 24, sides=[3] * 18 + [0] * 6)
        one = self.open("a.mfm", fm)
        self.assertAlmostEqual(loudest(self.samples(one, self.read(one))[RATE // 4:RATE, 0]), 440, delta=3)
        self.files.files[ROM] = rom()
        one = self.open("a.mwm", waves)
        self.assertGreater(np.abs(self.samples(one, self.read(one))).max(), .05)

    def test_fm(self) -> None:
        """Инструменты FM — числа для регистров по порядку: у простого голоса их одиннадцать, у связанного — двадцать два."""
        single, paired = bytes(range(1, 12)), bytes(range(101, 123))
        _, ticks = self.ticks(MFM, [{(0, 0): 98 + 1, (1, 6): 98 + 1}], pairs=6, fm=bytes(11) + single, paired=bytes(22) + paired, sides=[3] * 18 + [0] * 6, begin=[1] * 24)
        first, second = dict(ticks[1]), dict(ticks[1 + 6])
        groups = (0x20, 0x23, 0x40, 0x43, 0x60, 0x63, 0x80, 0x83, 0xE0, 0xE3)
        self.assertEqual([first[group + place] for place in (0, 8) for group in groups], list(paired[:20]))
        self.assertEqual((first[0xC0], first[0xC3]), (paired[20] | 0x30, paired[21] | 0x30))
        self.assertEqual([second[0x100 + 0x10 + 2 + group] for group in groups] + [second[0x1C8]], [*single[:10], single[10] | 0x30])

    def test_slides(self) -> None:
        """Скольжение: каждый тик высота меняется на одно и то же, а новая нота его кончает."""
        _, ticks = self.ticks(MWM, [{(0, 0): 49, (1, 0): 221 + 3, (3, 0): 49}], begin=[1] * 24, numbers=[0], speed=6)
        heights = [(at, dict(tick)[0x237] | (dict(tick)[0x24F] & 7) << 8) for at, tick in enumerate(ticks) if 0x237 in dict(tick)]
        self.assertEqual([at for at, _ in heights], [2, *range(9, 20), 20])
        self.assertEqual({second - first for (_, first), (_, second) in zip(heights[:-1], heights[1:-1])}, {12})
        self.assertEqual(heights[-1][1], heights[0][1])

    def test_seek(self) -> None:
        """После перемотки звучит то же, что и подряд — и в первом круге, и во втором."""
        self.files.files["/evo/a.mwk"] = TONE
        cells = [{(line, 0): 37 + 3 * line for line in range(0, 16, 2)}, {(line, 1): 61 - line for line in range(0, 16, 4)}]
        data = song(MWM, cells, order=(0, 1), loop=1, speed=8, begin=[1] * 24, numbers=[176], kit="A")
        one = self.open("a.mwm", data)
        whole = self.samples(one, self.read(one))
        self.assertAlmostEqual(len(whole) / one.rate, one.length / 1000, delta=.1)
        for ms in (1100, 3000, 5000, 0):
            ret, _ = self.do("SEEK", one.number, ms)
            self.assertAlmostEqual(ret[0], ms, delta=1)
            start = ret[0] * one.rate // 1000
            part, same = self.samples(one, self.read(one, 9000 * 8))[1000:7000, 0], whole[start + 1000:start + 7000, 0]
            self.assertAlmostEqual(loudest(part), loudest(same), delta=8)

    def test_spoiled(self) -> None:
        """Обрезанный и испорченный файл: отказ или музыка, но не сбой."""
        self.files.files[ROM] = rom()
        for form, name in ((MWM, "mwm"), (MFM, "mfm")):
            data = moontunes.some(form, 1, own=False)
            for size in (6, 7, 200, 290, 500, 820, 900, len(data) - 700, len(data) - 1):
                self.whole_or_refused(f"a.{name}", data[:size])
            for at in (6, 7, 6 + form["speed"], 6 + form["timer"], *range(form["size"] + 6, form["size"] + 26, 3)):
                self.whole_or_refused(f"a.{name}", data[:at] + b"\xEE" + data[at + 1:])

    def whole_or_refused(self, name: str, data: bytes) -> None:
        try:
            one = self.open(name, data)
        except OsError as why:
            self.assertEqual(why.status, ABI["OS_E_BAD_VALUE"])
        else:
            self.read(one, 20000)
            self.close(one)


if __name__ == "__main__":
    unittest.main()
