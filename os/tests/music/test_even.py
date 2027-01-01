"""Нормализатор: громкость песни ровняет модуль, и это можно выключить (`MUSIC_EVEN`)."""
import unittest

import aytunes
import miditunes
import numpy as np
import opltunes
import saatunes
import sidtunes
from bench import About, MusicTest, error
from host import ABI, OsError
from miditunes import Track, song
from test_ay import RATE, power
from test_player import ladder, wave
from test_sid import tone

BANK = "/sys/SYSTEM31/SOUNDFONTS/bank.sf2"
SECOND = RATE * 8                                                                       # байтов в секунде звука


class EvenTest(MusicTest):
    MODULES = ("midi", "ay", "sid", "saa", "opl", "wav", "tracker")

    def setUp(self) -> None:
        super().setUp()
        self.files.files[BANK] = miditunes.sines()

    def even(self, one: About, on: bool, ms: int = 0) -> int:
        return self.do("EVEN", one.number, ms, int(on), timeout=60000)[0][0]

    def piece(self, one: About, seconds: float = 1) -> np.ndarray:
        return self.samples(one, self.read(one, int(seconds * RATE) * 8))

    def test_all_kinds(self) -> None:
        """Выключили — тот же звук с другим усилением, одним на всю песню; включили — прежний."""
        makers = {"a.mid": miditunes.tune(1), "a.pt3": aytunes.pt3(3), "a.tfc": aytunes.tfc(3), "a.sid": sidtunes.psid(3), "a.saa": saatunes.etracker(3), "a.vgm": opltunes.vgm(3)}
        differs = 0
        for name, data in makers.items():
            with self.subTest(name):
                one = self.open(name, data, rate=RATE)
                self.assertTrue(one.flags & ABI["MUSIC_CAN_LEVEL"])
                first = self.piece(one, 3)
                self.assertEqual(self.even(one, False), 0)
                plain = self.piece(one, 3)
                self.assertEqual(self.even(one, True), 0)
                again = self.piece(one, 3)
                self.assertLess(np.abs(first - again).max(), .02)
                ratio = (first * plain).sum() / (first ** 2).sum()
                self.assertGreater(ratio, 0)
                self.assertLess(power(plain - first * ratio), power(plain) * .1)        # остаток — работа ограничителя
                differs += abs(ratio - 1) > .02
                self.assertLess(np.abs(plain).max(), .9)
                self.close(one)
        self.assertGreaterEqual(differs, 3)

    def test_quiet_and_loud(self) -> None:
        """Нормализатор сводит тихую и громкую песни, а без него тихая так и остаётся тихой."""
        found = {}
        for force in (45, 110):
            track = Track()
            for at in range(0, 9600, 480):
                for key in (57, 61, 64):
                    track.note(at, 400, key, force)
            one = self.open("a.mid", song(track))
            for on in (True, False):
                self.even(one, on)
                found[force, on] = power(self.piece(one, 4))
            self.close(one)
        step = lambda on: 20 * np.log10(found[110, on] / found[45, on])                 # noqa: E731
        self.assertLess(step(True), 4)
        self.assertGreater(step(False), 8)

    def test_place_and_choice(self) -> None:
        """Песня продолжается с того места, которое назвали, а выбор помнится при перемотке и для других песен файла."""
        one = self.open("a.mid", miditunes.tune(1))
        self.assertEqual(self.even(one, False, 2000), 2000)
        there = self.piece(one)
        self.do("SEEK", one.number, 2000, timeout=60000)
        self.assertTrue(np.array_equal(there, self.piece(one)))
        self.even(one, True, 2000)
        self.assertFalse(np.array_equal(there, self.piece(one)))
        self.close(one)
        one = self.open("b.sid", tone((440, 550, 660)))
        found = {}
        for on in (True, False):
            self.even(one, on)
            self.do("SONG", one.number, 1, room=2048, timeout=60000)
            found[on] = self.piece(one, 2)
        self.assertGreater(abs(power(found[True]) / power(found[False]) - 1), .1)
        self.do("SONG", one.number, 1, room=2048, timeout=60000)
        self.assertTrue(np.array_equal(found[False], self.piece(one, 2)))
        self.close(one)

    def test_recordings(self) -> None:
        """У записанного звука нормализатора нет — и на звуковой карте Evo тоже: играет она, а не ОС."""
        for name, data, more in (("a.wav", wave(ladder(2)), {}), ("a.pt3", aytunes.pt3(3), dict(mode="CHIPS", cards=ABI["EVO_CARD_AY"]))):
            one = self.open(name, data, **more)
            self.assertFalse(one.flags & ABI["MUSIC_CAN_LEVEL"], name)
            with self.assertRaises(OsError) as caught:
                self.even(one, False)
            self.assertEqual(error(caught), "OS_E_BAD_VALUE", name)
            self.assertTrue(self.read(one, 4096))                                       # отказ песне не помешал
            self.close(one)


if __name__ == "__main__":
    unittest.main()
