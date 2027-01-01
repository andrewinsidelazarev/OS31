"""Оценка скорости в модели Evo при 14 МГц, SPI 28 МГц и задержке 250 мкс.
Запуск из os/tests/evo командой python bench_read.py. Плата не нужна.
"""
import unittest

from test_disk import DiskTest, NEMO_M, SECOND


class RateTest(DiskTest):
    def test_rates(self):
        for fault in ("bad", ""):
            for fast in (False, True):
                e, f, blocks = self.open(NEMO_M)
                e.spi_mhz = 28
                f.latency = 0.00025
                e.nemo_fault = fault
                self.assertEqual(f.disk_read(32, 15, fast_read=fast), (0, self.want(blocks, 32, 15)))
                self.assertEqual(len(e.nemo_dma), 1 if fault else 15)
                # Служба форматов запрашивает по 32 КиБ, V31 по 30 КиБ.
                for sectors in (64, 60):
                    start = e.now
                    stats = f.stats()["orders"]
                    for i in range(4):
                        pos = 1024 * (sectors // 4) + i * sectors
                        self.assertEqual(f.disk_read(pos, sectors, fast_read=fast), (0, self.want(blocks, pos, sectors)))
                    elapsed = e.now - start
                    self.assertEqual(e.lost, [])
                    print("path", "PIO" if fault else "DMA", "mode", "FAST" if fast else "EXACT", "KiB", sectors // 2,
                          "clocks", elapsed, "KiB/s", round(4 * sectors * 512 * SECOND / (elapsed * 1024), 2),
                          "orders", f.stats()["orders"] - stats, "INT lost", len(e.lost))


if __name__ == "__main__":
    unittest.main(defaultTest="RateTest.test_rates")
