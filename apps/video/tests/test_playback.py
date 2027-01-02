"""Проверка внешнего видеоплеера на стенде Windows."""
from pathlib import Path
import sys
import unittest

APP = Path(__file__).resolve().parents[1]
OS = APP.parents[1] / "os"
sys.path.insert(0, str(OS / "tests/shell"))
import test_video_player as bench
from test_shell import Desk
from disks import RealDisks
import host
import movies


class CardPlayback(unittest.TestCase):
    def start(self, movie=""):
        # У нового рабочего стола должны быть свои службы и порты.
        host.forget()
        self.audio = bench.VideoAudio()
        self.audio.speed = 0.1
        tree = {"A sample.v31": movies.stream(), "Second.tgv": movies.tgv(80, audio=False)}
        disks = {"evo": tree, "tang": bench.player_card()}
        d = Desk(disks=disks, real=RealDisks, pictures=("v31", "tgv"), extra=("library",), more=(self.audio,))
        self.addCleanup(d.stop)
        d.see("Карта Evo")
        place = ("/tang/SYSTEM31/APPS/Video.app", "", "/tang/SYSTEM31/APPS/Video.app/data")
        player = host.Module("video", folder=APP, place=place, arguments=movie)
        self.addCleanup(player.stop)
        self.addCleanup(lambda: self.assertEqual(player.faults(), 0, host.journal()))
        return d

    def test_library_without_arguments(self):
        d = self.start()
        d.see("Видео", "Нажмите Enter, чтобы выбрать ролик в медиатеке")
        d.keyboard.press("\r")
        d.see("Библиотека видео", "A sample.v31", "Second.tgv", timeout=12)
        d.keyboard.press("\r")
        d.see("A sample.v31", "0:02", hidden=["Библиотека видео", "Пауза"])

    def test_path_argument(self):
        d = self.start("/evo/A sample.v31")
        d.see("A sample.v31", "0:02", hidden=["Пауза"])
        d.keyboard.press(" ")
        d.see("Пауза", hidden=["Продолжить"])
        d.keyboard.press(" ")
        d.see("A sample.v31", "0:02", hidden=["Пауза"])
        d.keyboard.press(" ")
        d.see("Пауза")
        d.keyboard.press("f11")
        d.see("Esc")
        d.keyboard.press("\r")
        d.see("Текущая папка", "Second.tgv")


if __name__ == "__main__":
    unittest.main(verbosity=2)
