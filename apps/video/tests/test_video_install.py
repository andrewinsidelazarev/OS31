"""Проверка единственного Video.app на карте Tang через службы files и programs."""
import hashlib
from pathlib import Path
import sys
import unittest
from zipfile import ZipFile

APP = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(APP.parents[1] / "os/tests/programs"))
import test_programs as bench

MANIFEST = (APP / "module.txt").read_text(encoding="utf-8").splitlines()
VERSION = next(line.split()[1] for line in MANIFEST if line.startswith("version "))
BUILD = APP / "builds" / VERSION
ELF = BUILD / "Video.app/program.elf"
PACKAGE = BUILD / f"Video-{VERSION}.zip"
PLAYER = "/tang/SYSTEM31/APPS/Video.app"


class VideoPackageTest(unittest.TestCase):
    def test_card_package(self):
        if PACKAGE is None:
            self.skipTest("Передан отдельный ELF")
        entry = "SYSTEM31/APPS/Video.app/program.elf"
        with ZipFile(PACKAGE) as archive:
            self.assertEqual(archive.namelist(), [entry])
            self.assertEqual(archive.read(entry), ELF.read_bytes())


class VideoInstallTest(bench.ProgramsTest):
    @classmethod
    def setUpClass(cls):
        cls.image = ELF.read_bytes()

    def setUp(self):
        super().setUp()
        # Имена обязательных интерфейсов платы для проверки запуска.
        # Стенд фиксирует переданный ядру образ, но не исполняет RISC-V.
        for service in (b"screen", b"settings", b"video", b"picture", b"audio"):
            bench.host.host().host_declare(service)
        for folder in ("/sys/SYSTEM31", "/sys/SYSTEM31/APPS"):
            self.app.folder(folder)
        self.insert(bench.images.make("fat32", {
            "SYSTEM31": {"APPS": {"Video.app": {"program.elf": bench.File(self.image)}}},
        }), name="tang")

    def test_consent_and_launch(self):
        self.insert(bench.images.make("exfat", {"A sample.avi": bench.File(b"clip")}), name="evo-nemo1")
        path = PLAYER
        about = self.shell.look(path)
        self.assertEqual(about["name"], "video")
        passport = self.shell.passport(path)
        self.assertEqual(passport["version"], VERSION)
        self.assertEqual(passport["title"], "Видео")
        self.assertEqual(passport["genre"], "video-player")
        self.assertEqual(about["rights"], "files")
        self.assertEqual(about["mark"], hashlib.sha256(self.image).digest())
        self.assertEqual(about["answer"], bench.P["ASKS"])
        self.denied("ASKS", "", path)
        self.shell.allow(path, about["mark"])
        self.assertEqual(self.shell.look(path)["answer"], 0)
        movie = "/evo-nemo1/A sample.avi"
        first = self.shell.start(path, movie.encode())
        player = self.last()
        self.assertEqual(player.arguments, movie)
        self.assertEqual(player.image(), self.image)
        self.assertEqual(player.rights, "files")
        self.assertEqual(player.get(movie), b"clip")
        self.assertEqual((player.bundle, player.copy, player.data), (path, "", f"{path}/data"))
        self.assertEqual(self.shell.running()[0]["app"], path)
        self.shell.kill(first)
        self.assertEqual(self.shell.running(), [])

    def test_single_player(self):
        self.shell.allow(PLAYER, self.shell.look(PLAYER)["mark"])
        first = self.shell.start(PLAYER)
        self.last().put("/data/position", b"42")
        self.assertEqual(self.app.get(f"{PLAYER}/data/position"), b"42")
        self.assertEqual(self.answer(PLAYER), ("EXISTS", first, ""))
        self.assertEqual([(p["name"], p["number"]) for p in self.shell.running()], [("video", first)])
        self.shell.kill(first)
        self.assertEqual(self.shell.look(PLAYER)["answer"], 0)
        second = self.shell.start(PLAYER)
        self.assertNotEqual(first, second)
        self.assertEqual(self.last().get("/data/position"), b"42")
        self.shell.kill(second)


if __name__ == "__main__":
    if len(sys.argv) > 2:
        raise SystemExit("test_video_install.py [CARD_ELF]")
    if len(sys.argv) == 2:
        ELF = Path(sys.argv[1])
        PACKAGE = None
    unittest.main(argv=[sys.argv[0]], verbosity=2)
