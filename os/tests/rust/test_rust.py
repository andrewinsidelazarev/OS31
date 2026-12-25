"""Модуль на Rust на ядре-заменителе: библиотека os и на ПК говорит с ядром так же, как на плате."""
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "files"), str(HERE.parent / "host")]

import host                                                                             # noqa: E402
from bench import FilesTest                                                             # noqa: E402
from host import Client, Module, OsError                                                # noqa: E402

COPY, WHO, _, _, RIGHT, DISK, POST = *range(1, 7), 1002                                 # tests/modules/echo.rs


class EchoTest(FilesTest):
    def setUp(self) -> None:
        super().setUp()
        self.echo = Module("rustecho", folder=HERE.parent / "modules" / "rustecho")
        self.client = Client("klient", host.PROGRAM, "spawn")
        self.link = self.client.open("echo.rust")

    def tearDown(self) -> None:
        self.client.stop()
        self.assertEqual(self.echo.faults(), 0)
        self.echo.stop()
        super().tearDown()

    def test_exchange(self) -> None:
        data = bytes(i * 7 & 255 for i in range(100_000))
        ret, back = self.client.call(self.link, COPY, 1, 2, 3, 4, data=data, room=len(data))
        self.assertEqual((ret, back == data), ([1, 2, 3, 4], True))
        self.assertEqual(self.client.call(self.link, WHO, room=30)[1], b"klient")
        self.assertEqual(self.client.call(self.link, RIGHT)[0][:2], [1, 0])
        with self.assertRaises(OsError) as caught:
            self.client.call(self.link, 77)
        self.assertEqual(host.ERRORS[caught.exception.status], "OS_E_NO_OPERATION")

    def test_events(self) -> None:
        port = self.client.port()
        self.client.call(self.link, POST, 5, give=port)
        self.assertEqual([(e.code, e.arg[0], e.arg[3]) for e, _ in (self.client.receive(port) for _ in range(5))], [(100 + i, i, 3) for i in range(5)])

    def test_files(self) -> None:
        self.client.call(self.link, DISK)
        self.assertEqual([line for line in host.journal() if "диск:" in line], [])

    def test_memory_comes_back(self) -> None:
        for _ in range(3):
            self.client.call(self.link, DISK)
        before = self.echo.memory()
        for _ in range(20):
            self.client.call(self.link, DISK)
            self.client.call(self.link, COPY, data=b"x" * 50_000, room=50_000)
        self.assertEqual(self.echo.memory(), before)


if __name__ == "__main__":
    unittest.main()
