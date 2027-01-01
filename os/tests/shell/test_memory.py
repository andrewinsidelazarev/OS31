"""Память одна на всех: песня, картинки, «Файлы» — и никто не роняет соседа.

Так ОС работала у человека 28.12.2026: играла музыка, в «Просмотре» листали картинки, и «Музыка» упала — ей не дали двух с половиной
килобайтов. Здесь то же самое, а память — как на плате: board.py.
"""
import struct
import sys
import time
import unittest

import numpy as np

from test_shell import Desk, HERE                                                       # он же находит остальные папки проверок
from test_viewer import plain
from board import Board
from disks import RealDisks
from fakes import Audio
import host
from host import ABI
sys.path.append(str(HERE.parent / "music"))                                              # в конец: bench.py есть и там, и у files
import tunes  # noqa: E402

NEED, BORROW, LEAVE, SERVICES = 256, 128, 896, 512                                      # страницы: kernel/main/share.hpp


class ShareTest(unittest.TestCase):
    """Правило ядра само по себе: kernel/main/share.hpp."""

    def setUp(self) -> None:
        self.left = lambda free, used, lends=0: host.host().host_share_left(free, used, lends)   # noqa: E731
        self.borrows = host.host().host_share_borrows

    def hog(self, free: int, lends: int = 0) -> tuple[int, int]:
        """Программа берёт по странице, пока дают. Ответ: сколько взяла и сколько осталось свободным."""
        used = borrowed = 0
        while True:
            if not self.left(free, used, lends):
                if not self.borrows(free, borrowed, 1):
                    return used, free
                borrowed += 1
            used, free = used + 1, free - 1

    def test_one_leaves_room_for_others(self) -> None:
        for free in (6656, 4000, 2500, 1500, 1000):
            with self.subTest(free=free):
                used, rest = self.hog(free)
                self.assertGreaterEqual(rest, SERVICES + NEED // 2)
                if free >= 4000:
                    self.assertGreaterEqual(rest, SERVICES + NEED + LEAVE - BORROW)
                    self.assertGreater(used, free // 2)                                 # а сама получила больше половины

    def test_the_next_one_can_open_a_picture(self) -> None:
        """После самой жадной программы другая запускается и берёт картинку во весь экран."""
        _, rest = self.hog(4000)
        self.assertGreaterEqual(self.left(rest, 120), 1280 * 720 * 2 // 4096 + 1)

    def test_small_needs_are_met(self) -> None:
        """Пятеро подряд забрали всё, что им дают. Каждому потом понадобилось ещё немного — и нашлось."""
        free, had = 5000, []
        for _ in range(5):
            used, free = self.hog(free)
            had.append(used)
        self.assertTrue(all(used > 16 for used in had), had)
        self.assertGreaterEqual(free, SERVICES)

    def test_a_lender_may_take_more(self) -> None:
        """Обещал отдать по просьбе — может занять и то, что другие оставляют соседям. Но не запас служб и не запас на нужду."""
        for free in (4000, 2500, 1500):
            with self.subTest(free=free):
                used, rest = self.hog(free, 1)
                self.assertEqual(used, free - SERVICES - NEED + BORROW)
                self.assertEqual(rest, SERVICES + NEED - BORROW)

    def test_never_from_the_services(self) -> None:
        for free in range(0, SERVICES + 1):
            self.assertEqual(self.left(free, 0), 0)
            self.assertEqual(self.left(free, 0, 1), 0)
            self.assertFalse(self.borrows(free, 0, 1))


class MemoryTest(unittest.TestCase):
    def test_song_pictures_and_files(self) -> None:
        colors = [(200 - 30 * at, 60 + 25 * at, 40 + 40 * (at % 3)) for at in range(4)]
        tree = {f"{at}.jpg": plain(color, size=(1600, 900)) for at, color in enumerate(colors)} | {"SONGS": {"Many.xm": tunes.many_sounds(126)}}
        board = Board()
        self.addCleanup(board.off)
        audio = Audio(1)
        desk = Desk(disks={"evo": tree}, real=RealDisks, pictures=("jpeg", "png", "tracker"), extra=("clipboard", "library", "explorer"), more=(audio,))
        self.addCleanup(desk.stop)
        desk.see("Карта Evo")
        time.sleep(0.5)
        before = board.free()
        client = host.Client("program", host.PROGRAM, "programs files")
        self.addCleanup(client.stop)
        shell = client.open("shell")
        ask = lambda path: client.call(shell, ABI["SHELL_OPEN"], data=path.encode())
        music = host.Module("music", folder=host.OS_ROOT / "apps" / "music")
        try:
            time.sleep(0.5)
            ask("/evo/SONGS/Many.xm")
            end = time.monotonic() + 60
            while not audio.streams:                                                    # слово «ИГРАЕТ» первые полсекунды стоит и пока файл читают
                self.assertLess(time.monotonic(), end, host.journal())
                time.sleep(0.05)
            client.call(client.open("app.files"), ABI["APP_OPEN"], data=b"/evo")
            desk.see("всего:", timeout=20)
            viewer = host.Module("viewer", folder=host.OS_ROOT / "apps" / "viewer")
            try:
                time.sleep(0.5)
                ask("/evo/0.jpg")
                for at in range(4):
                    if at:
                        desk.keyboard.press("right")
                    # Ждать, пока экран замрёт, нельзя: песня играет, и полоски спектра бегут всё время.
                    desk.see(f"{at + 1} из 4", hidden=["Читаем", "Не хватило памяти"], timeout=25)
                desk.keyboard.press("f11")
                time.sleep(1)
                self.assertLess(board.fullest()["formats"], 1000)                       # готовой картинки служба у себя не держит
                self.assertGreater(board.free(least=True), SERVICES * 4)
                self.assertEqual((viewer.faults(), music.faults()), (0, 0), host.journal())
            finally:
                viewer.stop()
            self.assertEqual({name for name, *_ in board.refused()}, {"tracker"})       # отказали только песне: целиком она не влезла
            self.assertTrue(audio.streams, host.journal())                              # песня всё ещё идёт
        finally:
            music.stop()
        end = time.monotonic() + 30                                                     # модули форматов без работы уходят через 15 с
        while board.free() < before - 1024:
            self.assertLess(time.monotonic(), end, board.fullest())
            time.sleep(0.2)


if __name__ == "__main__":
    unittest.main()
