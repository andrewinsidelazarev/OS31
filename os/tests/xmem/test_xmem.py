"""Настоящая служба xmem на ядре ПК. Подменены только драйверы памяти."""
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "host"))

import host                                                                             # noqa: E402

X = {name[5:]: value for name, value in host.ABI.items() if name.startswith("XMEM_")}
EVO, SPRAM, PAGE = X["EVO"], X["SPRAM"], X["PAGE"]
INFO, ALLOC, FREE, READ, WRITE, MAP = (X[name] for name in ("INFO", "ALLOC", "FREE", "READ", "WRITE", "MAP"))


class Device(host.Service):
    """Физические страницы с мусором от прошлого хозяина. Проверяем размер обмена и номер сеанса."""

    def __init__(self, driver, name, size, allowed, session):
        self.driver, self.session, self.allowed = driver, session, set(allowed)
        self.roles = bytes(i & X["ROLE"] for i in range(size))
        self.raw = [bytearray([0xA5]) * PAGE for _ in range(size)]
        self.invalid, self.written, self.read = [], [], []
        self.stall = None
        super().__init__(name, name, self.answer)

    def layout(self):
        return bytes(role | (X["AVAILABLE"] if self.session and i in self.allowed else 0) for i, role in enumerate(self.roles))

    def answer(self, request, data):
        code, (page, session, _, _), room = request.code, request.arg, request.out_size
        if code == self.stall:
            return None

        def right(word):
            return host.host().host_has_right(self.pointer, request.token, word)

        if request.kind != host.SERVICE or right(b"xmem.device") != 1 or right(b"evo") != 0:
            self.invalid.append(("rights", request.kind, code))
            return host.OS_E_DENIED, (), b""
        if code == X["DEVICE_INFO"]:
            return 0, (len(self.raw), PAGE, self.driver, self.session), b""
        if code == X["DEVICE_MAP"] and page == self.session and room >= len(self.raw):
            return 0, (), self.layout()
        if session and session == self.session and page in self.allowed:
            if code == X["DEVICE_READ"] and room == PAGE and not data:
                self.read.append(page)
                return 0, (), bytes(self.raw[page])
            if code == X["DEVICE_WRITE"] and len(data) == PAGE and not room:
                self.written.append(page)
                self.raw[page][:] = data
                return 0, (), b""
        self.invalid.append((code, tuple(request.arg), room, len(data)))
        return host.OS_E_BAD_VALUE, (), b""


class XmemTest(unittest.TestCase):
    def setUp(self):
        host.forget()
        # У Evo доступны 64 из 256, с разрывами. У второго драйвера другая карта и независимый сеанс.
        self.evo = Device(EVO, "evo", 256, range(3, 256, 4), 71)
        self.addCleanup(self.evo.stop)
        self.spram = Device(SPRAM, "xmem.spram", 32, range(32), 83)
        self.addCleanup(self.spram.stop)
        self.memory = host.Module("xmem")
        self.addCleanup(self.memory.stop)
        self.app = self.program("app")

    def tearDown(self):
        self.assertEqual(self.memory.faults(), 0)
        self.assertEqual(self.evo.invalid + self.spram.invalid, [])

    def program(self, name):
        client = host.Client(name, host.PROGRAM, rights="", may_open="xmem")
        self.addCleanup(client.stop)
        return client, client.open("xmem")

    def call(self, code, *args, who=None, **kw):
        client, link = who or self.app
        return client.call(link, code, *args, **kw)

    def refused(self, error, code, *args, **kw):
        with self.assertRaises(host.OsError) as failure:
            self.call(code, *args, **kw)
        self.assertEqual(failure.exception.status, error)

    def alloc(self, count=1, driver=EVO, who=None):
        ret, _ = self.call(ALLOC, count, driver, who=who)
        device = self.evo if driver == EVO else self.spram
        self.assertEqual(ret[1:3], [device.session, driver])
        return ret[0]

    def test_driver_boundary(self):
        # Приложение объявило только xmem. Физические команды не проходят и через саму службу.
        for name in ("evo", "xmem.spram"):
            with self.assertRaises(host.OsError) as failure:
                self.app[0].open(name)
            self.assertEqual(failure.exception.status, host.OS_E_DENIED)
        for op in ("DEVICE_INFO", "DEVICE_MAP", "DEVICE_READ", "DEVICE_WRITE"):
            self.refused(host.OS_E_NO_OPERATION, X[op])
        self.assertEqual(self.call(INFO, 0, EVO)[0], [64, 64, PAGE, 71])

    def test_sdk_round_trip(self):
        wrapper = host.Module("pages", folder=HERE.parent / "rust" / "pages")
        self.addCleanup(wrapper.stop)
        check = host.Client("check", may_open="test.pages")
        self.addCleanup(check.stop)
        link = check.open("test.pages")
        for driver, device in ((EVO, self.evo), (SPRAM, self.spram)):
            before = self.call(INFO, 0, driver)[0]
            check.call(link, 6, driver)
            self.assertEqual(self.call(INFO, 0, driver)[0], before)
            self.assertEqual(len(set(device.written)), 2)
        self.assertEqual(wrapper.faults(), 0)

    def test_only_allowed_pages(self):
        clients = [self.app, *(self.program(f"user{i}") for i in range(3))]
        for i, client in enumerate(clients):
            block = self.alloc(16, who=client)
            for page in range(16):
                self.call(WRITE, block, page, 0, data=bytes([i * 16 + page]) * PAGE, who=client)
        ret, layout = self.call(MAP, 0, EVO, room=256)
        self.assertEqual(ret, [64, 0, PAGE, 71])
        expected = bytes(role | (X["TAKEN"] if role & X["AVAILABLE"] else 0) for role in self.evo.layout())
        self.assertEqual(layout, expected)
        self.assertEqual(set(self.evo.written), self.evo.allowed)
        self.assertEqual({self.evo.raw[p][0] for p in self.evo.allowed}, set(range(64)))

    def test_quota_across_connections(self):
        client = self.app[0]
        second = client, client.open("xmem")
        self.refused(host.OS_E_NO_SPACE, ALLOC, 17, EVO)
        self.alloc(10)
        self.alloc(6, who=second)
        self.refused(host.OS_E_NO_SPACE, ALLOC, 1, EVO, who=second)
        self.assertEqual(self.call(INFO, 0, EVO)[0], [64, 48, PAGE, 71])
        self.alloc(16, who=self.program("other"))

    def test_quota_for_uneven_pool(self):
        self.spram.allowed.remove(31)
        self.spram.session += 1
        self.assertEqual(self.call(INFO, 0, SPRAM)[0], [31, 31, PAGE, 84])
        self.alloc(7, driver=SPRAM)
        self.refused(host.OS_E_NO_SPACE, ALLOC, 1, SPRAM)

    def test_ownership_per_connection(self):
        block = self.alloc()
        self.call(WRITE, block, 0, 0, data=b"only here")
        client = self.app[0]
        for other in ((client, client.open("xmem")), self.program("guest")):
            self.refused(host.OS_E_BAD_HANDLE, READ, block, 0, 0, room=9, who=other)
            self.refused(host.OS_E_BAD_HANDLE, WRITE, block, 0, 0, data=b"x", who=other)
            self.refused(host.OS_E_BAD_HANDLE, FREE, block, who=other)
        self.assertEqual(self.call(READ, block, 0, 0, room=9)[1], b"only here")

    def test_gone_preserves_other_connection(self):
        client = self.app[0]
        second = client, client.open("xmem")
        first = self.alloc(2)
        self.call(WRITE, first, 1, 0, data=b"keep")
        self.alloc(14, who=second)
        client.close(second[1])
        self.assertEqual(self.call(INFO, 0, EVO)[0], [64, 62, PAGE, 71])
        self.assertEqual(self.call(READ, first, 1, 0, room=4)[1], b"keep")

    def recycled(self, close):
        block = self.alloc(16)
        # Все страницы заняты. После возврата новый клиент получает именно те же физические страницы.
        for i in range(3):
            self.alloc(16, who=self.program(f"busy{i}"))
        for page in range(16):
            self.call(WRITE, block, page, 0, data=b"old data")
        if close:
            self.app[0].close(self.app[1])
            self.app = self.program("new")
        else:
            self.call(FREE, block)
        self.assertEqual(self.call(INFO, 0, EVO)[0], [64, 16, PAGE, 71])
        new = self.alloc(16)
        self.refused(host.OS_E_BAD_HANDLE, READ, block, 0, 0, room=1)
        self.refused(host.OS_E_BAD_HANDLE, FREE, block)
        for page in range(16):
            self.assertEqual(self.call(READ, new, page, 0, room=PAGE)[1], bytes(PAGE))

    def test_stalled_evo_does_not_block_another_driver(self):
        block = self.alloc()
        self.evo.stall = X["DEVICE_WRITE"]
        self.refused(host.ABI["OS_E_TIMEOUT"], WRITE, block, 0, 0, data=bytes(PAGE), timeout=5000)
        # Тайм-аут клиента сам по себе не освободил бы зависшую службу.
        self.assertEqual(self.call(INFO, 0, SPRAM, timeout=1500)[0], [32, 32, PAGE, 83])
        self.call(FREE, block, timeout=1500)

    def test_return_on_free(self):
        self.recycled(False)

    def test_return_on_gone(self):
        self.recycled(True)

    def test_partial_write_zero_and_preserve(self):
        block = self.alloc(2)
        self.call(WRITE, block, 1, 23, data=b"abc")
        self.assertEqual(self.call(READ, block, 1, 0, room=PAGE)[1], bytes(23) + b"abc" + bytes(PAGE - 26))
        self.call(WRITE, block, 1, 24, data=b"!")
        self.call(WRITE, block, 1, PAGE - 1, data=b".")
        self.assertEqual(self.call(READ, block, 1, 0, room=PAGE)[1], bytes(23) + b"a!c" + bytes(PAGE - 27) + b".")
        self.assertEqual(self.call(READ, block, 0, 0, room=PAGE)[1], bytes(PAGE))

    def test_bounds_checked_before_io(self):
        self.refused(host.OS_E_BAD_VALUE, ALLOC, 0, EVO)
        self.refused(host.OS_E_BAD_VALUE, ALLOC, 0xFFFFFFFF, EVO)
        self.refused(host.OS_E_TOO_BIG, MAP, 0, EVO, room=255)
        block = self.alloc()
        before = len(self.evo.read), len(self.evo.written)
        for page, offset, size in ((1, 0, 1), (0, PAGE - 1, 2), (0, 0xFFFFFFFF, 2), (0, 0, PAGE + 1)):
            self.refused(host.OS_E_BAD_VALUE, READ, block, page, offset, room=size)
            self.refused(host.OS_E_BAD_VALUE, WRITE, block, page, offset, data=bytes(size))
        self.assertEqual((len(self.evo.read), len(self.evo.written)), before)

    def test_corruption_outside_requested_range(self):
        block = self.alloc()
        self.call(WRITE, block, 0, 0, data=bytes(range(256)) * (PAGE // 256))
        self.evo.raw[self.evo.written[-1]][-1] ^= 1
        self.refused(host.OS_E_IO, READ, block, 0, 0, room=1)
        writes = len(self.evo.written)
        self.refused(host.OS_E_IO, WRITE, block, 0, 0, data=b"x")
        self.assertEqual(len(self.evo.written), writes)

    def test_new_session_revokes_only_that_device(self):
        old = self.alloc()
        other = self.alloc(driver=SPRAM)
        self.call(WRITE, old, 0, 0, data=b"old")
        self.call(WRITE, other, 0, 0, data=b"new")
        self.evo.session += 1
        self.refused(host.OS_E_BAD_HANDLE, READ, old, 0, 0, room=3)
        new = self.alloc()
        self.refused(host.OS_E_BAD_HANDLE, WRITE, old, 0, 0, data=b"!")
        self.refused(host.OS_E_BAD_HANDLE, FREE, old)
        self.assertEqual(self.call(READ, new, 0, 0, room=3)[1], bytes(3))
        self.assertEqual(self.call(READ, other, 0, 0, room=3)[1], b"new")

    def test_free_first_after_session_change(self):
        old = self.alloc()
        self.evo.session += 1
        self.refused(host.OS_E_BAD_HANDLE, FREE, old)

    def test_offline_map_and_auto_selection(self):
        old = self.alloc(driver=EVO)
        self.evo.session = 0
        ret, layout = self.call(MAP, 0, EVO, room=256)
        self.assertEqual(ret, [0, 0, PAGE, 0])
        self.assertEqual(layout, self.evo.roles)
        self.refused(host.OS_E_BAD_HANDLE, READ, old, 0, 0, room=1)
        self.assertEqual(self.call(INFO, 0, X["AUTO"])[0], [32, 32, PAGE, 83])
        ret, _ = self.call(ALLOC, 2, X["AUTO"])
        self.assertEqual(ret[1:3], [83, SPRAM])
        self.call(WRITE, ret[0], 1, 7, data=b"fallback")
        self.assertEqual(self.call(READ, ret[0], 1, 7, room=8)[1], b"fallback")
        self.assertEqual(self.evo.written, [])
        self.assertTrue(self.spram.written)
        self.evo.session = 99
        ret, layout = self.call(MAP, 0, EVO, room=256)
        self.assertEqual(ret, [64, 64, PAGE, 99])
        self.assertEqual(layout, self.evo.layout())


if __name__ == "__main__":
    unittest.main()
