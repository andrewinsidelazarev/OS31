"""Модуль ay: VTX, FXM, Flash Tracker и музыка из игр (.ay).

Песни здесь составлены вручную — видно, что должно оказаться в регистрах и когда. Процессор Z80 модуля сверен с независимым эмулятором: все
команды на случайных данных и тысячи тиков настоящих песен дают одно и то же.
"""
import struct
import unittest

import aytunes
from aytunes import ay_of, fls_of, fxm_of, vtx_of, z80_player
from bench import ABI, F32, MusicTest, np
from test_ay import AY, AY0, CLOCK, LEVELS, RATE, WAIT, loudest, power

QUIET = 255                                                                            # «форму огибающей не трогать»


def row(**values: int) -> list:
    """Регистры одного тика: r0=…, r7=…"""
    return [values.get(f"r{register}", 56 if register == 7 else QUIET if register == 13 else 0) for register in range(14)]


class ZxAyTest(MusicTest):
    MODULES = ("ay",)

    def ticks(self, name: str, data: bytes, count: int = 1 << 20, **more) -> tuple:
        """Песня глазами карты: что записали в регистры на каждом тике."""
        one = self.open(name, data, mode="CHIPS", cards=AY, **more)
        self.assertNotEqual(one.sample, F32, "карта должна получить записи")
        found = [{}]
        while len(found) <= count and (raw := self.read(one, 16000)):
            for chip, register, value, _ in struct.iter_unpack("<4B", raw):
                if chip == WAIT:
                    found.append({})
                else:
                    self.assertEqual(chip, AY0)
                    found[-1][register] = value
        return one, found[:-1]

    def state(self, ticks: list, until: int) -> dict:
        """Что стоит в регистрах на этом тике."""
        return {register: value for tick in ticks[:until + 1] for register, value in tick.items()}

    # ---- VTX ----

    def test_vtx(self) -> None:
        """Регистры те же, что записаны, подписи и место повтора — тоже."""
        song = [row(r0=number, r1=1, r8=12, r13=9 if number % 20 == 0 else QUIET) for number in range(120)]
        one, ticks = self.ticks("a.vtx", vtx_of(song, again=40, title="Песня", author="Кто-то"))
        self.assertEqual((one.length, one.loop, one.title, one.artist, one.chip, one.format), (2400, 800, "Песня", "Кто-то", "AY-3-8910", "vtx"))
        self.assertEqual(len(ticks), 120)
        for number in (0, 1, 19, 20, 77, 119):
            self.assertEqual({key: value for key, value in self.state(ticks, number).items() if key != 13}, dict(enumerate(song[number][:13])))
        self.assertEqual([number for number, tick in enumerate(ticks) if 13 in tick], [0, 20, 40, 60, 80, 100])

    def test_vtx_places(self) -> None:
        """Голоса стоят там, где сказано в файле, а высота — по его частоте."""
        for places, sides in ((0, "111"), (1, "l1r"), (2, "lr1"), (3, "1lr"), (4, "rl1"), (5, "1rl"), (6, "r1l")):
            for voice in range(3):
                song = [row(**{f"r{2 * voice}": 200, "r7": 63 & ~(1 << voice), f"r{8 + voice}": 15})] * 60
                one = self.open("b.vtx", vtx_of(song, places=places, clock=2000000))
                sound = self.samples(one, self.read(one))
                left, right = power(sound[:, 0]), power(sound[:, 1])
                found = "1" if abs(left - right) < .01 else "l" if left > right else "r"
                self.assertEqual(found, sides[voice], (places, voice))
                self.assertAlmostEqual(loudest(sound.sum(axis=1)), 2000000 / 16 / 200, delta=2)
                self.close(one)

    def test_vtx_yamaha(self) -> None:
        """У YM2149 середина громкости тише: растёт она ровнее."""
        song = [row(r0=200, r7=62, r8=15)] * 50 + [row(r0=200, r7=62, r8=11)] * 50
        ratio = {}
        for chip in (b"ay", b"ym"):
            one = self.open("c.vtx", vtx_of(song, chip))
            sound = self.samples(one, self.read(one))[:, 0]
            ratio[chip] = power(sound[RATE * 3 // 2:]) / power(sound[RATE // 4:RATE // 2])
            self.close(one)
        self.assertGreater(ratio[b"ay"], ratio[b"ym"] * 1.2)

    def test_card_clock(self) -> None:
        """Записи для микросхемы с другой частотой на карте Evo звучат на своей высоте."""
        song = [row(r0=100, r1=0, r6=10, r11=200)] * 10
        for clock, period, noise, slope in ((1000000, 177, 18, 355), (1773400, 100, 10, 200), (1750000, 100, 10, 200), (3546800, 50, 5, 100)):
            _, ticks = self.ticks("d.vtx", vtx_of(song, clock=clock))
            regs = self.state(ticks, 5)
            self.assertEqual((regs[0] | regs[1] << 8, regs[6], regs[11] | regs[12] << 8), (period, noise, slope), clock)

    def test_vtx_old(self) -> None:
        """Самые первые записи: подпись большими буквами, и подписей внутри только две."""
        song = [row(r0=number) for number in range(30)]
        new = vtx_of(song, title="Tom", author="Jerry")
        old = b"AY" + new[2:10] + new[12:16] + b"Tom\0Jerry\0" + new[new.index(b"Note\0") + 5:]
        one, ticks = self.ticks("e.vtx", old)
        self.assertEqual((one.title, one.artist, self.state(ticks, 29)[0]), ("Tom", "Jerry", 29))

    # ---- FXM ----

    def test_fxm(self) -> None:
        """Нота, тембр, узор высоты, подпрограмма, повтор и сдвиг."""
        parts = {"loud": [15, 3, 9, 200], "flat": [0, 0x80, "flat"], "slide": [2, 0x80, "slide"], "call": [0x3C, 7, 0x89]}
        voice = [0x88, 0, 0x87, "loud", 0x86, "slide", 0x31, 10, 0x86, "flat", 0x82, 3, 0x32, 5, 0x83, 0x88, 12, 0x25, 4, 0x81, "call", 0, 106, 0x80, "a"]
        rest = [0, 142, 0x80]
        one, ticks = self.ticks("f.fxm", fxm_of(voice, [*rest, "b"], [*rest, "c"], parts=parts), 200)
        # 0x31 — нота 440 Гц, период 252; каждый тик узор прибавляет 2. Потом трижды по 5 тиков нота выше, нота через октаву сдвига, подпрограмма, пауза.
        self.assertEqual([self.state(ticks, tick)[0] for tick in (0, 1, 9)], [252, 254, 270 & 255])
        self.assertEqual([self.state(ticks, tick)[8] for tick in (0, 2, 3, 9)], [15, 15, 9, 9])
        self.assertEqual([self.state(ticks, tick)[8] for tick in (10, 12, 13, 15, 18, 20, 23)], [15, 15, 9, 15, 9, 15, 9])
        self.assertEqual([self.state(ticks, tick)[0] for tick in (10, 24, 25)], [0xEE, 0xEE, 0xFC])
        self.assertEqual(self.state(ticks, 36)[8], 0)                                    # пауза
        self.assertEqual((one.length, one.loop), (142 * 20, 0))
        self.assertEqual(self.state(ticks, 41)[7] & 9, 8)                                # шум выключен, гудок включён

    def test_fxm_end(self) -> None:
        """Песня, которая доиграла и дальше только молчит, кончается, а не повторяет тишину."""
        parts = {"loud": [15, 200], "flat": [0, 0x80, "flat"], "hush": [0, 10, 0x80, "hush"]}
        voice = [0x87, "loud", 0x86, "flat", 0x31, 100, 0x33, 60, 0x80, "hush"]
        one = self.open("g.fxm", fxm_of(voice, [0, 10, 0x80, "b"], [0, 10, 0x80, "c"], parts=parts))
        self.assertEqual((one.length, one.loop), (160 * 20, 0))

    # ---- Flash Tracker ----

    def test_fls(self) -> None:
        """Адрес, с которого песня лежала в памяти, найден, и по нему читаются ноты, образцы и орнаменты."""
        steady = (1, 32, [value for _ in range(32) for value in (12, 0x80, 0)])
        short = (0, 1, [value for step in range(32) for value in (15 - step // 3, 0x80 if step else 5, 0)])
        lines = [bytes((0xA2, 0x61, 0x72, 33)), bytes((0xA2, 0x60, 0x70, 45)), bytes((0xA2, 0x8A, 40, 0x60, 57))]
        rest = [bytes((0xA2, 0x80))] * 3
        chord = [step % 3 * 4 for step in range(32)]
        data = fls_of(4, [1, 2, 1], [lines, rest], [steady, short], [[0] * 32, chord])
        one, ticks = self.ticks("h.fls", data)
        self.assertEqual((one.length, len(ticks)), (3 * 2 * 4 * 20, 24))
        first, table = self.state(ticks, 0), [0xEF8, 0xE10, 0xD60, 0xC80, 0xBD8, 0xB28, 0xA88, 0x9F0, 0x960, 0x8E0, 0x858, 0x7E0]
        period = lambda note: table[note % 12] >> note // 12
        self.assertEqual([first[2] | first[3] << 8, first[4] | first[5] << 8], [period(45), period(57)])
        self.assertEqual([self.state(ticks, tick)[0] | self.state(ticks, tick)[1] << 8 for tick in range(4)], [period(33), period(37), period(41), period(33)])
        self.assertEqual((first[8], first[9], first[10], first[13], first[11], first[6]), (15, 12, 12 | 16, 10, 40, 5))
        self.assertEqual((first[7] & 9, self.state(ticks, 1)[7] & 9), (0, 8))              # шум — только на первом шаге образца
        self.assertEqual([self.state(ticks, 8)[8 + voice] for voice in range(3)], [0] * 3)  # второй узор — тишина
        for base in (0x6000, 0x9C41, 0xE000):
            one, moved = self.ticks("i.fls", fls_of(4, [1, 2, 1], [lines, rest], [steady, short], [[0] * 32, chord], base))
            self.assertEqual(moved, ticks, base)

    # ---- .ay ----

    @staticmethod
    def program(*ticks: dict, amstrad: bool = False) -> dict:
        table = b"".join(b"".join(map(bytes, tick.items())) + b"\xFF" for tick in ticks) + b"\xFE"
        return {"points": (0xF000, 0x8000, 0x8010), "blocks": {0x8000: z80_player(table, amstrad)}}

    def test_ay(self) -> None:
        """Программа из файла выполняется, и всё, что она пишет в порты, доходит до микросхемы. Песен в файле две."""
        notes = [{0: 10 * number, 1: 1, 7: 62, 8: 15} for number in range(1, 6)]
        songs = [{"name": "Первая", "length": 100, "fade": 25, **self.program(*notes)}, {"name": "Вторая", "length": 30, **self.program({0: 99, 8: 5})}]
        data = ay_of(songs, "Автор", first=1)
        one, ticks = self.ticks("j.ay", data, song=ABI["MUSIC_MAIN"])
        self.assertEqual((one.title, one.artist, one.songs, one.song, one.length, ticks[1]), ("Вторая", "Автор", 2, 1, 600, {0: 99, 8: 5}))
        one, ticks = self.ticks("j.ay", data)
        self.assertEqual((one.title, one.song, one.length, len(ticks)), ("Первая", 0, 2500, 125))
        self.assertEqual(ticks[1:12], [*notes, *notes, notes[0]])

    def test_ay_fade(self) -> None:
        """В конце песня стихает, и высота её гудка — та, что у ZX Spectrum."""
        one = self.open("k.ay", ay_of([{"length": 100, "fade": 100, **self.program({0: 200, 1: 0, 7: 62, 8: 15})}]))
        sound = self.samples(one, self.read(one))[:, 0]
        self.assertAlmostEqual(loudest(sound[:RATE]), CLOCK / 16 / 200, delta=2)
        loud = [power(sound[int(RATE * at):int(RATE * (at + .1))]) for at in (.5, 1.8, 2.95, 3.85)]
        self.assertAlmostEqual(loud[1] / loud[0], 1, delta=.02)
        self.assertAlmostEqual(loud[2] / loud[0], .5, delta=.03)
        self.assertLess(loud[3] / loud[0], .1)

    def test_ay_amstrad(self) -> None:
        """У Amstrad CPC другие порты и другая частота микросхемы."""
        data = ay_of([{"length": 100, **self.program({0: 100, 1: 0, 7: 62, 8: 15}, amstrad=True)}])
        one = self.open("l.ay", data)
        self.assertAlmostEqual(loudest(self.samples(one, self.read(one))[RATE // 2:, 0]), 1000000 / 16 / 100, delta=2)
        self.close(one)
        _, ticks = self.ticks("l.ay", data)
        self.assertEqual(self.state(ticks, 3)[0], 177)

    def test_ay_beeper(self) -> None:
        """Гудок ZX Spectrum: программа сама дёргает провод, и карта Evo тут не поможет."""
        # LD A,E / XOR 16 / LD E,A / OUT (254),A / LD B,n / DJNZ $ / JR начало: полупериод — 4+7+4+11+7+13*n-5+12 тактов
        count = 100
        loop = bytes((0x7B, 0xEE, 16, 0x5F, 0xD3, 254, 0x06, count, 0x10, 254, 0x18, 244))
        data = ay_of([{"length": 100, "points": (0xF000, 0x8000, 0), "blocks": {0x8000: loop}}])
        one = self.open("m.ay", data, mode="CHIPS", cards=255)
        self.assertEqual((one.sample, one.cards, one.chip, one.voices), (F32, 0, "Beeper", 4))
        sound = self.samples(one, self.read(one))
        self.assertAlmostEqual(loudest(sound[RATE // 2:RATE, 0]), 3_500_000 / (2 * (40 + 13 * count)), delta=3)
        self.assertAlmostEqual(power(sound[:, 0]), power(sound[:, 1]), delta=1e-3)
        levels = LEVELS.unpack(self.do("LEVELS", one.number, room=LEVELS.size)[1])
        self.assertGreater(levels[2][3], 100)

    def test_ay_own_interrupts(self) -> None:
        """Адреса проигрывателя в файле нет: программа сама включила свои прерывания (IM 2) и ждёт их."""
        # Таблица прерываний — 257 байтов 0x91 с адреса 0x9000, обработчик — по 0x9191: включить регистр 8 и вернуться.
        begin = bytes.fromhex("3E90 ED47 ED5E 01FDFF 3E08 ED79 1E00 FB C9")
        handler = bytes.fromhex("F5 C5 1C 01FDBF 7B E60F ED79 C1 F1 FB ED4D")
        data = ay_of([{"length": 60, "points": (0xF000, 0x8000, 0), "blocks": {0x8000: begin, 0x9000: b"\x91" * 257, 0x9191: handler}}])
        _, ticks = self.ticks("n.ay", data)
        self.assertEqual([tick.get(8) for tick in ticks[2:20]], [(ticks[2][8] + number) % 16 for number in range(18)])

    def test_ay_speech(self) -> None:
        """Речь и барабаны: громкость голоса меняют много раз за тик, и каждое изменение должно встать на своё место."""
        # LD A,D / XOR 15 / LD D,A / OUT (C),A / LD B,n / DJNZ $ / LD B,0xBF / JR начало: полупериод — 4+7+4+12+7+13*n-5+7+12 тактов
        count = 60
        begin = bytes.fromhex("01FDFF 3E07 ED79 06BF 3E3F ED79 06FF 3E08 ED79 1600 06BF")
        loop = bytes((0x7A, 0xEE, 15, 0x57, 0xED, 0x79, 0x06, count, 0x10, 254, 0x06, 0xBF, 0x18, 242))
        data = ay_of([{"length": 100, "points": (0xF000, 0x8000, 0), "blocks": {0x8000: begin + loop}}])
        one = self.open("o.ay", data, mode="CHIPS", cards=255)
        self.assertEqual((one.sample, one.chip), (F32, "AY-3-8910"))
        sound = self.samples(one, self.read(one))
        self.assertAlmostEqual(loudest(sound[RATE // 2:RATE, 0]), CLOCK * 2 / (2 * (48 + 13 * count)), delta=3)
        self.assertGreater(power(sound[RATE // 2:RATE, 0]), .05)

    def test_ay_seek(self) -> None:
        """Перемотка в обе стороны, в том числе через метки, — туда же, куда песня пришла бы сама."""
        notes = [{0: number % 256, 1: number // 256, 8: number % 15 + 1} for number in range(1, 700)]
        one = self.open("p.ay", ay_of([{"length": 2000, **self.program(*notes)}]), mode="CHIPS", cards=AY)
        for part in (.9, .1, .55, .6, 0, 1, .3):
            tick = int(2000 * part)
            self.assertEqual(self.do("SEEK", one.number, tick * 20)[0][0], tick * 20)
            regs = {register: value for chip, register, value, _ in struct.iter_unpack("<4B", self.read(one, 400)) if chip == AY0}
            if 0 < tick < 2000:
                self.assertIn(regs[0] | regs[1] << 8, range((tick - 1) % 699 + 1, (tick - 1) % 699 + 30), part)

    def test_ay_silence(self) -> None:
        """Длина не указана: замолчала — значит, кончилась."""
        one = self.open("q.ay", ay_of([self.program({0: 200, 7: 62, 8: 15}, *[{}] * 50, {8: 0}, *[{}] * 2000)]))
        self.assertEqual(one.length, 180000)
        self.assertAlmostEqual(len(self.samples(one, self.read(one))) / RATE, 51 / 50 + 5, delta=.1)

    def test_ay_fuxoft(self) -> None:
        """Внутри — песня на языке Fuxoft."""
        inside = fxm_of([0x87, "loud", 0x86, "flat", 0x31, 50, 0x80, "a"], [0, 50, 0x80, "b"], [0, 50, 0x80, "c"], parts={"loud": [15, 200], "flat": [0, 0x80, "flat"]})
        body = struct.pack(">HB", 0xC000, 31).ljust(14, b"\0") + inside[6:]
        one, ticks = self.ticks("r.ay", ay_of([{"name": "Песня", "data": body}], "Автор", kind=b"ZXAYAMAD"))
        self.assertEqual((one.title, one.artist, one.length, self.state(ticks, 5)[0]), ("Песня", "Автор", 1000, 252))

    def test_refused(self) -> None:
        good = ay_of([{"length": 100, **self.program({0: 1})}])
        for bad in (good[:19], good[:30], b"ZXAYEMUL", vtx_of([row()] * 20)[:12], b"ay" + bytes(200)):
            self.assertIn(self.refused("s.ay" if bad[:4] == b"ZXAY" else "s.vtx", bad), ("OS_E_BAD_VALUE", "OS_E_NOT_FOUND"))


if __name__ == "__main__":
    unittest.main()
