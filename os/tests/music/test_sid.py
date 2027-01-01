"""Модуль sid: музыка Commodore 64.

Машина сверена до бита с проигрывателем SID.ELF для платы ESP32-S3 (он построен на cRSID) — на настоящих песнях и на случайных из `sidtunes.py`.
После этого в ней исправлены мелочи, которых cRSID не делает: такты переходов через страницу, прыжок через таймер, команды RRA. Самих песен и той
программы в репозитории нет, поэтому здесь лежат ОТПЕЧАТКИ звука — `sidtunes.json`. Новые отпечатки (после сверки с эталоном!):

  python test_sid.py --new
"""
import hashlib
import random
import struct
import sys
import unittest

import sidtunes
from bench import ABI, ABOUT, HERE, LEVELS, PrintsTest, about, np, renew
from host import OS_ROOT, OsError
from sidtunes import LOAD, SID, header, program, store
from test_ay import RATE, loudest, power

HERTZ = 985248 / (1 << 24)                                                               # высота на единицу регистра частоты
MAIN = ABI["MUSIC_MAIN"]


def tone(pitches=(440,), first: int = 1, wave: int = 0x21, sustain: int = 0xF0, attack: int = 0, volume: int = 15, chip: int = SID, models: int = 0x20, extra: bytes = b"",
         **more) -> bytes:
    """Файл, где у каждой песни одна долгая нота на первом голосе. Подпрограмма, которую зовут много раз в секунду, ничего не делает."""
    code = b"\xAA" + b"".join(store(chip + register, value) for register, value in ((24, volume), (5, attack), (6, sustain)))
    table = LOAD + 0x100
    code += bytes([0xBD]) + struct.pack("<H", table) + bytes([0x8D]) + struct.pack("<H", chip) + bytes([0xBD]) + struct.pack("<H", table + len(pitches)) + bytes([0x8D]) + struct.pack("<H", chip + 1)
    code += store(chip + 4, wave) + extra + b"\x60"
    values = [round(pitch / HERTZ) for pitch in pitches]
    code = code.ljust(0x100, b"\x60") + bytes(value & 255 for value in values) + bytes(value >> 8 for value in values)
    return header(False, LOAD, LOAD + 0xFF, songs=len(pitches), first=first, models=models, **more) + program(code, b"")


def lengths(**files) -> bytes:
    """Список длин, как `lengths.bin`: имя → (файл, секунды его песен)."""
    baskets: list = [b""] * 4096
    for data, seconds in files.values():
        key = hashlib.md5(data).digest()
        baskets[key[0] << 4 | key[1] >> 4] += key[2:7] + bytes([len(seconds) & 255]) + struct.pack(f"<{len(seconds)}H", *seconds)
    places = [12 + 4 * 4097]
    for basket in baskets:
        places.append(places[-1] + len(basket))
    return b"SIDL" + struct.pack("<II", 1, len(files)) + struct.pack("<4097I", *places) + b"".join(baskets)


class SidTest(PrintsTest):
    MODULES = ("sid",)
    PRINTS = HERE / "sidtunes.json"
    MAKERS = sidtunes.MAKERS
    SEEDS = {"psid": range(12), "rsid": range(10), "cpu": range(12)}
    SECONDS = 5

    def known(self, **files) -> None:
        """Положить рядом с модулем список длин с этими файлами."""
        self.files.files["/sys/SYSTEM31/FORMATS/SID.format/lengths.bin"] = lengths(**files)

    def test_psid(self) -> None:
        self.same("psid")

    def test_rsid(self) -> None:
        self.same("rsid")

    def test_processor(self) -> None:
        self.same("cpu")

    def test_about(self) -> None:
        data = tone((440, 550, 660), first=2, title="Ocean Loader", author="Martin", released="1987 Ocean")
        for mode in ("PCM", "ABOUT"):
            one = self.open("a.sid", data, mode=mode, song=MAIN)
            self.assertEqual((one.format, one.title, one.artist, one.year, one.album, one.chip), ("sid", "Ocean Loader", "Martin", "1987", "Ocean", "8580"))
            self.assertEqual((one.songs, one.song, one.voices, one.length, one.cards, one.channels), (3, 1, 3, 180000, 0, 0))
        self.assertEqual(self.open("a.sid", data, mode="ABOUT", song=0).song, 0)
        self.assertEqual(self.refused("a.sid", data, song=3), "OS_E_BAD_VALUE")
        for models, more, name in ((0x10, (0x42,), "2×6581"), (0x90, (0x42,), "6581 + 8580"), (0x20, (0x42, 0x44), "3×8580"), (0, (), "6581")):
            one = self.open("b.sid", tone(models=models, more=more), mode="ABOUT")
            self.assertEqual((one.chip, one.voices), (name, 3 + 3 * len(more)))

    def test_length(self) -> None:
        """Длины песен модуль берёт из списка рядом с собой, а узнаёт файл по отпечатку."""
        data, other = tone((440, 550, 660)), tone((441,))
        self.known(one=(data, (7, 300, 2)), other=(other, (5,)))
        for song, seconds in enumerate((7, 300, 2)):
            self.assertEqual(self.open("a.sid", data, song=song).length, seconds * 1000)
        self.assertEqual(self.open("a.sid", tone((442,))).length, 180000)
        one, sound = self.whole("a.sid", other)
        self.assertEqual((one.length, len(sound)), (5000, 5 * RATE))
        self.assertLess(power(sound[-RATE // 20:]), power(sound[RATE:2 * RATE]) * .06)     # последняя секунда стихает
        two = self.open("a.sid", data)
        self.assertEqual(about(self.do("SONG", two.number, 2, room=ABOUT.size)[1]).length, 2000)
        self.assertEqual(len(self.samples(two, self.read(two))), 2 * RATE)
        for bad in (b"", b"SIDL", b"SIDL\2" + bytes(17000), lengths(one=(data, (7, 8, 9)))[:-3], b"SIDL\1\0\0\0" + b"\xFF" * 17000):
            self.files.files["/sys/SYSTEM31/FORMATS/SID.format/lengths.bin"] = bad
            self.assertEqual(self.open("a.sid", data, mode="ABOUT").length, 180000)

    def test_silence(self) -> None:
        """Длина неизвестна, а песня замолчала — через пять секунд это конец. Известна — играет её всю."""
        data = tone(sustain=0, attack=0x0C)                                               # громкость спадает до нуля примерно за секунду
        one, sound = self.whole("a.sid", data)
        self.assertEqual(one.length, 180000)
        self.assertTrue(5 * RATE < len(sound) < 9 * RATE, len(sound))
        self.known(one=(data, (12,)))
        self.assertEqual(len(self.whole("a.sid", data)[1]), 12 * RATE)

    def test_real_list(self) -> None:
        """Настоящий список: по каждому из первых двенадцати битов отпечатка запись лежит в своей корзине, корзины идут подряд."""
        data = (OS_ROOT / "formats/sid/disk/lengths.bin").read_bytes()
        self.assertEqual(data[:8], b"SIDL\1\0\0\0")
        places, count = struct.unpack_from("<4097I", data, 12), 0
        self.assertEqual((places[0], places[-1]), (12 + 4 * 4097, len(data)))
        for basket in range(4096):
            at = places[basket]
            while at < places[basket + 1]:
                at, count = at + 6 + 2 * (data[at + 5] or 256), count + 1
            self.assertEqual(at, places[basket + 1])
        self.assertEqual(count, struct.unpack_from("<I", data, 8)[0])
        self.assertGreater(count, 50000)

    def test_waves(self) -> None:
        """Нота звучит на своей высоте, и у каждой волны свои обертона: у пилы все, у прямоугольной и треугольника — нечётные."""
        self.known()
        pulse = store(SID + 3, 8)
        for wave, extra, wanted in ((0x21, b"", (1, 1 / 2, 1 / 3, 1 / 4, 1 / 5)), (0x11, b"", (1, 0, 1 / 9, 0, 1 / 25)), (0x41, pulse, (1, 0, 1 / 3, 0, 1 / 5))):
            for pitch in (220, 1000):
                one = self.open("a.sid", tone((pitch,), wave=wave, extra=extra))
                sound = self.samples(one, self.read(one, 3 * RATE * 8))[RATE:3 * RATE]
                self.close(one)
                self.assertAlmostEqual(loudest(sound[:, 0]), pitch, delta=.6)
                self.assertTrue((sound[:, 0] == sound[:, 1]).all())
                found = np.abs(np.fft.rfft(sound[:, 0] * np.blackman(len(sound)))) ** 2
                peaks = [np.sqrt(found[int(pitch * 2 * n) - 5:int(pitch * 2 * n) + 6].sum()) for n in range(1, 6)]
                for number, (peak, share) in enumerate(zip(peaks, wanted), 1):
                    self.assertAlmostEqual(peak / peaks[0], share, delta=.012, msg=(hex(wave), pitch, number))

    def test_envelope(self) -> None:
        """Самый медленный рост идёт восемь секунд, а потом громкость спадает до уровня, на котором нота держится."""
        one = self.open("a.sid", tone(attack=0xF0, sustain=0x80))
        sound = self.samples(one, self.read(one, 11 * RATE * 8))[:, 0]
        loud = [power(sound[int(RATE * at):int(RATE * (at + .1))]) for at in (2, 4, 6, 7.9, 10.8)]
        self.assertGreater(loud[3], .1)
        for at, share in ((0, 2.05 / 7.95), (1, 4.05 / 7.95), (2, 6.05 / 7.95)):
            self.assertAlmostEqual(loud[at] / loud[3], share, delta=.02)
        self.assertAlmostEqual(loud[4] / loud[3], 8 / 15 / .99, delta=.02)

    def test_loudness(self) -> None:
        """Тихую и громкую песни модуль приводит к похожей громкости, но без перегрузки."""
        found = []
        for volume in (15, 8):
            one = self.open("a.sid", tone((300,), volume=volume))
            sound = self.samples(one, self.read(one, 3 * RATE * 8))[RATE:]
            found.append(power(sound[:, 0]))
            self.assertLess(np.abs(sound).max(), .9)
        self.assertLess(abs(20 * np.log10(found[0] / found[1])), 1)
        self.assertGreater(found[1], .05)

    def test_sides(self) -> None:
        """Одна микросхема — посередине, две — по бокам."""
        one = self.open("a.sid", tone((300,), chip=0xD420, more=(0x42,)))
        sound = self.samples(one, self.read(one, 2 * RATE * 8))[RATE:]
        self.assertAlmostEqual(power(sound[:, 1]) / power(sound[:, 0]), 5 / 3, delta=.02)

    def test_seek(self) -> None:
        """С любого места песня звучит так же, как если бы до него доиграли: регистры и огибающие те же, разница — только в фазе волн."""
        data = sidtunes.psid(0)
        self.known(one=(data, (100,)))
        one, wanted = self.whole("a.sid", data)
        self.assertEqual(len(wanted), 100 * RATE)
        two = self.open("a.sid", data)
        part = lambda sound: [power(sound[at:at + RATE // 5]) for at in range(0, 5 * RATE, RATE // 5)]
        for ms in (61000, 20, 95000, 33330, 10000):
            self.assertEqual(self.do("SEEK", two.number, ms)[0][0], ms)
            sound = self.samples(two, self.read(two, 5 * RATE * 8))
            at = ms * RATE // 1000
            for number, (got, want) in enumerate(zip(part(sound), part(wanted[at:at + 5 * RATE]))):
                self.assertAlmostEqual(got, want, delta=.25 * want + .01, msg=(ms, number))
        self.assertEqual(self.do("SEEK", two.number, 1 << 30)[0][0], 100000)
        self.assertEqual(self.read(two), b"")

    def test_long(self) -> None:
        """Длинная песня: меток для перемотки хватает на любую."""
        data = tone((440,), wave=0x11)
        self.known(one=(data, (3600,)))
        one = self.open("a.sid", data)
        for ms in (3599000, 1800000, 2999990, 5):
            self.assertEqual(self.do("SEEK", one.number, ms)[0][0], ms)
            sound = self.samples(one, self.read(one, RATE * 4))
            self.assertAlmostEqual(loudest(sound[RATE // 10:, 0]), 440, delta=3)

    def test_levels(self) -> None:
        one = self.open("a.sid", tone(more=(0x42,)))
        self.read(one, RATE * 8)
        _, count, found = LEVELS.unpack(self.do("LEVELS", one.number, room=LEVELS.size)[1])
        self.assertEqual((count, found[0], list(found[1:6])), (6, 255, [0] * 5))

    def test_strangers(self) -> None:
        """Песни, которым нужны редактор Compute! или Бейсик, без них не играют. Чужое — тоже нет."""
        good = tone()
        for flags, real in ((1, False), (2, True)):
            data = header(real, LOAD, 0, flags=flags) + program(b"\x60", b"")
            self.assertEqual(self.refused("a.sid", data), "OS_E_BAD_VALUE")
        for bad in (good[:100], good[:0x7E], b"PSID" + bytes(300), b"RSID"):
            self.assertEqual(self.refused("a.sid", bad), "OS_E_BAD_VALUE")

    def test_spoiled(self) -> None:
        noise, played = random.Random(31), 0
        for turn in range(90):
            bad = bytearray((sidtunes.psid, sidtunes.rsid, sidtunes.cpu)[turn % 3](turn % 7))
            for _ in range(noise.choice((1, 5, 40, 300))):
                bad[noise.randrange(4, len(bad))] = noise.randrange(256)
            if turn % 4 == 3:
                del bad[noise.randrange(len(bad)):]
            try:
                one = self.open("x.sid", bytes(bad))
                self.assertTrue(np.isfinite(self.samples(one, self.read(one, 400000))).all())
                self.do("SEEK", one.number, noise.randrange(60000))
                self.read(one, 60000)
                self.close(one)
                played += 1
            except OsError as why:
                self.assertIn(why.status, (ABI["OS_E_BAD_VALUE"], ABI["OS_E_NOT_FOUND"]), turn)
        self.assertGreater(played, 40)


if __name__ == "__main__":
    if "--new" in sys.argv:
        renew(SidTest())
    else:
        unittest.main()
