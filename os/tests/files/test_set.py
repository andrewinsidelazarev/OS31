"""Время и признаки файла (FILES_SET) и закрытый от чужих файл настроек."""
import unittest

from bench import ABI, F, NEW, READ, WRITE, App, FilesTest, host, images, text_time
from fakes import Clock


class SetTest(FilesTest):
    def start(self) -> None:
        self.clock = Clock(text_time((2026, 12, 23, 12, 0, 0)))
        super().start()

    def tearDown(self) -> None:
        super().tearDown()
        self.clock.stop()

    def set(self, path: str, time: int | None = None, marks: int | None = None) -> None:
        what = (F["SET_TIME"] if time is not None else 0) | (F["SET_MARKS"] if marks is not None else 0)
        self.app.path("SET", path, what, time or 0, marks or 0)

    def stranger(self, rights: str, name: str, kind: int) -> App:
        self.processes.append(App(rights, name, kind))
        return self.processes[-1]

    def test_time_and_marks(self) -> None:
        then = text_time((2001, 2, 3, 4, 5, 6))
        for kind in ("fat16", "fat32", "exfat"):
            with self.subTest(kind):
                name = kind
                disk = self.insert(images.make(kind, {"СТАРЫЙ.TXT": images.File(b"abc"), "ПАПКА": {}}), name)
                path = f"/{name}/старый.txt"
                self.set(path, time=then)
                self.assertEqual(self.app.stat(path), (F["IS_FILE"], 3, then))
                self.set(path, marks=F["READ_ONLY"] | F["HIDDEN"])
                self.assertEqual(self.app.stat(path), (F["IS_FILE"] | F["READ_ONLY"] | F["HIDDEN"], 3, then))
                self.refuse("READ_ONLY", self.app.open_file, path, WRITE)
                self.set(path, time=then + 2, marks=F["SYSTEM"])
                self.assertEqual(self.app.stat(path), (F["IS_FILE"] | F["SYSTEM"], 3, then + 2))
                self.set(f"/{name}/папка", time=then)
                self.assertEqual(self.app.stat(f"/{name}/папка")[2], then)
                self.refuse("NOT_FOUND", self.set, f"/{name}/нет", time=then)
                self.refuse("BAD_VALUE", self.app.path, "SET", path, 0)
                self.refuse("BAD_VALUE", self.app.path, "SET", path, F["SET_MARKS"], 0, F["IS_FOLDER"])
                self.app.flush(f"/{name}")
                self.sound(disk.image())

    def test_open_file_keeps_the_time(self) -> None:  # так копирует Windows: запись, время, закрытие
        then = text_time((1999, 12, 31, 23, 59, 58))
        for kind in ("fat32", "exfat"):
            with self.subTest(kind):
                disk = self.insert(images.make(kind), kind)
                path, data = f"/{kind}/копия.bin", bytes(range(256)) * 300
                number, _ = self.app.open_file(path, WRITE | NEW)
                self.app.write(number, 0, data)
                self.set(path, time=then)
                self.app.close_file(number)
                self.app.flush(f"/{kind}")
                self.assertEqual(self.app.stat(path), (F["IS_FILE"], len(data), then))
                self.assertEqual(self.app.get(path), data)
                number, _ = self.app.open_file(path, WRITE)     # записали ещё — время новое
                self.set(path, time=then)
                self.app.write(number, 5, b"x")
                self.app.close_file(number)
                self.assertGreater(self.app.stat(path)[2], text_time((2026, 1, 1, 0, 0, 0)))
                self.sound(disk.image())

    def test_rights(self) -> None:
        self.insert(images.make("fat16", {"A": images.File(b"1")}))
        reader = self.program("files")
        self.refuse("DENIED", reader.path, "SET", "/evo/A", F["SET_TIME"], 1)
        self.refuse("NO_OPERATION", self.program("system.write").path, "SET", "/sys/нет", F["SET_TIME"], 1)

    def test_settings_are_secret(self) -> None:
        owner = self.stranger("system.write", "settings", host.SERVICE)
        owner.put("/sys/settings.new", b"!wifi.password=1")
        owner.rename("/sys/settings.new", "/sys/settings.txt")
        for stranger in (self.app, self.program("files files.write system.write", host.SERVICE), self.stranger("system.write", "settings", host.PROGRAM)):
            for path in ("/sys/settings.txt", "/sys/settings.new", "/sys//./settings.txt", "/sys/x/../settings.txt"):
                self.refuse("DENIED", stranger.open_file, path, READ)
                self.refuse("DENIED", stranger.remove, path)
                self.refuse("DENIED", stranger.rename, path, "/sys/other")
        service = self.program("system.write", host.SERVICE)
        service.put("/sys/other", b"2")
        self.refuse("DENIED", service.rename, "/sys/other", "/sys/settings.txt")
        self.assertEqual(owner.get("/sys/settings.txt"), b"!wifi.password=1")
        self.assertIn("settings.txt", self.app.list("/sys"))
        self.assertEqual(ABI["OS_E_DENIED"], -7)


if __name__ == "__main__":
    unittest.main()
