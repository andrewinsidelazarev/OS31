"""Интеграция agent.rs, channel.rs и OS.SPG в эмуляторе Z80."""
import ctypes as ct
import random

from machine import EvoTest, Services, SD1, SD2

READ, WRITE = 0xDD, 0xDE
PAGE = 16 * 1024
OK, BAD, SESSION, PARAM, NO_DMA, ECHO, CLOSED = 0, 2, 3, 4, 0xD3, 0xD4, 0xD5


def write(f, page, data, session=None):
    if session is None:
        session = f.session
    return f.call("agent_ram_write", page, session, data, len(data))


def read(f, page, session=None):
    if session is None:
        session = f.session
    data = ct.create_string_buffer(PAGE)
    size = ct.c_uint32()
    result = f.call("agent_ram_read", page, session, data, ct.byref(size))
    return result, data.raw[:size.value]


class CacheTest(EvoTest):
    def setUp(self):
        self.first = self.os["RAM_POOL_FIRST"]
        self.last_page = self.os["RAM_POOL_LAST"]
        self.data = random.Random(12).randbytes(PAGE)

    def test_roundtrip(self):
        e, f = self.machine(SD1, SD2)
        self.assertEqual(f.call("agent_ram_ready"), 1)
        for page in [self.first, self.last_page]:
            before = len(f.sent)
            self.assertEqual(write(f, page, self.data), OK)
            self.assertEqual(read(f, page), (OK, self.data))
            self.assertEqual(e.page(page), self.data)
            orders = [(code, body[1:]) for code, body in f.sent[before:] if code in (READ, WRITE)]
            self.assertEqual(orders, [(c, bytes([0xFE, page, 0, 0, 0xA7, 32])) for c in (WRITE, READ)])
        for disk in e.disk.values():
            self.assertEqual((disk.reads, disk.writes), ([], []))
        self.assertEqual(e.sd_dma, [])
        self.assertEqual(f.store(SD2, 600, bytes(PAGE)), OK)
        self.assertEqual(read(f, self.first), (OK, self.data))
        self.assertEqual(f.read(SD2, 600, 1), (OK, bytes(512)))

    def test_only_exact_commands(self):
        _, f = self.machine()
        before = len(f.sent)
        for page in [2, 5, 0xE8, self.first - 1]:
            self.assertEqual(write(f, page, self.data), PARAM)
            self.assertEqual(read(f, page), (PARAM, b""))
        for size in (0, 1, PAGE - 1, PAGE + 1):
            self.assertEqual(write(f, self.first, bytes(size)), PARAM)
        for number in (0, f.session + 1):
            self.assertEqual(read(f, self.first, number), (SESSION, b""))
            self.assertEqual(write(f, self.first, self.data, number), SESSION)
        for code in (READ, WRITE):
            self.assertEqual(f.order(code), (PARAM, b""))
        self.assertEqual(len(f.sent), before)

    def test_version_dma_and_caps(self):
        _, f = self.machine()
        for version, caps, status in ((9, 1, CLOSED), (10, 0, NO_DMA), (10, 3, CLOSED), (10, 1, OK), (11, 5, OK)):
            old = f.session
            f.deliver(0x47, bytes([1, 0, version, 0, caps]))
            self.assertEqual(f.call("agent_ram_ready"), status == OK)
            self.assertEqual(read(f, self.first, old), (SESSION, b""))
            if status:
                self.assertEqual(read(f, self.first), (status, b""))
                self.assertEqual(write(f, self.first, self.data), status)
        f.deliver(0x47, bytes([2, 0, 10, 0, 1]))
        self.assertFalse(f.call("agent_ram_ready"))
        self.assertEqual(read(f, self.first), (SESSION, b""))

    def test_wrong_address_or_echo(self):
        e, f = self.machine()
        p = self.first
        before = e.page(p), e.page(p + 1)
        f.mangle_out = lambda code, body: body[:2] + bytes([p + 1]) + body[3:] if code == WRITE else body
        self.assertEqual(write(f, p, self.data), ECHO)
        f.mangle_out = None
        self.assertEqual((e.page(p), e.page(p + 1)), before)
        send = f.wire.send
        f.wire.send = lambda b: send(b[:PAGE-1] + bytes([b[PAGE-1] ^ 1]) + b[PAGE:])
        self.assertEqual(write(f, p, self.data), ECHO)
        self.assertEqual(f.channel()["bad_blocks"], 3)
        f.wire.send = send
        self.assertEqual(read(f, p), (OK, before[0]))
        self.assertEqual(write(f, p, self.data), OK)
        self.assertEqual(read(f, p), (OK, self.data))

    def test_stale_data(self):
        _, f = self.machine()
        p = self.first
        self.assertEqual(write(f, p, self.data), OK)
        before = f.stats()["stale"]
        def stale(code, body):
            if code == 0x4B:
                f.dll.bench_deliver(code, b"\0" + body[1:], len(body))
                f.dll.bench_deliver(code, body[:1] + bytes([p ^ 1]) + body[2:], len(body))
                f.dll.bench_deliver(code, body[:4] + b"\0" + body[5:], len(body))
                f.dll.bench_deliver(code, body[:-1], len(body) - 1)
                f.dll.bench_deliver(code, body + b"\0", len(body) + 1)
            return body
        f.mangle = stale
        self.assertEqual(read(f, p), (OK, self.data))
        self.assertEqual(f.stats()["stale"] - before, 5)
        def done_only(code, body):
            if code == 0x4B:
                f.dll.bench_deliver(0x4C, body[:1] + b"\0", 2)
                return None
            return body
        f.mangle = done_only
        self.assertEqual(read(f, p), (BAD, b""))

    def test_missing_confirmation_and_bad_done(self):
        e, f = self.machine()
        p = self.first
        old = e.page(p)
        f.drop_next = 1
        def fake():
            f.on_wait = None
            number = f.sent[-1][1][0]
            f.deliver(0x4B, bytes([number, p, 0, 0, 0xA7]) + self.data)
            f.deliver(0x4C, bytes([number, 0]))
        f.on_wait = fake
        self.assertEqual(write(f, p, self.data), BAD)
        self.assertEqual(e.page(p), old)
        f.mangle = lambda code, body: body + b"\1" if code == 0x4C else body
        self.assertEqual(write(f, p, self.data), BAD)
        f.mangle = None
        self.assertEqual(read(f, p), (OK, self.data))

    def test_session_change(self):
        _, f = self.machine()
        self.assertEqual(write(f, self.first, self.data), OK)
        def change(code, body):
            if code == 0x4B:
                f.dll.bench_deliver(code, body, len(body))
                f.dll.bench_deliver(0x47, bytes([1, 0, 10, 0, 1]), 5)
                return None
            return body
        f.mangle = change
        self.assertEqual(read(f, self.first), (SESSION, b""))

    def test_cache_closed_on_real_reconnect(self):
        e, f = self.machine()
        self.assertEqual(f.order(0xD7, bytes([self.first, 0, 0, 13])), (OK, b""))
        self.assertFalse(f.call("agent_ram_ready"))
        g = Services(e, boot=0x33)
        e.connect(g)
        self.meet(e, g, 3)
        self.assertEqual([body[4] for code, body in g.got if code == 0x47], [3])
        self.assertFalse(g.call("agent_ram_ready"))
        self.assertEqual(read(g, self.first), (CLOSED, b""))
        self.assertEqual(write(g, self.first, self.data), CLOSED)
        self.assertEqual(e.page(self.first)[0], 13)

    def test_retry_after_lost_done(self):
        e, f = self.machine()
        def drop_once(code, body):
            if code == 0x4C:
                f.mangle = None
                return None
            return body
        f.mangle = drop_once
        self.assertEqual(write(f, self.first, self.data), OK)
        self.assertEqual(f.stats()["repeats"], 1)
        self.assertEqual(e.page(self.first), self.data)
        self.assertEqual(read(f, self.first), (OK, self.data))

    def test_launch(self):
        for command in [0xD5, 0xD7, 0xD8, 0xD9, 0xDA]:
            with self.subTest(command=command):
                e, f = self.machine()
                seen = []
                def observe():
                    seen.append(f.call("agent_ram_ready"))
                    f.on_wait = None
                f.on_wait = observe
                self.assertEqual(f.order(command, b"\0\0"), (CLOSED, b""))
                self.assertEqual(seen, [0])
                self.assertFalse(f.call("agent_ram_ready"))
                self.assertEqual(write(f, self.first, self.data), CLOSED)
                self.restart(e, f)
                self.assertTrue(f.call("agent_ram_ready"))
