"""Страничный кэш агента. Запуск из evo/tests: python -m unittest test_ram."""
import random
import struct

from test_os_z80 import CALL, FETCH, PAGE, PUT, RUN_WC, SD1, SD2, START, OsEsp, OsTest, put_bytes

RAM_READ, RAM_WRITE = 0xDD, 0xDE
MARKER, TAG = 0xFE, 0xA7000000
BLOCKS = PAGE // 512


def request(page):
    return struct.pack("<BIB", MARKER, TAG | page, BLOCKS)


class RamTest(OsTest):
    def setUp(self):
        self.first, self.last_page = self.os["RAM_POOL_FIRST"], self.os["RAM_POOL_LAST"]

    def write_page(self, e, page, data, seq=3):
        e.app.wdata, e.app.store_sd = data, (seq, MARKER, TAG | page, BLOCKS)
        try:
            return e.order(RAM_WRITE, request(page), seq=seq)
        finally:
            e.app.store_sd = None

    def read_page(self, e, page, seq=4):
        # Обычный e.order трактует BLK_DATA как ответ диска, здесь ожидаем ровно страницу.
        e.app.done.clear()
        e.app.blocks.clear()
        e.send(RAM_READ, bytes([seq]) + request(page))
        e.until(lambda: e.app.done or e.app.blocks, 5)
        self.assertFalse(e.app.done)
        self.assertEqual(len(e.app.blocks), 1)
        number, address, data = e.app.blocks[0]
        self.assertEqual((number, address, len(data)), (seq, TAG | page, PAGE))
        return data

    def test_roundtrip(self):
        """Первая и последняя страницы, оба такта SPI, повтор с тем же номером."""
        e = self.last = self.agent(SD1, SD2)
        for page, mhz in ((self.first, 14), (self.last_page, 28)):
            e.spi_mhz = mhz
            adjacent = e.page(page - 1), e.page(page + 1)
            data = random.Random(page).randbytes(PAGE)
            for _ in range(2):
                before = e.spi_dma_bytes
                self.assertEqual(self.write_page(e, page, data), (0, b""))
                self.assertEqual(e.page(page), data)
                self.assertEqual(self.read_page(e, page), data)
                self.assertEqual(e.spi_dma_bytes - before, 3 * PAGE)
                self.assertEqual((e.page(page - 1), e.page(page + 1)), adjacent)
        self.assertEqual(e.sd_dma, [])
        for disk in e.disk.values():
            self.assertEqual((disk.reads, disk.writes), ([], []))

    def test_bad_request(self):
        """Нет доверия к метке, младшему байту адреса или длине."""
        e = self.last = self.agent(SD1)
        correct = request(self.first)
        bad = [request(p) for p in (2, 5, 0xE8, 0xEC, 0xED, 0xEF, self.first - 1, self.last_page + 1)]
        bad += [correct[:i] + bytes([correct[i] ^ 1]) + correct[i+1:] for i in (0, 2, 3, 4, 5)]
        bad += [correct[:-1], correct + b"\0", b""]
        before = e.spi_dma_bytes
        for code in (RAM_READ, RAM_WRITE):
            for bad_request in bad:
                with self.subTest(code=code, data=bad_request):
                    self.assertEqual(e.order(code, bad_request), (0xD5, b""))
        self.assertEqual(e.spi_dma_bytes, before)

    def test_failed_echo_preserves_old_page(self):
        e = self.last = self.agent()
        page = self.first
        data = random.Random(2).randbytes(PAGE)
        old = e.page(page)
        e.link.corrupt_blocks = 3
        self.assertEqual(self.write_page(e, page, data), (0xD4, b""))
        self.assertEqual(e.page(page), old)
        self.assertEqual(self.read_page(e, page), old)
        e.link.corrupt_blocks, e.link.late_puts = 1, 1
        self.assertEqual(self.write_page(e, page, data), (0, b""))
        self.assertEqual(self.read_page(e, page), data)
        self.assertEqual(e.link.echo_results, [False] * 4 + [True])

    def test_open_cache_survives_link_restart(self):
        e = self.last = self.agent()
        self.assertEqual(e.app.hellos[-1][1][4], 1)
        e.connect(None)
        e.pass_time(6)
        e.connect(OsEsp())
        e.until(lambda: e.app.alives, 12)
        self.assertEqual(e.app.hellos[-1][1][4], 1)
        data = bytes([0xA7]) * PAGE
        self.assertEqual(self.write_page(e, self.first, data), (0, b""))
        self.assertEqual(self.read_page(e, self.first), data)

    def test_launch_blocks_cache_even_after_reconnect(self):
        """Новый сеанс с ESP не равнозначен новой загрузке агента."""
        for code in (PUT, FETCH, CALL, START, RUN_WC):
            with self.subTest(code=code):
                e = self.last = self.agent()
                self.assertEqual(e.app.hellos[-1][1][4], 1)
                if code == PUT:
                    self.assertEqual(e.order(PUT, put_bytes(self.first, 0, b"program")), (0, b""))
                else:
                    self.assertEqual(e.order(code, b"\0\0"), (0xD5, b""))
                old = e.page(self.first)
                self.assertEqual(e.order(RAM_READ, request(self.first)), (0xD5, b""))
                e.connect(None)
                e.pass_time(6)
                e.connect(OsEsp())
                e.until(lambda: e.app.alives, 12)
                self.assertEqual(len(e.app.hellos), 1)
                self.assertEqual(e.app.hellos[-1][1][4], 3)
                self.assertEqual(self.write_page(e, self.first, bytes(PAGE)), (0xD5, b""))
                self.assertEqual(e.order(RAM_READ, request(self.first)), (0xD5, b""))
                self.assertEqual(e.page(self.first), old)
                self.assertEqual(e.lost, [])
