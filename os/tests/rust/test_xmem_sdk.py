"""Клиент внешней памяти xmem из SDK на ядре-заменителе. Проверяем каждый вызов от Rust до ABI включительно."""
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "host"))

import host                                                                             # noqa: E402

INFO, ALLOC, FREE, READ, WRITE, MAP, PAGE, EVO, SPRAM = (host.ABI["XMEM_" + name] for name in ("INFO", "ALLOC", "FREE", "READ", "WRITE", "MAP", "PAGE", "EVO", "SPRAM"))
NUMBER = 0xDEADABCD
START = [(INFO, (0, 0, 0, 0), b"", 0), (ALLOC, (3, 0, 0, 0), b"", 0)]
END = [(FREE, (NUMBER, 0, 0, 0), b"", 0)]


class PagesTest(unittest.TestCase):
    def setUp(self):
        host.forget()
        self.ops, self.fail, self.short = [], {}, False
        self.memory = host.Service("xmem", "xmem", self.answer)
        self.addCleanup(self.memory.stop)
        self.pages = host.Module("pages", folder=HERE / "pages")
        self.addCleanup(self.pages.stop)
        self.client = host.Client("check")
        self.addCleanup(self.client.stop)
        self.link = self.client.open("test.pages")

    def answer(self, request, data):
        code = request.code
        self.ops.append((code, tuple(request.arg), data, request.out_size))
        if any(host.host().host_has_right(self.memory.pointer, request.token, right) != 0 for right in (b"evo", b"xmem.device")):
            return host.OS_E_DENIED, (), b""
        error = self.fail.get((code, request.arg[1]), self.fail.get(code))
        if error is not None:
            return error, (), b""
        if code == INFO:
            return 0, (14, 8, PAGE, 31), b""
        if code == ALLOC:
            return 0, (NUMBER, 32, request.arg[1] or EVO), b""
        if code == MAP:
            return 0, (3, 1, PAGE, 32), bytes([3, 0x40, 0xC1, 0xFF])
        if code == READ:
            offset = request.arg[1] * PAGE + request.arg[2] - (PAGE - 2)
            return 0, (), bytes((offset + i) & 255 for i in range(request.out_size - int(self.short)))
        return 0, (), b""

    def call(self, code, error=None, driver=0):
        self.ops.clear()
        try:
            self.client.call(self.link, code, driver)
        except host.OsError as why:
            self.assertEqual(why.status, error)
        else:
            self.assertIsNone(error)
        self.assertEqual(self.pages.faults(), 0)

    def test_partial_full_partial_and_drop(self):
        self.call(1)
        data = bytes(i & 255 for i in range(PAGE + 5))
        parts = [(0, PAGE - 2, data[:2]), (1, 0, data[2:-3]), (2, 0, data[-3:])]
        writes = [(WRITE, (NUMBER, page, skip, 0), part, 0) for page, skip, part in parts]
        reads = [(READ, (NUMBER, page, skip, 0), b"", len(part)) for page, skip, part in parts]
        self.assertEqual(self.ops, START + writes + reads + END)

    def test_bounds_checked_before_transfer(self):
        self.call(3)
        self.assertEqual(self.ops, START + END)

    def test_driver_and_map(self):
        for driver in (EVO, SPRAM):
            self.call(5, driver=driver)
            self.assertEqual(self.ops, [(INFO, (0, driver, 0, 0), b"", 0), (MAP, (0, driver, 0, 0), b"", 8),
                                        (ALLOC, (3, driver, 0, 0), b"", 0)] + END)

    def test_no_silent_fallback(self):
        self.fail[INFO, SPRAM] = host.OS_E_ABSENT
        self.call(5, host.OS_E_ABSENT, driver=SPRAM)
        self.assertEqual(self.ops, [(INFO, (0, SPRAM, 0, 0), b"", 0)])

    def test_free_only_once(self):
        self.call(2)
        self.assertEqual(self.ops, START + END)
        self.fail[FREE] = host.OS_E_BAD_HANDLE
        self.call(2, host.OS_E_BAD_HANDLE)
        self.assertEqual(self.ops, START + END)

    def test_lost_block_no_retry_or_free(self):
        for error in (host.OS_E_BAD_HANDLE, host.OS_E_RESTARTED):
            self.fail[READ] = error
            self.call(4, error)
            self.assertEqual(self.ops, START + [(READ, (NUMBER, 0, PAGE - 1, 0), b"", 1)])

    def test_short_read_stops_and_frees(self):
        self.short = True
        self.call(1, host.OS_E_IO)
        self.assertEqual([op[0] for op in self.ops], [INFO, ALLOC, WRITE, WRITE, WRITE, READ, FREE])

    def test_revocation_in_middle_of_write(self):
        self.fail[WRITE, 1] = host.OS_E_BAD_HANDLE
        self.call(1, host.OS_E_BAD_HANDLE)
        self.assertEqual([op[0] for op in self.ops], [INFO, ALLOC, WRITE, WRITE])

    def test_old_service_or_out_of_space(self):
        self.fail[ALLOC] = host.OS_E_NO_SPACE
        self.call(1, host.OS_E_NO_SPACE)
        self.assertEqual(self.ops, START)
        self.fail[INFO] = host.OS_E_NO_OPERATION
        self.call(1, host.OS_E_NO_OPERATION)
        self.assertEqual(self.ops, START[:1])


if __name__ == "__main__":
    unittest.main()
