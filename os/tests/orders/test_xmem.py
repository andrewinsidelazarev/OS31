"""Настоящие службы xmem и evo. Только evo.spi и компьютер за ним заменены стендом orders."""
import struct
import unittest

import test_orders as wire
import host

X = {name[5:]: value for name, value in host.ABI.items() if name.startswith("XMEM_")}
EVO, PAGE = X["EVO"], X["PAGE"]
FIRST, COUNT = 0x40, 64


class EvoMemoryTest(unittest.TestCase):
    def setUp(self):
        host.forget()
        self.evo = wire.Evo()
        self.addCleanup(self.evo.stop)
        self.driver = self.module("evo")
        self.memory = self.module("xmem")
        self.app, self.pool = self.client("reader", "xmem")
        self.disk, self.line = self.client("disk", "evo", host.SERVICE, "evo")

    def module(self, name):
        module = host.Module(name)
        self.addCleanup(module.stop)
        return module

    def client(self, name, interface, kind=host.PROGRAM, rights=""):
        client = host.Client(name, kind, rights, may_open=interface)
        self.addCleanup(client.stop)
        return client, client.open(interface)

    def tearDown(self):
        self.assertEqual((self.driver.faults(), self.memory.faults()), (0, 0))

    def call(self, operation, *args, **kw):
        return self.app.call(self.pool, X[operation], *args, **kw)

    def refused(self, status, function, *args, **kw):
        with self.assertRaises(host.OsError) as caught:
            function(*args, **kw)
        self.assertEqual(caught.exception.status, status)

    def session(self):
        return self.disk.call(self.line, wire.A["STATE"])[0][0]

    def check_map(self, session, used=0):
        total = COUNT if session else 0
        info = [total, total - used, PAGE, session]
        self.assertEqual(self.call("INFO", 0, EVO)[0], info)
        ret, layout = self.call("MAP", 0, EVO, room=256)
        self.assertEqual(ret, info)
        self.assertEqual(len(layout), 256)
        available = {i for i, status in enumerate(layout) if status & X["AVAILABLE"]}
        taken = {i for i, status in enumerate(layout) if status & X["TAKEN"]}
        self.assertEqual(available, set(range(FIRST, FIRST + COUNT)) if session else set())
        self.assertEqual(len(taken), used)
        self.assertTrue(taken <= available)
        self.assertEqual({v & X["ROLE"] for v in layout[FIRST:FIRST + COUNT]}, {5})
        return taken

    def start(self):
        self.assertEqual(self.evo.hello(10), 0)
        epoch = self.session()
        self.assertNotEqual(epoch, 0)
        ret, _ = self.call("ALLOC", 1, EVO)
        self.assertEqual(ret[1:3], [epoch, EVO])
        return ret[0], epoch

    def test_map_across_hello(self):
        self.check_map(0)
        self.assertEqual(self.evo.hello(9), 0)
        self.assertNotEqual(self.session(), 0)
        self.check_map(0)
        self.refused(host.OS_E_NO_MEDIA, self.call, "ALLOC", 1, EVO)
        block, epoch = self.start()
        self.check_map(epoch, 1)
        self.evo.hello(10)
        self.assertNotEqual(self.session(), epoch)
        self.refused(host.OS_E_BAD_HANDLE, self.call, "READ", block, 0, 0, room=1)
        self.check_map(self.session())
        old = self.call("ALLOC", 1, EVO)[0][0]
        self.evo.hello(9)
        self.refused(host.OS_E_BAD_HANDLE, self.call, "FREE", old)
        self.check_map(0)

    def test_dma_and_closed_flag(self):
        for caps in (0, 3):  # нет DMA или есть DMA, но агент закрыл доступ к памяти
            self.evo.say(wire.HELLO, bytes([1, 0, 10, wire.SD, caps]), 0x81)
            self.assertEqual(self.evo.hear(), (0xC7, b"\0"))
            self.assertNotEqual(self.session(), 0)
            self.check_map(0)
            self.refused(host.OS_E_NO_MEDIA, self.call, "ALLOC", 1, EVO)

    def test_only_memory_service_can_call_driver(self):
        _, epoch = self.start()
        # Отдельно проверяем вид клиента, имя и право. Право evo само по себе страниц не открывает.
        for kind, name, rights in ((host.PROGRAM, "app", ""), (host.PROGRAM, "xmem", "xmem.device"),
                                   (host.SERVICE, "xmem", ""), (host.SERVICE, "other", "xmem.device"), (host.SERVICE, "disk", "evo")):
            client, link = self.client(name, "evo", kind, rights)
            for op in ("INFO", "MAP", "READ", "WRITE"):
                self.refused(host.OS_E_DENIED, client.call, link, X["DEVICE_" + op], FIRST, epoch)
        for command in ("ORDER_RAM_READ", "ORDER_RAM_WRITE"):
            self.refused(host.OS_E_BAD_VALUE, self.disk.call, self.line, wire.A["ORDER"], wire.A[command], epoch,
                         data=struct.pack("<BIB", 0xFE, 0xA7000000 | FIRST, 32))
        self.assertIsNone(self.evo.hear(0.1))

    def test_write_and_read_through_dma(self):
        block, epoch = self.start()
        page, = self.check_map(epoch, 1)
        address = 0xA7000000 | page
        body = struct.pack("<BIB", 0xFE, address, PAGE // 512)
        data = bytes(37) + b"xmem" + bytes(PAGE - 41)
        write = wire.Later(self.call, "WRITE", block, 0, 37, data=b"xmem")
        code, number, order = self.evo.order()
        self.assertEqual((code, order), (wire.A["ORDER_RAM_WRITE"], body))
        ask = bytes([number]) + order
        self.assertEqual(self.evo.turn(ask, 0x40) & 0x7E, 2)
        self.assertEqual(self.evo.block, data + bytes(4))
        self.assertEqual(self.evo.turn(ask[:-1] + b"\0", 0x40, echo=data) & 0x7E, 0x20)
        self.evo.done(number)
        write.result()
        for back in (data, data[:-1] + b"!"):
            read = wire.Later(self.call, "READ", block, 0, 36, room=6)
            code, number, order = self.evo.order()
            self.assertEqual((code, order), (wire.A["ORDER_RAM_READ"], body))
            wire.OrdersTest.sectors(self, number, address, back, b"")
            if back == data:
                self.assertEqual(read.result()[1], b"\0xmem\0")
            else:
                self.refused(host.OS_E_IO, read.result)
        self.call("FREE", block)
        self.check_map(epoch)

    def test_loader_closes_memory_even_if_order_fails(self):
        block, epoch = self.start()
        call = wire.Later(self.disk.call, self.line, wire.A["ORDER"], wire.A["ORDER_PUT"], epoch, data=bytes(12))
        code, number, _ = self.evo.order()
        self.assertEqual(code, wire.A["ORDER_PUT"])
        self.evo.done(number, wire.A["E_ORDER"])
        self.refused(host.OS_E_IO, call.result)
        self.assertEqual(self.session(), epoch)
        self.refused(host.OS_E_BAD_HANDLE, self.call, "READ", block, 0, 0, room=1)
        self.check_map(0)
        self.evo.hello(10)
        self.check_map(self.session())

    def test_xmem_restart(self):
        block, epoch = self.start()
        self.memory.stop(restart=True)
        self.memory = self.module("xmem")
        self.refused(host.OS_E_RESTARTED, self.call, "READ", block, 0, 0, room=1)
        self.refused(host.OS_E_BAD_HANDLE, self.call, "READ", block, 0, 0, room=1)
        self.check_map(epoch)

    def test_evo_restart(self):
        block, _ = self.start()
        self.driver.stop(restart=True)
        with self.evo.lock:
            self.evo.waiting = None  # прежний SPI_WAIT отменён ядром
        self.driver = self.module("evo")
        self.evo.hello(10)
        self.refused(host.OS_E_RESTARTED, self.call, "READ", block, 0, 0, room=1)
        self.refused(host.OS_E_BAD_HANDLE, self.call, "READ", block, 0, 0, room=1)
        self.refused(host.OS_E_RESTARTED, self.session)
        self.check_map(self.session())


if __name__ == "__main__":
    unittest.main()
