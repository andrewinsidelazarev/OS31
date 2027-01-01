"""Модуль opn: песни S98 — записи того, что игры японских компьютеров писали в микросхемы YM2203 и YM2608."""
import random
import struct
import unittest

import numpy as np
from bench import F32, MusicTest

RATE = 44100
AY, OPN, OPNA = 15, 2, 4
CLOCK = {AY: 4000000, OPN: 3993600, OPNA: 7987200}


def loudest(sound: np.ndarray) -> float:
    """Частота самого громкого тона, Гц."""
    power = np.abs(np.fft.rfft(sound * np.hanning(len(sound))))
    power[:5] = 0
    return float(np.argmax(power)) * RATE / len(sound)


def loud(sound: np.ndarray) -> float:
    return float(np.sqrt(np.mean(np.square(sound))))


def wait(ticks: int) -> bytes:
    """Подождать: один шаг — FF, больше — FE и число по семь битов."""
    if ticks < 2:
        return b"\xFF" * ticks
    ticks, out = ticks - 2, bytearray(b"\xFE")
    while ticks > 127:
        out.append(ticks & 127 | 128)
        ticks >>= 7
    return bytes(out + bytes((ticks,)))


def s98(*body, version: int = 3, chips=(OPN,), step=(10, 1000), again: int | None = None, tags: bytes = b"") -> bytes:
    """Файл: куски `body` — записи (микросхема × 2 + половина, регистр, число) или число шагов ожидания. `again` — с какого куска повтор."""
    table = b"".join(struct.pack("<4I", kind, CLOCK.get(kind, 0), 0, 0) for kind in chips)
    if version == 2:
        table += bytes(16)
    start = 0x20 + len(table)
    data, places = b"", []
    for part in body:
        places.append(start + len(data))
        data += wait(part) if isinstance(part, int) else bytes(part)
    data += b"\xFD"
    head = b"S98" + str(version).encode() + struct.pack("<7I", *step, 0, start + len(data) if tags else 0, start, places[again] if again is not None else 0, len(chips) if version == 3 else 0)
    return head + table + data + tags


def note(number: int, block: int = 4, chip: int = 0, voice: int = 0, sides: int = 0xC0) -> bytes:
    """Чистый тон: слышен один четвёртый оператор."""
    half, at = divmod(voice, 3)
    code, out = chip * 2 + half, bytearray()
    for operator in range(4):
        for group, value in ((0x30, 1), (0x40, 8 if operator == 3 else 127), (0x50, 31), (0x60, 0), (0x70, 0), (0x80, 15), (0x90, 0)):
            out += bytes((code, group + at + 4 * operator, value))
    out += bytes((code, 0xB0 + at, 0, code, 0xB4 + at, sides, code, 0xA4 + at, block << 3 | number >> 8, code, 0xA0 + at, number & 255))
    return bytes(out + bytes((chip * 2, 0x28, 0xF0 | at | half << 2)))


def height(number: int, block: int, clock: int) -> float:
    """Частота тона по регистрам, Гц."""
    return number * 2 ** (block - 1) * clock / 2 ** 20


class S98Test(MusicTest):
    MODULES = ("opn",)

    def test_about(self) -> None:
        """Подписи третьей версии, длина и место повтора."""
        tags = "[S98]\ufefftitle=Песня\nArtist=Кто-то\ngame=Игра\nyear=1991\ncomment=нет\n".encode() + b"\0"
        song = self.open("a.s98", s98(note(1000), 100, note(800), 200, again=2, tags=tags))
        self.assertEqual((song.format, song.name, song.chip, song.title, song.artist, song.album, song.year), ("s98", "S98", "YM2203 (OPN)", "Песня", "Кто-то", "Игра", "1991"))
        self.assertEqual((song.length, song.loop, song.voices, song.cards, song.sample), (3000 + 8000, 1000, 1, 0, F32))

    def test_old_versions(self) -> None:
        """В первой версии списка микросхем нет: это YM2608. Название — одна строка."""
        song = self.open("b.s98", s98(note(1000), 50, version=1, chips=(), step=(10, 0), tags=b"Name\0"))
        self.assertEqual((song.chip, song.title, song.length), ("YM2608 (OPNA)", "Name", 500))
        song = self.open("c.s98", s98(note(1000), 50, version=2, step=(5, 1000)))
        self.assertEqual((song.chip, song.length), ("YM2203 (OPN)", 250))
        # Японскую подпись прочесть нечем — остаётся имя файла, а не набор чужих букв.
        self.assertEqual(self.open("d.s98", s98(note(1000), 50, tags="テスト".encode("shift_jis") + b"\0", version=2)).title, "")

    def test_pitch(self) -> None:
        """Высота голоса и гудка у каждой микросхемы."""
        for kind in (OPN, OPNA):
            with self.subTest(kind):
                _, sound = self.whole("e.s98", s98(note(1100, 4), 100, chips=(kind,)))
                self.assertAlmostEqual(loudest(sound[RATE // 4:RATE, 0]), height(1100, 4, CLOCK[kind] / (72 if kind == OPN else 144)), delta=2)
                _, sound = self.whole("f.s98", s98((0, 7, 0x3E, 0, 0, 200, 0, 1, 0, 0, 8, 15), 100, chips=(kind,)))
                self.assertAlmostEqual(loudest(sound[RATE // 4:RATE, 0]), CLOCK[kind] / (2 if kind == OPN else 4) / 16 / 200, delta=2)
        _, sound = self.whole("g.s98", s98((0, 7, 0x3E, 0, 0, 200, 0, 1, 0, 0, 8, 15), 100, chips=(AY,)))
        self.assertAlmostEqual(loudest(sound[RATE // 4:RATE, 0]), CLOCK[AY] / 2 / 16 / 200, delta=2)

    def test_prescaler(self) -> None:
        """Делитель частоты: с 0x2E голоса звучат вдвое выше."""
        _, sound = self.whole("h.s98", s98((0, 0x2E, 0), note(700, 4), 100))
        self.assertAlmostEqual(loudest(sound[RATE // 4:RATE, 0]), 2 * height(700, 4, CLOCK[OPN] / 72), delta=2)

    def test_sides(self) -> None:
        """У YM2608 голос можно поставить слева или справа, а вторая тройка голосов молчит, пока её не включат."""
        for voice, on in ((0, 0), (1, 0x80), (3, 0x80), (5, 0x80)):
            for sides in (0x80, 0x40):
                with self.subTest((voice, sides)):
                    song, sound = self.whole("i.s98", s98((0, 0x29, on), note(1000, voice=voice, sides=sides), 100, chips=(OPNA,)))
                    left, right = loud(sound[:, 0]), loud(sound[:, 1])
                    self.assertGreater(min((left, right), key=lambda one: -one), 0.02)
                    self.assertGreater(left / (right + 1e-9) if sides == 0x80 else right / (left + 1e-9), 100)
                    self.assertEqual(song.voices, 1)
        song, sound = self.whole("j.s98", s98((0, 0x29, 0), note(1000, voice=4), 100, chips=(OPNA,)))
        self.assertLess(loud(sound), 1e-3)

    def test_drums(self) -> None:
        """Каждый из шести барабанов звучит со своей стороны и стихает; громкость — по регистрам."""
        for drum in range(6):
            with self.subTest(drum):
                _, sound = self.whole("k.s98", s98((0, 0x11, 63, 0, 0x18 + drum, 0x80 | 23), 1, (0, 0x10, 1 << drum), 100, (0, 0x18 + drum, 0x40 | 15), 1, (0, 0x10, 1 << drum), 100, chips=(OPNA,)))
                first, second = sound[:RATE], sound[RATE + 882:]
                self.assertGreater(np.abs(first[:, 0]).max(), 0.05)
                self.assertLess(np.abs(first[:, 1]).max(), 1e-3)
                self.assertLess(np.abs(first[-RATE // 5:]).max(), 2e-3)
                self.assertAlmostEqual(loud(first[:RATE // 2, 0]) / loud(second[:RATE // 2, 1]), 2, delta=.1)    # восемь ступеней по 0,75 дБ

    def test_record(self) -> None:
        """Записанный звук: игра кладёт его в память микросхемы и играет с нужной скоростью."""
        steps = [8 if sample % 32 < 16 else 0 for sample in range(8192)]                 # вверх и вниз — пила
        data = bytes((steps[i] | 3) << 4 | steps[i + 1] | 3 for i in range(0, len(steps), 2))
        load = [1, 0, 1, 1, 0, 0x60, 1, 1, 2, 1, 2, 0, 1, 3, 0, 1, 4, 255, 1, 5, 255, 1, 0x0C, 255, 1, 0x0D, 255]
        for byte in data:
            load += [1, 8, byte]
        rate = 16000
        delta = round(rate * 65536 / (CLOCK[OPNA] / 144))
        last = len(data) // 32 - 1
        play = [1, 0, 1, 1, 1, 0xC2, 1, 2, 0, 1, 3, 0, 1, 4, last & 255, 1, 5, last >> 8, 1, 9, delta & 255, 1, 10, delta >> 8, 1, 11, 255, 1, 0, 0xA0]
        song, sound = self.whole("l.s98", s98(load, 1, play, 100, chips=(OPNA,)))
        self.assertAlmostEqual(loudest(sound[RATE // 10:RATE // 3, 0]), rate / 32, delta=8)
        self.assertLess(np.abs(sound[int(RATE * .7):]).max(), 1e-3)                       # 8192 отсчёта на 16 кГц — полсекунды
        self.assertEqual(song.voices, 1)

    def test_shake(self) -> None:
        """Дрожание: громкость голоса ходит с той скоростью, какую задали."""
        _, still = self.whole("m.s98", s98(note(1000), 200, chips=(OPNA,)))
        _, shaken = self.whole("n.s98", s98((0, 0x22, 8 | 3), note(1000, sides=0xF0), (0, 0x6C, 0x80), 200, chips=(OPNA,)))
        curve = lambda sound: np.sqrt(np.convolve(sound[RATE // 4:, 0] ** 2, np.ones(882) / 882, "valid"))
        steady, moving = curve(still), curve(shaken)
        self.assertLess(steady.max() / steady.min(), 1.05)
        self.assertGreater(moving.max() / moving.min(), 1.4)
        self.assertAlmostEqual(loudest(np.interp(np.arange(RATE * 1.5), np.arange(len(moving)), moving - moving.mean())), 6.37, delta=.8)

    def test_loop_and_end(self) -> None:
        """Песня с повтором стихает за восемь секунд, без него — кончается, как только отзвучали ноты."""
        _, sound = self.whole("o.s98", s98(note(1000), 100, note(1200), 100, again=0))
        self.assertAlmostEqual(len(sound) / RATE, 10, delta=.02)
        self.assertGreater(loud(sound[2 * RATE:3 * RATE]), 5 * loud(sound[9 * RATE:]))
        song, sound = self.whole("p.s98", s98(note(1000), 100, (0, 0x28, 0), 1))
        self.assertEqual(song.length, 1010)
        self.assertLess(len(sound) / RATE, 1.3)

    def test_two_chips(self) -> None:
        """Две микросхемы звучат вместе; о незнакомой просто не слышно."""
        song, sound = self.whole("q.s98", s98(note(1000), note(700, chip=1), 100, chips=(OPN, OPN)))
        self.assertEqual((song.chip, song.voices), ("2 × YM2203 (OPN)", 2))
        power = np.abs(np.fft.rfft(sound[:RATE, 0] * np.hanning(RATE)))
        for number in (1000, 700):
            at = round(height(number, 4, CLOCK[OPN] / 72))
            self.assertGreater(power[at - 2:at + 3].max(), 50 * power[at + 20:at + 60].max())
        song = self.open("r.s98", s98(note(1000, chip=1), 100, chips=(5, OPNA)))
        self.assertEqual((song.chip, song.voices), ("YM2608 (OPNA)", 1))
        self.assertEqual(self.refused("s.s98", s98(note(1000), 100, chips=(5,))), "OS_E_NO_OPERATION")

    def test_seek(self) -> None:
        """После перемотки звучит та же нота и так же громко, что и подряд."""
        body = []
        for step in range(20):
            body += [note(600 + 50 * step), 25]
        data = s98((0, 0x29, 0x80), *body, chips=(OPNA,))
        _, whole = self.whole("t.s98", data)
        song = self.open("t.s98", data)
        for ms in (3100, 700, 4900):
            ret, _ = self.do("SEEK", song.number, ms)
            self.assertAlmostEqual(ret[0], ms, delta=10)
            part = self.samples(song, self.read(song, 9000 * 8))[500:6000, 0]
            same = whole[ret[0] * RATE // 1000 + 500:, 0][:5500]
            self.assertAlmostEqual(loudest(part), loudest(same), delta=10)
            self.assertAlmostEqual(loud(part) / loud(same), 1, delta=.05)

    def test_wrong(self) -> None:
        """Испорченные файлы не роняют модуль."""
        good = s98((0, 0x29, 0x80), note(1000), 30, (0, 0x10, 63), 30, (1, 0, 0xA0), 30, chips=(OPNA, OPN), again=3)
        for bad in (good[:4], good[:0x1F], good[:0x40], s98(note(1000)), b"S984" + good[4:], b"S98:" + good[4:]):
            self.assertIn(self.refused("u.s98", bad), ("OS_E_BAD_VALUE", "OS_E_NOT_FOUND"))
        rng = random.Random(98)
        for _ in range(60):
            data = bytearray(good)
            for _ in range(rng.choice((1, 4, 20))):
                data[rng.randrange(4, len(data))] = rng.choice((0, 1, 127, 128, 253, 254, 255, rng.randrange(256)))
            try:
                song = self.open("v.s98", bytes(data))
            except Exception as wrong:
                self.assertTrue(hasattr(wrong, "status"), wrong)
                continue
            self.read(song, 40000)
            self.do("SEEK", song.number, rng.randrange(5000))
            self.read(song, 20000)
            self.close(song)


if __name__ == "__main__":
    unittest.main()
