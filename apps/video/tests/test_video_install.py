"""Проверка двух Video.app службой programs на стенде Windows.

Из корня OS31 передайте два program.elf. Первый берётся из сборки системы,
второй из установочного пакета для карты. Нужен собранный стенд programs.
"""
import hashlib
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path("os/tests/programs").resolve()))
import test_programs as bench


class VideoInstallTest(bench.ProgramsTest):
    def setUp(self):
        super().setUp()
        # Имена обязательных интерфейсов платы для проверки запуска.
        # Стенд фиксирует переданный ядру образ, но не исполняет RISC-V.
        for service in (b"screen", b"settings", b"video", b"picture", b"audio"):
            bench.host.host().host_declare(service)
        self.system_path = "/sys/SYSTEM31/APPS/Video.app"
        self.card_path = "/evo/APPS/Video.app"
        self.copy_path = "/evo/Copy.app"
        for folder in ("/sys/SYSTEM31", "/sys/SYSTEM31/APPS", self.system_path):
            self.app.folder(folder)
        self.app.put(self.system_path + "/program.elf", SYSTEM)
        self.insert(bench.images.make("fat32", {
            "APPS": {"Video.app": {"program.elf": bench.File(CARD)}},
            "Copy.app": {"program.elf": bench.File(SYSTEM)},
            "A sample.avi": bench.File(b"clip"),
        }))

    def test_reserved_name(self):
        self.assertEqual(self.shell.look(self.system_path)["name"], "video")
        self.assertEqual(self.shell.look(self.system_path)["answer"], 0)
        self.refuse("EXISTS", self.shell.look, self.copy_path)
        self.refuse("EXISTS", self.shell.start, self.copy_path)

    def test_consent_and_launch(self):
        path = self.card_path
        about = self.shell.look(path)
        self.assertEqual(about["name"], "videocard")
        self.assertEqual(about["version"], 0x000100)
        self.assertEqual(about["rights"], "files")
        self.assertEqual(about["mark"], hashlib.sha256(CARD).digest())
        self.assertEqual(about["answer"], bench.P["ASKS"])
        self.denied("ASKS", "", path)
        self.shell.allow(path, about["mark"])
        self.assertEqual(self.shell.look(path)["answer"], 0)
        movie = "/evo/A sample.avi"
        first = self.shell.start(path, movie.encode())
        player = self.last()
        self.assertEqual(player.arguments, movie)
        self.assertEqual(player.image(), CARD)
        self.assertEqual(player.rights, "files")
        self.assertEqual(player.get(movie), b"clip")
        self.assertEqual(player.bundle, path)
        self.assertEqual(self.shell.running()[0]["name"], "videocard")
        self.shell.kill(first)
        self.assertEqual(self.shell.running(), [])
        self.shell.start(self.system_path)
        self.assertEqual(self.last().image(), SYSTEM)
        self.assertEqual(self.last().bundle, self.system_path)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("test_video_install.py SYSTEM_ELF CARD_ELF")
    SYSTEM, CARD = (Path(s).read_bytes() for s in sys.argv[1:])
    for name, image in (("System", SYSTEM), ("Card", CARD)):
        print(name, len(image), hashlib.sha256(image).hexdigest())
    unittest.main(argv=[sys.argv[0]], verbosity=2)
