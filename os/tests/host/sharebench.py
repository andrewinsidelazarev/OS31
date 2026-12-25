"""Стенд служб ftp и smb: сама служба, под ней — настоящая служба files с дисками в памяти, сеть — сокеты Windows."""
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "files"), str(HERE)]

from bench import ABI, ALL_RIGHTS, F, FilesTest, Module, OsError, advance, host, images, text_time   # noqa: E402,F401
from fakes import Clock, Settings                                                       # noqa: E402
from winnet import Net                                                                  # noqa: E402

NOW = text_time((2026, 12, 23, 12, 0, 0))
USER, PASSWORD = "Андрей", "проверка 1"                                                 # выдуманные, только для стенда


class ShareTest(FilesTest):
    module, port, kind = "", 0, "fat32"
    account = True

    def start(self) -> None:
        self.settings, self.clock = Settings(), Clock(NOW)
        if self.account:
            self.settings.put(f"{self.module}.user", USER)
            self.settings.put(f"{self.module}.password", PASSWORD, ABI["SETTINGS_SECRET"])
        super().start()
        self.net = Net()
        self.server = Module(self.module)
        self.control = host.Client("console")
        self.link = self.control.open(f"share.{self.module}")

    def setUp(self) -> None:
        super().setUp()
        self.tree = {"ЧИТАЙ.TXT": images.File(b"abc\r\n"), "ИГРЫ": {"Очень длинное имя.trd": images.File(bytes(range(256)) * 2000), "b.scl": images.File(b"")}, "Пусто": {}}
        self.disk = self.insert(images.make(self.kind, self.tree))
        if self.account:
            self.until(lambda: self.port in self.net.ports)

    def tearDown(self) -> None:
        self.control.stop()
        faults = self.server.faults()
        self.server.stop()
        self.net.stop()
        try:
            super().tearDown()
            self.assertEqual(faults, 0)
        finally:
            self.settings.stop()
            self.clock.stop()

    def until(self, ready, seconds: float = 20) -> None:
        end = time.time() + seconds
        while not ready():
            if time.time() > end:
                raise AssertionError("не дождались: " + "; ".join(host.journal()))
            time.sleep(0.01)

    def state(self) -> tuple[int, int]:
        """Что служба говорит о себе: состояние и сколько гостей."""
        ret, _ = self.control.call(self.link, ABI["SHARE_STATE"])
        self.assertEqual(ret[1], self.port)
        return ret[0], ret[2]

    def empty(self) -> None:
        """Все гости ушли, и служба это заметила."""
        import socket
        for _ in range(2):                                                              # уборка — при каждом новом госте
            self.until(lambda: self.state()[1] == 0)
            time.sleep(0.05)
            socket.create_connection(("127.0.0.1", self.net.ports[self.port])).close()
