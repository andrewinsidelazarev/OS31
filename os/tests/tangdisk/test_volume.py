"""Том /tang: настоящие службы files и tangdisk, а карта — модель."""
import random

from cardbench import ABI, Card, CardTest, Line, Module, host

import images                                                                           # эти два — из tests/files
from bench import App

TREE = {"CORES": {"OS.BIN": random.Random(1).randbytes(300_000), "Пустая": {}}, "Музыка.mod": random.Random(2).randbytes(70_001), "a.txt": b"hello"}


class VolumeTest(CardTest):
    app = kernel = None

    def stop(self) -> None:
        if self.app:
            self.app.stop()
        self.app = None
        super().stop()
        if self.kernel:
            self.kernel.stop()
        self.kernel = None

    def begin(self, kind: str = "fat32", blocks: int = 131072) -> None:
        self.stop()
        host.forget()
        self.journal: list[str] = []
        self.card = Card(blocks)
        self.card.load(images.make(kind, TREE, blocks, label=""))
        self.system, self.kernel = host.Disk(256, 4096, ABI["BLOCK_FLAG_ERASE"]), host.Client("kernel", host.DRIVER)  # диск самой ОС, пустой
        self.system.load(b"\xFF" * (256 * 4096))
        self.system.port(self.kernel, "block.system")
        self.line, self.files, self.disk = Line(self.card), Module("files"), Module("tangdisk")
        self.addCleanup(self.stop)
        self.app = App()
        self.wait(lambda: "tang" in self.app.volumes())

    def work(self, kind: str) -> None:
        self.begin(kind)
        self.assertEqual(self.app.get("/tang/CORES/OS.BIN"), TREE["CORES"]["OS.BIN"])
        self.assertEqual(self.app.get("/tang/Музыка.mod"), TREE["Музыка.mod"])
        new = random.Random(3).randbytes(400_123)
        self.app.put("/tang/CORES/NEW.BIN", new)
        self.app.rename("/tang/a.txt", "/tang/CORES/b.txt")
        self.app.remove("/tang/Музыка.mod")
        self.app.flush("/tang")
        self.assertEqual(self.app.get("/tang/CORES/NEW.BIN"), new)
        self.clean()
        report = images.check(self.card.image())
        self.assertEqual(report.errors, [])
        found = report.files()
        self.assertEqual({name.lstrip("/"): bytes(data) for name, data in found.items() if data is not None},
                         {"CORES/OS.BIN": TREE["CORES"]["OS.BIN"], "CORES/NEW.BIN": new, "CORES/b.txt": b"hello"})

    def test_fat32(self) -> None:
        self.work("fat32")

    def test_exfat(self) -> None:
        self.work("exfat")

    def test_other_core_while_a_file_is_open(self) -> None:
        self.begin()
        number, _ = self.app.open_file("/tang/CORES/OS.BIN")
        self.app.read(number, 0, 1000)
        self.card["core"] = 0
        self.wait(lambda: "tang" not in self.app.volumes())
        with self.assertRaises(host.OsError) as error:
            self.app.read(number, 100_000, 1000)
        self.assertEqual(error.exception.status, ABI["OS_E_NO_MEDIA"])
        self.card.dll.model_reload()
        self.card["core"] = 1
        self.wait(lambda: "tang" in self.app.volumes())
        self.assertEqual(self.app.get("/tang/a.txt"), b"hello")
        self.clean()

    def test_speed(self) -> None:
        """Файл читается одной серией: время карты и моста — почти все в самих данных."""
        self.begin()
        self.app.get("/tang/a.txt")
        start, series = self.card.dll.model_time_us(), self.card["cmd18"] + self.card["cmd17"]
        self.app.get("/tang/CORES/OS.BIN", 65536)
        spent = self.card.dll.model_time_us() - start
        self.assertLess(self.card["cmd18"] + self.card["cmd17"] - series, 8)
        self.assertGreater(300_000 / spent, 0.9, "мегабайтов в секунду")
