"""Запись на реальные порты Z80 в модели Nemo. Из evo/tests: python -m unittest test_nemo_store."""
import random

from os_model import STORE_NEMO
from test_os_z80 import INFO, NEMO_M, NEMO_S, SD1, SD2, SMUC_M, SMUC_S, RS232, OsTest


def store(e, dev, first, data):
    return e.store_fast(dev, first, data, code=STORE_NEMO)


class NemoStoreTest(OsTest):
    def test_sizes_and_word_order(self):
        """Старший байт отправляется первым. Младший и старший не меняются местами даже на границе страницы."""
        e = self.last = self.agent(NEMO_M, NEMO_S)
        rng = random.Random(1601)
        adjacent = e.page(self.os["BUF_PAGE"] + 1)
        for dev in (NEMO_M, NEMO_S):
            disk, sectors = e.nemo.disks[dev-1], e.disk[dev]
            disk.busy_polls = 8
            disk.write_drq_delay = 7
            disk.write_end_drq = 15
            for count in (1, 2, 3, 7, 15, 16, 17, 31, 32):
                data = rng.randbytes(512 * count)
                with self.subTest(dev=dev, count=count):
                    first = 0xFFFFFD
                    expected = list(range(first, first + count))
                    before = len(disk.commands)
                    self.assertEqual(store(e, dev, first, data), (0, data))
                    self.assertEqual(disk.commands[before:], [0x30, 0x20])
                    self.assertEqual(disk.write_counts[-1], count)
                    self.assertEqual(disk.read_counts[-1], count)
                    self.assertEqual(sectors.writes[-count:], expected)
                    self.assertEqual(sectors.reads[-count:], expected)
                    self.assertEqual(b"".join(sectors.data[n] for n in expected), data)
                    self.assertEqual(e.page(self.os["BUF_PAGE"] + 1), adjacent)

    def test_invalid_orders_cannot_start(self):
        e = self.last = self.agent(NEMO_M, SD1, SD2, SMUC_M, SMUC_S, NEMO_S)
        for dev in (SD1, SD2, SMUC_M, SMUC_S, RS232, 7, 129, 255):
            self.assertEqual(store(e, dev, 0, bytes(512)), (0xD2, b""))
        for size in (0, 33, 255):
            self.assertEqual(store(e, NEMO_M, 100, bytes(512 * size)), (0xD2, b""))
        for first in (0x0FFFFFE1, 0x10000000, 0xFFFFFFFF):
            self.assertEqual(store(e, NEMO_M, first, bytes(32 * 512)), (0xD2, b""))
        self.assertEqual(e.store_fast(NEMO_M, 1, bytes(512)), (0xD2, b""))
        self.assertEqual(e.store(NEMO_M, 1, bytes(16 * 512)), (0xD2, b""))
        self.assertFalse(any(d.writes for d in e.disk.values()))
        self.assertFalse(e.link.echo_results)
        self.assertFalse(e.nemo.disks[0].commands)

    def test_no_write_before_echo(self):
        e = self.last = self.agent(NEMO_M)
        data = random.Random(1602).randbytes(32 * 512)
        e.link.corrupt_blocks = 3
        self.assertEqual(store(e, NEMO_M, 1, data), (0xD4, b""))
        self.assertEqual(e.nemo.disks[0].commands, [])
        self.assertEqual(e.disk[NEMO_M].writes, [])
        e.link.corrupt_blocks = 1
        self.assertEqual(store(e, NEMO_M, 1, data), (0, data))
        self.assertEqual(e.link.echo_results, [False] * 4 + [True])
        self.assertEqual(e.nemo.disks[0].commands, [0x30, 0x20])

    def test_failed_series_has_no_data_reply(self):
        """Часть порции могла попасть на диск. Агент возвращает ошибку, повтор запрашивает ESP."""
        for write in (True, False):
            for bad in (0, 8, 31):
                with self.subTest(write=write, bad=bad):
                    e = self.last = self.agent(NEMO_M, NEMO_S)
                    data = random.Random(1603).randbytes(32 * 512)
                    blocks = e.disk[NEMO_M]
                    (blocks.fail_write if write else blocks.fail)[500+bad] = 1
                    self.assertEqual(store(e, NEMO_M, 500, data), (0xF2, b""))
                    self.assertEqual(blocks.writes, list(range(500, 500 + (bad if write else 32))))
                    self.assertEqual(blocks.reads, [] if write else list(range(500, 500+bad)))
                    self.assertFalse(e.app.blocks)
                    self.assertEqual(store(e, NEMO_S, 500, data), (0, data))
                    self.assertEqual(e.nemo.disks[1].write_counts, [32])
                    self.assertEqual(store(e, NEMO_M, 500, data), (0, data))
                    self.assertEqual(e.nemo.disks[0].write_counts, [32] + [1]*32)
                    self.assertEqual(e.nemo.disks[0].read_counts[-32:], [1]*32)
                    self.assertEqual(e.lost, [])

    def test_corrupted_byte_reaches_comparison(self):
        e = self.last = self.agent(NEMO_S)
        data = random.Random(1604).randbytes(32 * 512)
        e.nemo.disks[1].corrupt_write[731] = 1
        status, back = store(e, NEMO_S, 700, data)
        self.assertEqual(status, 0)
        self.assertEqual(back, data[:-1] + bytes([data[-1] ^ 1]))

    def test_timing_with_same_disk(self):
        """Для одинаковых 30 секторов сравниваем два STORE и один STORE_NEMO при обеих частотах SPI."""
        e = self.last = self.agent(NEMO_M)
        data = random.Random(1605).randbytes(30 * 512)
        self.assertEqual(e.order(INFO, bytes([NEMO_M]))[0], 0)
        for mhz in (14, 28):
            e.spi_mhz = mhz
            start = e.time()
            for pos in (0, 15):
                part = data[pos*512:(pos+15)*512]
                self.assertEqual(e.store(NEMO_M, 120+pos, part), (0, part))
            old = e.time() - start
            start, moved = e.time(), e.spi_dma_bytes
            self.assertEqual(store(e, NEMO_M, 120, data), (0, data))
            current = e.time() - start
            self.assertEqual(e.spi_dma_bytes - moved, 3 * len(data))
            self.assertLess(current, old * 0.85, (mhz, current, old))
