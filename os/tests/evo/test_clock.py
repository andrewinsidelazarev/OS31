"""Ячейки часов Evo и NVRAM: приказы службы evoclock против настоящего OS.SPG. Саму службу проверяет tests/clock."""
import unittest

from bench import OK
from machine import SD1, SMUC_M, EvoTest

SECOND, MINUTE, HOUR, DAY, MONTH, YEAR, MODE = 0, 2, 4, 7, 8, 9, 11


class ClockTest(EvoTest):
    def test_time_of_evo(self) -> None:
        """Те самые два приказа, которыми служба ставит часы и читает их."""
        e, f = self.machine(SD1)
        self.assertEqual(f.set_cells(MODE, 0x82, YEAR, 0x26, MONTH, 0x12, DAY, 0x31, HOUR, 0x23, MINUTE, 0x59, SECOND, 0x58, MODE, 0x02), OK)
        self.assertEqual(f.cells(SECOND, MINUTE, HOUR, DAY, MONTH, YEAR, MODE, SECOND), (OK, bytes.fromhex("5859233112260258")))
        self.assertEqual([e.nvram[i] for i in (0, 2, 4, 7, 8, 9, 11)], [0x58, 0x59, 0x23, 0x31, 0x12, 0x26, 2])

    def test_nvram(self) -> None:
        e, f = self.machine(SMUC_M)
        self.assertEqual(f.cells(*range(0xB0, 0xC0)), (OK, bytes(e.nvram[0xB0:0xC0])))


if __name__ == "__main__":
    unittest.main()
