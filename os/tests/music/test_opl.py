"""Модуль opl: VGM, DRO и IMF для микросхем OPL.

Микросхемы сверены отсчёт в отсчёт с ymfm — на двух тысячах настоящих песен и на случайных потоках записей. Самих песен и той программы в
репозитории нет, поэтому здесь лежат ОТПЕЧАТКИ сверенного звука — `opltunes.json`. Новые отпечатки (после сверки с эталоном!):

  python test_opl.py --new
"""
import gzip
import math
import random
import struct
import sys
import unittest

import opltunes
from bench import ABI, F32, HERE, LEVELS, PrintsTest, np, renew
from host import OsError
from opltunes import CHIPS, Dro, Vgm
from test_ay import RATE, loudest, power

OPL3, OPL4, WAIT = ABI["EVO_CARD_OPL3"], ABI["EVO_CARD_OPL4"], ABI["SOUND_WAIT"]
BANKS = {ABI["SOUND_OPL0"]: 0, ABI["SOUND_OPL1"]: 1, ABI["SOUND_WAVE"]: 2}


def sine(song: Vgm, chip: str, pitch: int, octave: int, voice: int = 0, half: int = 0, second: int = 0, decay: int = 0xF0, loud: int = 0) -> float:
    """Взять чистую ноту: первый оператор молчит — атака у него нулевая. Ответ — её частота, Гц."""
    put = lambda register, value: song.write(chip, register, value, half, second)
    clock = CHIPS[chip][1] & 0x3FFFFFFF
    if chip in ("ym2413", "vrc7"):
        for register, value in enumerate((0x21, 0x21, 0x3F, 0, 0x00, 0xF0, 0x0F, 0x0F)):
            put(register, value)
        put(0x30 + voice, loud)
        put(0x10 + voice, pitch & 255)
        put(0x20 + voice, 0x10 | octave << 1 | pitch >> 8)
        return clock / 72 * pitch * 2 ** (octave - 19)
    place = voice // 3 * 8 + voice % 3
    for register, value in ((0x20, 0x21), (0x40, 0x3F), (0x60, 0x00), (0x80, 0x0F), (0x23, 0x21), (0x43, loud), (0x63, decay), (0x83, 0xFF if decay & 15 else 0x0F)):
        put(register + place, value)
    put(0xC0 + voice, 0x30 if chip in ("ymf262", "ymf278b") else 0)
    put(0xA0 + voice, pitch & 255)
    put(0xB0 + voice, 0x20 | octave << 2 | pitch >> 8)
    return clock / {"ymf262": 288, "ymf278b": 684}.get(chip, 72) * pitch * 2 ** (octave - 20)


class OplTest(PrintsTest):
    MODULES = ("opl",)
    PRINTS = HERE / "opltunes.json"
    MAKERS = opltunes.MAKERS
    SEEDS = {"vgm": range(20), "dro": range(6), "imf": range(3)}

    def test_vgm(self) -> None:
        self.same("vgm")

    def test_dro_and_imf(self) -> None:
        self.same("dro")
        self.same("imf")

    def test_about(self) -> None:
        """Подпись, длина, повтор. Повторяющаяся песня играет ещё восемь секунд и стихает."""
        song = Vgm("ym3812")
        song.wait(RATE)
        song.loop()
        sine(song, "ym3812", 0x244, 4)
        song.wait(3 * RATE)
        data = song.done("Имя", "Автор", "Игра", "1993/04/01")
        for name, body in (("a.vgm", data), ("a.vgz", gzip.compress(data)), ("a.vgm", gzip.compress(data)), ("a.txt", data)):
            for mode in ("ABOUT", "PCM"):
                one = self.open(name, body, mode=mode)
                self.assertEqual((one.format, one.title, one.artist, one.album, one.year, one.chip), ("vgm", "Имя", "Автор", "Игра", "1993", "YM3812 (OPL2)"))
                self.assertEqual((one.length, one.loop, one.voices, one.cards, one.sample), (12000, 1000, 1, OPL3, F32))
        with_name = b"\x1F\x8B\x08\x08" + bytes(6) + b"song.vgm\0" + gzip.compress(data)[10:]
        self.assertEqual(self.open("b.vgz", with_name).title, "Имя")
        self.assertEqual(self.refused("b.gz", gzip.compress(data)), self.refused("b.xyz", b"nothing" * 99))          # чужой архив: по имени видно, что это не песня
        self.assertEqual(self.open("c.vgm", opltunes.vgm(9), mode="ABOUT").chip, "Y8950 + YM2413")
        self.assertEqual(self.open("c.vgm", opltunes.vgm(7), mode="ABOUT").chip, "2 × YM3812 (OPL2)")

    def test_old_files(self) -> None:
        """DRO трёх версий и IMF трёх видов; у файлов из Wolfenstein 3D тиков в секунде больше."""
        for version in range(3):
            for chip, wanted in (((0, "YM3812 (OPL2)"), (2, "YMF262 (OPL3)"), (1, "2 × YM3812 (OPL2)")) if version == 2 else ((0, "YM3812 (OPL2)"), (1, "YMF262 (OPL3)"), (2, "2 × YM3812 (OPL2)"))):
                song = Dro(version, chip)
                for register, value in ((1, 0x20), (0x20, 1), (0x43, 0), (0x63, 0xF0), (4, 0x80), (0xA0, 0x44), (0xB0, 0x32)):
                    song.write(register, value)
                song.wait(200)
                song.wait(70000)
                song.write(0xB0, 0x12, int(chip != 0))
                song.wait(1800)
                one = self.open("a.dro", song.done("N", "A"), mode="ABOUT")
                self.assertEqual((one.format, one.chip, one.length, one.title, one.artist), ("dro", wanted, 72000, "N", "A"), (version, chip))
        body = b"".join(bytes(four) for four in ((0x20, 1, 0, 0), (0x43, 0, 0, 0), (0x63, 0xF0, 0, 0), (0xA0, 0x44, 0, 0), (0xB0, 0x32, 0x90, 1), (0xB0, 0x12, 0xA0, 0)))
        for data, title, artist in ((bytes(4) + body, "", ""), (struct.pack("<H", len(body)) + body + b"\x1AKeen\0id\0", "Keen", "id"), (b"ADLIB\1Song\0Game\0\0" + struct.pack("<I", len(body)) + body, "Song", "")):
            for name, length in (("a.imf", 1000), ("a.WLF", 800)):
                one = self.open(name, data, mode="ABOUT")
                self.assertEqual((one.format, one.length, one.title, one.artist), ("imf", length, title, artist))

    def test_pitch(self) -> None:
        """Чистая нота звучит на своей высоте — у каждой микросхемы, — и ни писка, ни гудения рядом нет."""
        for chip in CHIPS:
            small = chip in ("ym2413", "vrc7")
            song = Vgm(chip)
            if chip in ("ymf262", "ymf278b"):
                song.write(chip, 5, 1, 1)
                if chip == "ymf278b":
                    song.write(chip, 5, 3, 1)
                    song.write(chip, 0xF8, 0, 2)                                         # FM — в полную громкость
            wanted = sine(song, chip, 0x122 if small else 0x244, 4)
            song.wait(3 * RATE)
            one, sound = self.whole("a.vgm", song.done())
            self.assertEqual((one.length, one.voices, one.cards), (3000, 1, 0 if small else OPL4 if chip == "ymf278b" else OPL3), chip)
            part = sound[RATE // 2:RATE // 2 + 2 * RATE, 0]
            self.assertAlmostEqual(loudest(part), wanted, delta=.6, msg=chip)
            self.assertGreater(power(part), .15, chip)
            found = np.abs(np.fft.rfft(part * np.blackman(len(part))))
            found[:30], found[int(wanted * 2) - 6:int(wanted * 2) + 8] = 0, 0
            self.assertLess(found.max(), 0.02 * np.abs(np.fft.rfft(part * np.blackman(len(part)))).max(), chip)

    def test_sides(self) -> None:
        """У OPL3 сторону говорит регистр, а из двух старых микросхем одна слева, другая справа."""
        song = Vgm("ym3812", "ym3812")
        low, high = sine(song, "ym3812", 0x244, 3), sine(song, "ym3812", 0x2AE, 5, second=1)
        song.wait(2 * RATE)
        _, sound = self.whole("a.vgm", song.done())
        for side, wanted in enumerate((low, high)):
            self.assertAlmostEqual(loudest(sound[RATE // 2:RATE * 3 // 2, side]), wanted, delta=1)
        for value, wanted in ((0x10, (1, 0)), (0x20, (0, 1)), (0x30, (1, 1)), (0, (0, 0))):
            song = Vgm("ymf262")
            song.write("ymf262", 5, 1, 1)
            sine(song, "ymf262", 0x244, 4, half=1)
            song.write("ymf262", 0xC0, value, 1)
            song.wait(RATE)
            _, sound = self.whole("a.vgm", song.done())
            self.assertEqual(tuple(int(power(sound[:, side]) > .1) for side in (0, 1)), wanted)

    def test_four_operators(self) -> None:
        """Голос из четырёх операторов звучит весь, даже если связь включили в тот же миг, что и ноту."""
        song = Vgm("ymf262")
        put = lambda register, value, half=0: song.write("ymf262", register, value, half)
        put(5, 1, 1)
        put(4, 1, 1)
        for voice in (0, 3):
            for operator, attack in ((0, 0), (3, 0xF0)):
                place = voice // 3 * 8 + operator
                for register, value in ((0x20, 0x21), (0x40, 0), (0x60, attack), (0x80, 0x0F)):
                    put(register + place, value)
        put(0x2B, 0x22)                                                                  # четвёртый оператор — вдвое выше
        put(0xC0, 0x30)
        put(0xC3, 0x31)                                                                  # 1 → 2 и 3 → 4: слышны второй и четвёртый
        put(0xA0, 0x44)
        put(0xB0, 0x32)
        song.wait(2 * RATE)
        one, sound = self.whole("a.vgm", song.done())
        found, base = np.abs(np.fft.rfft(sound[RATE // 2:RATE * 3 // 2, 0] * np.hanning(RATE))), 14318180 / 288 * 0x244 / 65536
        self.assertEqual(one.voices, 1)
        self.assertAlmostEqual(found[round(base) - 2:round(base) + 3].max() / found[round(base * 2) - 2:round(base * 2) + 3].max(), 1, delta=.1)

    def test_waves(self) -> None:
        """Волна OPL4 из ПЗУ: синус на восемь, двенадцать и шестнадцать бит звучит на своей высоте и со своей стороны."""
        tone = [round(32000 * math.sin(2 * math.pi * i / 64)) for i in range(128)]
        for kind in range(3):
            if kind == 1:
                body = b"".join(bytes((a >> 8 & 255, a >> 4 & 15 | b & 0xF0, b >> 8 & 255)) for a, b in zip(tone[::2], tone[1::2]))
            else:
                body = b"".join(struct.pack(">h", value)[:1 + (kind == 2)] for value in tone)
            head = struct.pack(">I", 0x100 | kind << 22)[1:] + struct.pack(">HH", 0, 0x10000 - 128) + bytes((0, 0xF0, 0, 0x0F, 0))
            song = Vgm("ymf278b")
            put = lambda register, value: song.write("ymf278b", register, value, 2)
            song.write("ymf278b", 5, 3, 1)
            song.block(0x84, head.ljust(0x100, b"\0") + body)
            for register, value in ((0xF9, 0), (0x20, 0), (0x38, 0x10), (0x50, 1), (0x08, 0), (0x68, 0x87)):     # 0x87 — только справа
                put(register, value)
            song.wait(2 * RATE)
            one, sound = self.whole("a.vgm", song.done())
            self.assertEqual((one.voices, one.chip, one.cards), (1, "YMF278B (OPL4)", OPL4))
            self.assertAlmostEqual(loudest(sound[RATE // 2:RATE * 3 // 2, 1]), 44100 / 64, delta=1)
            self.assertGreater(power(sound[:, 1]), .15)
            self.assertLess(power(sound[:, 0]), 1e-4)

    def test_adpcm(self) -> None:
        """Записанный звук Y8950: гудок из памяти микросхемы — та же частота, с которой его записали."""
        step, data, value = 127, bytearray(), 0
        scale = (57, 57, 57, 57, 77, 102, 128, 153)
        for i in range(8192):
            left = round(20000 * math.sin(2 * math.pi * i / 50)) - value
            code = next((code for code in range(8) if abs(left) < (code + 1) * step / 4), 7)
            value += (-1 if left < 0 else 1) * (2 * code + 1) * step // 8
            step = max(127, min(24576, step * scale[code] // 64))
            data.append(code | (8 if left < 0 else 0))
        body = bytes(a << 4 | b for a, b in zip(data[::2], data[1::2]))
        song = Vgm("y8950")
        song.block(0x88, body)
        for register, one in ((8, 2), (9, 0), (10, 0), (11, 0x7F), (12, 0), (16, 0), (17, 0x80), (18, 0xFF), (7, 0xA0)):
            song.write("y8950", register, one)
        song.wait(RATE // 4)
        about, sound = self.whole("a.vgm", song.done())
        self.assertEqual(about.cards, 0)                                                 # записанного звука у карты нет
        self.assertAlmostEqual(loudest(sound[2000:10000, 0]), 3579545 / 72 / 2 / 50, delta=6)

    def test_end(self) -> None:
        """Песня без повтора отзвучит до конца, а с повтором — стихнет."""
        song = Vgm("ym3812")
        sine(song, "ym3812", 0x244, 4)
        song.write("ym3812", 0x83, 0x06)                                                 # отпущенная нота гаснет около секунды
        song.wait(RATE)
        song.write("ym3812", 0xB0, 0x12)
        song.wait(100)
        one, sound = self.whole("a.vgm", song.done())
        self.assertEqual(one.length, 1002)
        self.assertTrue(1.1 * RATE < len(sound) < 3.1 * RATE, len(sound))
        self.assertLess(np.abs(sound[-500:]).max(), 1e-3)
        song = Vgm("ym3812")
        sine(song, "ym3812", 0x244, 4)
        song.loop()
        song.wait(2 * RATE)
        one, sound = self.whole("a.vgm", song.done())
        self.assertEqual((one.length, one.loop, len(sound)), (10000, 0, 10 * RATE))
        full = power(sound[RATE:2 * RATE])
        for second, wanted in ((3, 7 / 8), (6, 1 / 2), (9, 1 / 8)):
            self.assertAlmostEqual(power(sound[int(RATE * second) - 2000:int(RATE * second) + 2000]) / full, wanted + .0, delta=.02)

    def test_seek(self) -> None:
        """После перемотки звучащие ноты продолжаются, а отзвучавшие не берутся заново."""
        song = Vgm("ym3812")
        sine(song, "ym3812", 0x244, 4)
        sine(song, "ym3812", 0x2AE, 6, voice=1, decay=0xF8)                               # звонкая, но короткая; клавишу так и не отпускают
        song.wait(6 * RATE)
        data = song.done()
        _, wanted = self.whole("a.vgm", data)
        one = self.open("a.vgm", data)
        for ms in (3000, 100, 4500):
            self.assertEqual(self.do("SEEK", one.number, ms)[0][0], ms)
            sound = self.samples(one, self.read(one))
            self.assertAlmostEqual(len(sound), len(wanted) - ms * RATE // 1000, delta=1)
            if ms > 1000:
                self.assertAlmostEqual(power(sound[:RATE // 4]) / power(wanted[ms * RATE // 1000:][:RATE // 4]), 1, delta=.02)
        self.assertEqual(self.do("SEEK", one.number, 1 << 30)[0][0], 6000 + 2000)
        self.assertEqual(self.read(one), b"")

    def test_levels(self) -> None:
        song = Vgm("ym3812")
        sine(song, "ym3812", 0x244, 4, voice=2)
        sine(song, "ym3812", 0x244, 5, voice=7, loud=0x20)                                # на 24 дБ тише: половина столбика
        song.wait(3 * RATE)
        one = self.open("a.vgm", song.done())
        self.read(one, RATE * 8)
        _, count, found = LEVELS.unpack(self.do("LEVELS", one.number, room=LEVELS.size)[1])
        self.assertEqual((count, list(found[:3])), (2, [255, 127, 0]))

    def played(self, song) -> tuple[list, dict]:
        """[(время, регистр, число)] и что после этого стоит в регистрах. Регистры второй половины — с 0x100, волны — с 0x200."""
        raw, time, found, now = self.read(song, room=4096), 0, [], {}
        for chip, register, value, more in struct.iter_unpack("4B", raw):
            if chip == WAIT:
                time += register | value << 8 | more << 16
            else:
                index = BANKS[chip] << 8 | register
                found.append((time, index, value))
                now[index] = value
        return found, now

    def test_card(self) -> None:
        """Песня для старой микросхемы на карте OPL3: стороны ей даём мы, лишних записей нет, таймеры не трогаем."""
        song = Vgm("ym3812")
        for register, value in ((1, 0x20), (2, 0x55), (4, 0x80), (0xE3, 5)):
            song.write("ym3812", register, value)
        sine(song, "ym3812", 0x244, 4)
        song.write("ym3812", 0xA0, 0x44)
        song.wait(RATE)
        song.write("ym3812", 0xB0, 0x12)
        song.write("ym3812", 0xB0, 0x32)                                                 # отпустили и тут же взяли снова
        song.wait(RATE)
        one = self.open("a.vgm", song.done(), mode="CHIPS", cards=OPL3 | OPL4)
        self.assertEqual((one.sample, one.rate, one.step, one.cards), (0, 44100, 735, OPL3))
        found, now = self.played(one)
        self.assertEqual([found[i][1:] for i in (0, 1)], [(0x105, 1), (0x104, 0)])
        self.assertFalse({index for _, index, _ in found} & {1, 2, 3, 4})
        self.assertEqual((now[0xC0], now[0xE3], now[0x23], now[0xB0]), (0x30, 1, 0x21, 0x32))
        again = [(index, value) for time, index, value in found if time == RATE]
        self.assertEqual(again, [(0xB0, 0x12)] * 4 + [(0xB0, 0x32)])
        self.assertEqual(self.open("a.vgm", song.done(), mode="CHIPS", cards=ABI["EVO_CARD_AY"]).sample, F32)
        # С середины — всё состояние разом, и клавиши последними.
        self.assertEqual(self.do("SEEK", one.number, 500)[0][0], 500)
        begin, state = self.played(one)
        first = [index for time, index, _ in begin if time == 0]
        self.assertEqual((state[0x43], state[0x105], first[-1]), (0, 1, 0xBD))
        self.assertGreater(first.index(0xB0), max(first.index(index) for index in (0x20, 0x43, 0x63, 0xA0, 0xC0, 0xE3)))

    def test_two_chips_on_card(self) -> None:
        """Две старые микросхемы — две половины карты: одна слева, другая справа. Ударные второй девать некуда: такую песню карте не даём."""
        song = Vgm("ym3812", "ym3812")
        sine(song, "ym3812", 0x244, 4)
        sine(song, "ym3812", 0x2AE, 4, second=1)
        song.wait(RATE)
        one = self.open("a.vgm", song.done(), mode="CHIPS", cards=OPL3)
        self.assertEqual((one.sample, one.voices), (0, 2))
        _, now = self.played(one)
        self.assertEqual((now[0xC0], now[0x1C0], now[0xB0], now[0x1B0]), (0x10, 0x20, 0x32, 0x32))
        song.write("ym3812", 0xBD, 0x30, 0, 1)
        song.wait(100)
        self.assertEqual(self.open("a.vgm", song.done(), mode="ABOUT").cards, 0)

    def test_fade_on_card(self) -> None:
        """Конец песни с повтором карта тоже играет всё тише: уровень слышных операторов растёт, а у неслышных стоит на месте."""
        song = Vgm("ymf262")
        song.write("ymf262", 5, 1, 1)
        sine(song, "ymf262", 0x244, 4, loud=5)
        song.write("ymf262", 0x40, 0x10)
        song.loop()
        song.wait(RATE)
        one = self.open("a.vgm", song.done(), mode="CHIPS", cards=OPL3)
        found, _ = self.played(one)
        louds = [(time / RATE, value) for time, index, value in found if index == 0x43]
        self.assertEqual([value for value, _ in louds], sorted(value for value, _ in louds))
        self.assertEqual([value for _, value in louds], sorted({value for _, value in louds}))
        self.assertAlmostEqual(next(time for time, value in louds if value >= 5 + 8), 5, delta=.1)       # на полпути — вдвое тише: шесть децибел
        self.assertEqual([value for time, index, value in found if index == 0x40 and time], [])

    def test_waves_on_card(self) -> None:
        """Волны — на MoonSound, если песня не приносит свои звуки в ОЗУ: ПЗУ у карты своё."""
        data = opltunes.vgm(4)
        one = self.open("a.vgm", data, mode="CHIPS", cards=OPL4)
        self.assertEqual((one.sample, one.cards), (0, OPL4))
        found, now = self.played(one)
        self.assertEqual((now[0x105], now[0x2F9]), (3, 0))
        self.do("SEEK", one.number, 2000)
        begin = [(index, value) for time, index, value in self.played(one)[0] if time == 0]
        places = {index: i for i, (index, _) in enumerate(begin)}
        for voice in range(24):
            if 0x268 + voice in places and 0x208 + voice in places:
                self.assertLess(places[0x208 + voice], places[0x268 + voice])              # сначала звук, потом клавиша
        song = Vgm("ymf278b")
        song.write("ymf278b", 5, 3, 1)
        song.block(0x87, bytes(100))
        song.wait(RATE)
        self.assertEqual(self.open("a.vgm", song.done(), mode="ABOUT").cards, 0)

    def test_spoiled(self) -> None:
        """Испорченные и обрезанные файлы: отказ или звук, но не падение (падения считает стенд)."""
        noise, played = random.Random(31), 0
        for kind, make in opltunes.MAKERS.items():
            for turn in range(60 if kind == "vgm" else 20):
                bad = make(turn % 10)
                bad = bytearray(gzip.decompress(bad) if bad[:2] == b"\x1F\x8B" and turn % 3 else bad)
                for _ in range(noise.choice((1, 5, 40))):
                    bad[noise.randrange(len(bad) if turn % 2 else min(len(bad), 0x140))] = noise.randrange(256)
                if turn % 4 == 3:
                    del bad[noise.randrange(len(bad)):]
                played += self.survives(f"x.{kind}", bytes(bad), noise)
        self.assertGreater(played, 40)
        for kind in ("vgm", "vgz", "dro", "imf", "wlf"):
            for size in (0, 1, 60, 400, 20000):
                self.survives(f"y.{kind}", noise.randbytes(size), noise)

    def test_nothing_to_play(self) -> None:
        song = Vgm("ym3812")
        sine(song, "ym3812", 0x244, 4)
        self.assertEqual(self.refused("a.vgm", song.done()), "OS_E_BAD_VALUE")                  # ни одного ожидания
        song.wait(RATE)
        self.assertEqual(self.refused("a.vgm", song.done()[:0x50] + bytes(4) + song.done()[0x54:]), "OS_E_BAD_VALUE")  # ни одной нашей микросхемы

    def survives(self, name: str, data: bytes, noise: random.Random) -> bool:
        try:
            one = self.open(name, data)
        except OsError as why:
            self.assertIn(why.status, (ABI["OS_E_BAD_VALUE"], ABI["OS_E_NOT_FOUND"], ABI["OS_E_NO_MEMORY"]), name)
            return False
        self.assertTrue(np.isfinite(self.samples(one, self.read(one, 400000))).all())
        self.do("SEEK", one.number, noise.randrange(one.length + 1))
        self.read(one, 60000)
        self.close(one)
        return True


if __name__ == "__main__":
    if "--new" in sys.argv:
        renew(OplTest())
    else:
        unittest.main()
