"""Стенд карты microSD Tang: настоящая служба tangdisk, а за драйвером линии — модель моста и карты (model.cpp)."""
import ctypes as ct
import sys
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "host"), str(HERE.parent / "files")]

import host                                                                             # noqa: E402
from host import ABI, Client, Module, OsError, Service                                  # noqa: E402

E = {name[5:]: value for name, value in ABI.items() if name.startswith("OS_E_")}
SECTORS = 16384
NEVER = ("talked_busy", "ctrl_busy", "strange", "foreign", "bad_taken", "overclocked")


class Card:
    """Модель: card.image — содержимое карты, card["long_ns"] = … — помехи и счётчики по именам из model.cpp."""

    def __init__(self, sectors: int = SECTORS, sdhc: bool = True) -> None:
        self.dll = ct.CDLL(str(host.compile_dll("sdmodel", [HERE / "model.cpp"], [HERE], [], False)))
        self.dll.model_image.restype = ct.POINTER(ct.c_uint8)
        self.dll.model_get.restype = self.dll.model_time_us.restype = ct.c_int64
        self.dll.model_set.argtypes = [ct.c_char_p, ct.c_int64]
        self.dll.model_new(sectors, int(sdhc))
        self.sectors = sectors
        self.bytes = (ct.c_uint8 * (sectors * 512)).from_address(ct.addressof(self.dll.model_image().contents))

    def __getitem__(self, name: str) -> int:
        return self.dll.model_get(name.encode())

    def __setitem__(self, name: str, value: int) -> None:
        self.dll.model_set(name.encode(), value)

    def load(self, data: bytes, at: int = 0) -> None:
        ct.memmove(ct.addressof(self.bytes) + at * 512, bytes(data), len(data))

    def image(self) -> bytes:
        return bytes(self.bytes)

    def blocks(self, at: int, count: int) -> bytes:
        return ct.string_at(ct.addressof(self.bytes) + at * 512, count * 512)

    def written(self) -> list[int]:
        room = (ct.c_uint32 * 100000)()
        return list(room[:self.dll.model_written(room, len(room))])


class Line(Service):
    """Драйвер tang."""

    def __init__(self, card: Card) -> None:
        self.card, self.ready = card, True
        super().__init__("tang", "tang.link", self.answer)

    def answer(self, request, data):
        if not self.ready:
            return ABI["OS_E_ABSENT"], (), b""
        assert request.code in (ABI["TANG_READ"], ABI["TANG_WRITE"]), "линию настраивает служба screen"
        assert request.arg[0] % 4 == 0
        if request.code == ABI["TANG_READ"]:
            count = request.out_size // 4
            assert 0 < count <= ABI["TANG_READ_WORDS"] and request.out_size % 4 == 0
            words = (ct.c_uint32 * count)()
            return (0, (), bytes(words)) if self.card.dll.model_read(request.arg[0], words, count) else (ABI["OS_E_IO"], (), b"")
        assert data and len(data) % 4 == 0 and (len(data) <= 1024 or request.arg[1] == 1)  # иначе адрес внутри вызова пошёл бы заново
        for at in range(0, len(data), 1024):
            part = data[at:at + 1024]
            words = (ct.c_uint32 * (len(part) // 4)).from_buffer_copy(part)
            if not self.card.dll.model_write(request.arg[0] + at, words, len(words)):
                return ABI["OS_E_IO"], (), b""
        return 0, (), b""


class Files(Service):
    """Служба files глазами tangdisk: берёт диск и работает с его секторами напрямую."""

    def __init__(self) -> None:
        self.port, self.name, self.attached, self.detached = 0, "", 0, 0
        super().__init__("files", "files", self.answer)

    def answer(self, request, data):
        if request.code == ABI["FILES_ATTACH"]:
            assert request.passed > 0 and not self.port
            self.port, self.name = request.passed, data.decode()
            self.attached += 1
            return 0, (self.attached,), b""
        if request.code == ABI["FILES_DETACH"]:
            assert request.arg[0] == self.attached and self.port
            self.port = 0
            self.detached += 1
            return 0, (), b""
        assert request.code == ABI["FILES_VOLUME"], request.code
        return ABI["OS_E_NOT_FOUND"], (), b""

    def info(self) -> tuple[list, str]:
        ret, name = self.call(self.port, ABI["BLOCK_INFO"], room=48)
        return ret, name.decode()

    def read(self, block: int, count: int = 1, offset: int = 0, size: int = 0) -> bytes:
        return self.call(self.port, ABI["BLOCK_READ"], block, offset, room=size or count * 512)[1]

    def write(self, block: int, data: bytes) -> None:
        self.call(self.port, ABI["BLOCK_WRITE"], block, data=data)

    def sync(self) -> None:
        self.call(self.port, ABI["BLOCK_SYNC"])


class CardTest(unittest.TestCase):
    disk = files = line = None
    core: dict[str, int] = {}                                                           # какой мост в ядре Tang: без кольца, rings=1 — с кольцом

    def stop(self) -> None:
        for part in (self.disk, self.files, self.line):
            if part:
                part.stop()
        self.disk = self.files = self.line = None

    def start(self, sectors: int = SECTORS, sdhc: bool = True, ready: bool = True, **faults) -> None:
        self.stop()                                                                     # модель одна на всех: прежняя служба трогала бы новую карту
        host.forget()
        self.journal: list[str] = []
        self.card = Card(sectors, sdhc)
        for name, value in (self.core | faults).items():
            self.card[name] = value
        self.line, self.files = Line(self.card), Files()
        self.disk = Module("tangdisk")
        self.addCleanup(self.stop)
        if ready:
            self.wait(lambda: self.files.port)
            self.about = self.files.info()

    def said(self, text: str) -> int:
        """Сколько раз это сказано в журнале с начала проверки."""
        self.journal += host.journal()
        return sum(text in line for line in self.journal)

    def wait(self, what, timeout: float = 12) -> None:
        end = time.monotonic() + timeout
        while not what():
            self.assertLess(time.monotonic(), end, self.said("") and self.journal[-5:])
            time.sleep(0.005)

    def refused(self, status: str, what, *args) -> None:
        with self.assertRaises(OsError) as error:
            what(*args)
        self.assertEqual(error.exception.status, E[status])

    def clean(self) -> None:
        """Чего с картой делать нельзя никогда."""
        self.assertEqual({name: self.card[name] for name in NEVER}, dict.fromkeys(NEVER, 0))
