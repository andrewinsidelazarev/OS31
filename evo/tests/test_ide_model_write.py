"""WRITE SECTORS на уровне портов. Из evo/tests: python -m unittest test_ide_model_write."""
import random
import unittest

from evo_model import Blocks, IdeBus, IdeDisk


class IdeWriteTest(unittest.TestCase):
    def setUp(self) -> None:
        self.bus = IdeBus()
        self.disk = self.bus.disks[1] = IdeDisk(Blocks(), busy=0)

    def issue(self, command: int, count: int, lba: int = 0x1FE) -> None:
        self.bus.write("drive", 0xF0 | (lba >> 24))
        self.bus.write("count", count & 255)
        self.bus.write("sector", lba & 255)
        self.bus.write("cyl_l", (lba >> 8) & 255)
        self.bus.write("cyl_h", (lba >> 16) & 255)
        self.bus.write("command", command)

    def put(self, data: bytes) -> None:
        for i in range(0, len(data), 2):
            self.bus.write("data_h", data[i + 1])
            self.bus.write("data_l", data[i])

    def status(self, *expected: int) -> None:
        self.assertEqual(tuple(self.bus.read("command") for _ in expected), expected)

    def test_count_and_word_order(self) -> None:
        for count in (1, 2, 15, 32, 256):        # 0 в регистре означает 256 секторов
            with self.subTest(count=count):
                data = random.Random(count).randbytes(512 * count)
                self.issue(0x30, count)
                self.assertEqual(self.disk.write_counts[-1], count)
                for i in range(count):
                    self.status(0x58)
                    self.put(data[512 * i:512 * (i + 1)])
                self.status(0x50)
                self.assertEqual(self.disk.blocks.writes[-count:], list(range(0x1FE, 0x1FE + count)))
                self.issue(0x20, count)
                back = bytes(self.bus.read(reg) for _ in range(count * 256) for reg in ("data_l", "data_h"))
                self.assertEqual(back, data)
                self.status(0x50)

    def test_handshake_each_sector(self) -> None:
        self.disk.busy_polls = 2
        self.disk.write_drq_delay = 3
        self.disk.write_end_drq = 2
        self.issue(0x30, 2)
        for _ in range(2):
            self.status(0x89)                   # во время BSY остальные флаги недостоверны
            with self.assertRaises(AssertionError):
                self.disk.put_word(0, 0)
            self.status(0x89, 0x50)
            with self.assertRaises(AssertionError):
                self.disk.put_word(0, 0)
            self.status(0x50, 0x50, 0x58)
            self.put(bytes(512))
        self.status(0x89, 0x89, 0x58)
        with self.assertRaises(AssertionError):
            self.disk.command(0x20)
        self.status(0x58, 0x50)
        self.assertEqual(self.disk.blocks.writes, [0x1FE, 0x1FF])

    def test_error_stops_command(self) -> None:
        for bad in (0, 1, 2):
            with self.subTest(bad=bad):
                blocks = self.disk.blocks
                before = len(blocks.writes)
                blocks.fail_write[30 + bad] = 1
                self.issue(0x30, 3, 30)
                self.put(bytes(512 * (bad + 1)))
                self.status(0x51)
                self.assertEqual(blocks.writes[before:], list(range(30, 30 + bad)))
                with self.assertRaises(AssertionError):
                    self.disk.put_word(1, 2)
                self.issue(0x30, 3, 30)
                self.put(bytes(512 * 3))
                self.status(0x50)

    def test_lost_last_bit_on_disk(self) -> None:
        self.disk.corrupt_write[24] = 1
        for last in (1, 0):
            self.issue(0x30, 3, 23)
            self.put(bytes(512 * 3))
            self.status(0x50)                   # ERR не было, поможет только сверка прочитанного
            self.assertEqual(self.disk.blocks.data[24], bytes(511) + bytes([last]))
            self.assertEqual(self.disk.blocks.data[23], bytes(512))
            self.assertEqual(self.disk.blocks.data[25], bytes(512))
