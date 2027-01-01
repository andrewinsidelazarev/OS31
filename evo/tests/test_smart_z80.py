"""INFO и SMART в OS.SPG. Запуск из evo/tests: python -m unittest test_smart_z80."""
import random
import struct

from evo_model import NEMO, IdeDisk
from test_os_z80 import IDE, INFO, NEMO_M, NEMO_S, RS232, SD1, SD2, SMUC_M, SMUC_S, OsTest

DATA, THRESHOLDS, STATUS = 0xD0, 0xD1, 0xDA
OK, EXCEEDED = b"\x4f\xc2", b"\xf4\x2c"


def sector(seed: int) -> bytes:
    data = b"\x01\x00" + random.Random(seed).randbytes(509)
    return data + bytes([-sum(data) & 255])


def setup(disk: IdeDisk, device: int) -> None:
    identity = bytearray(disk.identity)
    for word, value in ((82, 1), (83, 0x4000), (85, 1), (87, 0x4000)):
        struct.pack_into("<H", identity, word * 2, value)
    disk.identity = bytes(identity)
    disk.smart = {DATA: sector(device), THRESHOLDS: sector(device + 100), STATUS: OK}


class SmartTest(OsTest):
    def test_both_controllers_and_drives(self) -> None:
        e = self.last = self.agent(*IDE)
        disks = dict(zip(IDE, [*e.nemo.disks, *e.smuc.disks]))
        for dev, disk in disks.items():
            setup(disk, dev)
            self.assertEqual(e.order(INFO, bytes([dev])), (0, b"\2" + disk.identity))
        for op in (DATA, STATUS, THRESHOLDS, STATUS):
            for dev, disk in disks.items():
                with self.subTest(device=dev, operation=op):
                    self.assertEqual(e.order(INFO, bytes([dev, op])), (0, disk.smart[op]))
                    if op == STATUS:
                        disk.smart[STATUS] = EXCEEDED
        self.assertFalse(e.nemo_dma)
        for dev, disk in disks.items():
            self.assertEqual(disk.commands, [0xEC] + [0xB0] * 4)
            self.assertEqual(disk.smart_commands, [DATA, STATUS, THRESHOLDS, STATUS])
            self.assertFalse(disk.blocks.reads or disk.blocks.writes)
            self.assertEqual(e.order(INFO, bytes([dev])), (0, b"\2" + disk.identity))
            disk.blocks.data[500] = sector(dev)
            self.assertEqual(e.read(dev, 500, 1), (0, sector(dev)))

    def test_refuse_before_select(self) -> None:
        e = self.last = self.agent(*IDE, SD1, SD2)
        e.outs.clear()
        for op in range(256):
            if op not in (DATA, STATUS, THRESHOLDS):
                self.assertEqual(e.order(INFO, bytes([NEMO_M, op])), (0xD5, b""), hex(op))
        for extra in (1, 255, 256, 512, 1021):
            self.assertEqual(e.order(INFO, bytes([SMUC_S, DATA]) + bytes(extra)), (0xD5, b""))
        for dev in (SD1, RS232, SD2, 7, 255):
            self.assertEqual(e.order(INFO, bytes([dev, DATA])), (0xD1, b""))
        self.assertFalse(set(e.outs).intersection(set(NEMO) | {0xBA, 0xBE}))
        self.assertFalse(any(card.commands for card in e.sd))

    def test_errors_do_not_publish_payload(self) -> None:
        e = self.last = self.agent(NEMO_S, SMUC_M)
        for dev in (NEMO_M, SMUC_S):
            self.assertEqual(e.order(INFO, bytes([dev, STATUS])), (0xD1, b""))
        for dev, disk in ((NEMO_S, e.nemo.disks[1]), (SMUC_M, e.smuc.disks[0])):
            for op in (DATA, THRESHOLDS, STATUS):       # SMART не поддерживается или выключен
                self.assertEqual(e.order(INFO, bytes([dev, op])), (0xF2, b""))
            setup(disk, dev)
            for reply in (b"\x00\x00", b"\x4f\x2c", b"\xf4\xc2", b"\xff\xff"):
                disk.smart[STATUS] = reply
                self.assertEqual(e.order(INFO, bytes([dev, STATUS])), (0xF2, b""))
            disk.smart_end_error = True                 # ERR после передачи всех 256 слов
            self.assertEqual(e.order(INFO, bytes([dev, DATA])), (0xF2, b""))
            disk.smart_end_error = False
            disk.smart[DATA] = sector(dev) + b"\0\0"   # DRQ остался
            self.assertEqual(e.order(INFO, bytes([dev, DATA])), (0xF2, b""))
            self.assertEqual(self.cell(e, "DevState"), 0xF2)
            self.assertFalse(disk.blocks.writes)

    def test_timeout_without_drq(self) -> None:
        e = self.last = self.agent(NEMO_M)
        disk = e.nemo.disks[0]
        disk.smart[DATA] = b""                          # диск готов, но не выставляет DRQ
        request = bytes([NEMO_M, DATA])
        self.assertEqual(e.order(INFO, request, seconds=20), (0xF1, b""))
        disk.smart[DATA] = sector(1)
        self.assertEqual(e.order(INFO, request), (0, sector(1)))

    def test_raw_sector_and_repeated_order(self) -> None:
        e = self.last = self.agent(NEMO_M)
        disk = e.nemo.disks[0]
        request = bytes([NEMO_M, DATA])
        disk.smart[DATA] = malformed = sector(1)[:-1] + bytes([sector(1)[-1] ^ 1])
        self.assertEqual(e.order(INFO, request, seq=19), (0, malformed))     # сумму проверяет ESP
        disk.smart[DATA] = sector(2)
        self.assertEqual(e.order(INFO, request, seq=19), (0, malformed))
        self.assertEqual(e.order(INFO, request, seq=20), (0, sector(2)))
        self.assertEqual(disk.smart_commands, [DATA, DATA])

    def test_boot_and_interrupt_table(self) -> None:
        """Настоящие TS-BIOS и boot.$C загружают и хвост за IM2, инициализация IM2 и стек его не задевают."""
        fat = self.volume()
        lbas = self.install(fat, self.spg_file)
        e = self.last = self.evo(fat.blocks, NEMO_M)
        self.bios(e, fat.blocks)
        e.until(lambda: e.app.hellos, 60)
        self.assertEqual(fat.blocks.reads[-len(lbas):], lbas)
        e.watch_ints = True
        e.until(lambda: e.app.alives)
        start, end = self.os["DoInfoExt"], self.os["SmartEnd"]
        table, jump = self.os["INT_TABLE"], self.os["INT_JUMP"]
        self.assertEqual(start, table + 257)
        self.assertLessEqual(end, jump)
        setup(e.nemo.disks[0], NEMO_M)
        for op in (DATA, THRESHOLDS, STATUS):
            self.assertEqual(e.order(INFO, bytes([NEMO_M, op])), (0, e.nemo.disks[0].smart[op]))
        self.assertEqual(bytes(e.memory[table:start]), bytes([jump >> 8]) * 257)
        self.assertEqual(bytes(e.memory[start:end]), self.code[start - 0x8000:end - 0x8000])
        self.assertEqual(bytes(e.memory[jump:jump + 3]), struct.pack("<BH", 0xC3, self.os["IntHandler"]))
