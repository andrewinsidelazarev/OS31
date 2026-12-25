"""Сторож драйвера hci (modules/hci/guard.hpp): что он пропускает к контроллеру Bluetooth, а что нет.

Контроллер верит хозяину на слово, поэтому пропущенная ошибка службы остановила бы ядро."""
import ctypes as ct
import random
import struct
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "host")]

import host                                                                             # noqa: E402

E = {name[5:]: value for name, value in host.ABI.items() if name.startswith("OS_E_")}
OK, COMMAND, DATA, VOICE, EVENT = 0, 1, 2, 3, 4


def command(code: int, body: bytes = b"") -> bytes:
    return struct.pack("<BHB", COMMAND, code, len(body)) + body


def event(code: int, body: bytes) -> bytes:
    return bytes((EVENT, code, len(body))) + body


def data(handle: int, size: int, flags: int = 0) -> bytes:
    return struct.pack("<BHH", DATA, handle | flags << 12, size) + bytes(size)


def complete(code: int, body: bytes = b"\0", credits: int = 1) -> bytes:
    return event(0x0E, struct.pack("<BH", credits, code) + body)


def joined(handle: int, le: bool = False, status: int = 0, kind: int = 1) -> bytes:
    if le:
        return event(0x3E, struct.pack("<BBH", 1, status, handle) + bytes(15))
    return event(0x03, struct.pack("<BH", status, handle) + bytes(6) + bytes((kind, 0)))


def gone(handle: int, status: int = 0) -> bytes:
    return event(0x05, struct.pack("<BHB", status, handle, 0x13))


def sent(*pairs: tuple[int, int]) -> bytes:
    return event(0x13, bytes((len(pairs),)) + b"".join(struct.pack("<HH", *p) for p in pairs))


class GuardTest(unittest.TestCase):
    def setUp(self) -> None:
        self.library = ct.CDLL(str(host.compile_dll("guard", [HERE / "guard_test.cpp"], [host.MODULES / "hci", host.MODULES.parent / "abi"], [], False)))
        self.library.guard_new.restype = ct.c_void_p
        self.guard = ct.c_void_p(self.library.guard_new())
        self.addCleanup(self.library.guard_delete, self.guard)

    def seen(self, message: bytes) -> None:
        self.library.guard_seen(self.guard, message, len(message))

    def allow(self, message: bytes) -> int:
        return self.library.guard_allow(self.guard, message, len(message))

    def rooms(self) -> None:
        """Контроллер назвал своё место: Classic — 3 пакета по 1021, LE — 2 по 251."""
        self.seen(complete(0x1005, struct.pack("<BHBHH", 0, 1021, 60, 3, 0)))
        self.seen(complete(0x2002, struct.pack("<BHB", 0, 251, 2)))

    def test_one_command_at_a_time(self) -> None:
        self.assertEqual(self.allow(command(0x1001)), OK)                               # только что включённый готов к одному
        self.assertEqual(self.allow(command(0x1001)), E["BUSY"])
        self.seen(complete(0x1001))
        self.assertEqual(self.allow(command(0x0406, bytes(3))), OK)
        self.seen(event(0x0F, struct.pack("<BBH", 0, 0, 0x0406)))                       # Command Status: приказ принят, но следующий пока нельзя
        self.assertEqual(self.allow(command(0x1001)), E["BUSY"])
        self.seen(event(0x0F, struct.pack("<BBH", 0, 1, 0)))
        self.assertEqual(self.allow(command(0x1001)), OK)

    def test_command_shape(self) -> None:
        for bad in (b"\x01", b"\x01\x01", b"\x01\x01\x10", command(0x1001) + b"x", command(0x1001, b"abc")[:-1], bytes(2000)):
            self.assertIn(self.allow(bad), (E["BAD_VALUE"], E["DENIED"]), bad[:8])
        self.assertEqual(self.allow(command(0x1001)), OK)                               # отказы не заняли место

    def test_forbidden(self) -> None:
        for code in (0, 0x0C03, 0x0C31, 0x0C33, 0x0C35, 0xFC01, 0xFFFF, 0x1803, 0x201D, 0x201E, 0x201F, 0x2034):
            self.assertEqual(self.allow(command(code)), E["DENIED"], hex(code))
        for message in (bytes((VOICE, 1, 0, 0)), event(0x0E, bytes(4)), bytes(8), bytes((5, 0, 0, 0, 0))):
            self.assertEqual(self.allow(message), E["DENIED"], message)

    def test_data_needs_connection(self) -> None:
        self.assertEqual(self.allow(data(0x801, 4)), E["NOT_FOUND"])
        self.seen(joined(0x801))
        self.assertEqual(self.allow(data(0x801, 4)), E["BAD_VALUE"])                    # место ещё не названо
        self.rooms()
        self.assertEqual(self.allow(data(0x801, 4)), OK)
        self.assertEqual(self.allow(data(0x801, 4, flags=2)), OK)
        self.assertEqual(self.allow(data(0x801, 4, flags=4)), E["DENIED"])              # рассылка
        self.assertEqual(self.allow(data(0x802, 4)), E["NOT_FOUND"])
        self.seen(gone(0x801, status=12))                                               # разъединить не вышло: соединение живо
        self.assertEqual(self.allow(data(0x801, 4)), OK)
        self.seen(gone(0x801))
        self.assertEqual(self.allow(data(0x801, 4)), E["NOT_FOUND"])

    def test_failed_and_voice_connections(self) -> None:
        self.rooms()
        for message in (joined(0x801, status=4), joined(1, le=True, status=0x3E), joined(0x811, kind=0), joined(0x811, kind=2)):
            self.seen(message)
        for handle in (0x801, 1, 0x811):
            self.assertEqual(self.allow(data(handle, 4)), E["NOT_FOUND"])

    def test_room(self) -> None:
        self.rooms()
        self.seen(joined(0x801)); self.seen(joined(0x802)); self.seen(joined(1, le=True))
        self.assertEqual(self.allow(data(0x801, 1022)), E["BAD_VALUE"])
        self.assertEqual(self.allow(data(1, 252)), E["BAD_VALUE"])
        self.assertEqual([self.allow(data(h, 1021)) for h in (0x801, 0x801, 0x802, 0x802)], [OK, OK, OK, E["BUSY"]])
        self.assertEqual([self.allow(data(1, 251)) for _ in range(3)], [OK, OK, E["BUSY"]])  # у LE место своё
        self.seen(sent((0x801, 1), (1, 1)))
        self.assertEqual([self.allow(data(h, 8)) for h in (0x802, 0x802, 1, 1)], [OK, E["BUSY"], OK, E["BUSY"]])
        self.seen(gone(0x802))                                                          # вместе с соединением ушли и его два пакета
        self.assertEqual([self.allow(data(0x801, 8)) for _ in range(3)], [OK, OK, E["BUSY"]])

    def test_too_many_completed(self) -> None:
        """Лишние «ушло» не делают места больше, чем есть."""
        self.rooms()
        self.seen(joined(0x801)); self.seen(joined(0x802))
        self.assertEqual(self.allow(data(0x801, 8)), OK)
        self.seen(sent((0x801, 50), (0x802, 9), (0x900, 3)))
        self.assertEqual([self.allow(data(0x802, 8)) for _ in range(4)], [OK, OK, OK, E["BUSY"]])

    def test_advertisements(self) -> None:
        spare = lambda m: self.library.guard_advertisement(m, len(m))                   # noqa: E731
        for m in (event(0x3E, bytes((2, 1)) + bytes(10)), event(0x3E, bytes((0x0D, 1)) + bytes(30)), event(0x02, bytes(15)), event(0x22, bytes(15)), event(0x2F, bytes(255))):
            self.assertEqual(spare(m), 1)
        for m in (joined(1, le=True), joined(0x801), complete(0x1001), gone(1), sent((1, 1)), data(1, 20), b"\x04\x3e"):
            self.assertEqual(spare(m), 0)

    def test_garbage(self) -> None:
        """Обрезанные и случайные сообщения контроллера: сторож не читает за концом и не сбивается со счёта."""
        chance = random.Random(5)
        self.rooms()
        self.seen(joined(0x801))
        whole = [joined(0x802), joined(2, le=True), sent((0x801, 1), (2, 1)), gone(0x803), complete(0x1001), event(0x0F, bytes(4))]
        for message in whole:
            for length in range(len(message)):
                self.seen(message[:length])
        for _ in range(20000):
            self.seen(bytes((EVENT, chance.choice((3, 5, 0x0E, 0x0F, 0x13, 0x3E)), chance.randrange(12))) + chance.randbytes(chance.randrange(14)))
            self.allow(chance.randbytes(chance.randrange(1, 30)))


if __name__ == "__main__":
    unittest.main()
