"""Настоящий evodisk в ядре для ПК. Вместо SPI задаём ответы Evo и сверяем каждый приказ."""
import struct
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "host"))
import host                                                                            # noqa: E402
from fakes import Settings                                                             # noqa: E402
from host import ABI, Client, Module, OsError, Service                                   # noqa: E402

REPORT = struct.Struct("<3I512s512s")
NEMO = ABI["EVO_NEMO_MASTER"]
DATA, LIMITS, STATUS = 0xD0, 0xD1, 0xDA


def page(value: int) -> bytes:
    data = bytearray(512)
    data[0:6] = bytes([1, 0, 5, 3, 0, value])
    data[-1] = -sum(data) & 255
    return bytes(data)


class SmartTest(unittest.TestCase):
    def setUp(self) -> None:
        host.forget()
        self.session, self.version, self.swap_after = 42, 12, None
        self.commands, self.reads, self.unexpected = [], [], []
        self.reply = {DATA: page(98), LIMITS: page(14), STATUS: b"\x4f\xc2"}
        self.identify = bytearray(512)
        self.word(60, 8192)
        for word, value in ((82, 1), (83, 0x4000), (85, 1), (87, 0x4000)):
            self.word(word, value)
        self.bad, self.fill = None, 1
        self.addCleanup(Settings().stop)
        self.addCleanup(Service("files", "files", self.files).stop)
        self.addCleanup(Service("evo", "evo", self.evo).stop)
        self.driver = Module("evodisk")
        self.addCleanup(self.driver.stop)
        self.app = Client("test", rights="disk")
        self.addCleanup(self.app.stop)
        self.open("nemo1")

    def tearDown(self) -> None:
        self.assertEqual(self.unexpected, [])         # в частности, не было записи, SYNC или включения SMART
        self.assertEqual(self.driver.faults(), 0, host.journal())

    def word(self, number, value):
        struct.pack_into("<H", self.identify, number * 2, value)

    def files(self, request, data):
        if request.code == ABI["FILES_VOLUME"]:
            return ABI["OS_E_NOT_FOUND"], (), b""
        return 0, (1,), b""

    def evo(self, request, data):
        code, (first, second, count, session) = request.code, request.arg
        if code == ABI["EVO_STATE"]:
            return 0, (self.session, 0, self.version, 60000), b""
        if code == ABI["EVO_WATCH"]:
            return 0, (), b""
        if code == ABI["EVO_ORDER"] and first == ABI["EVO_ORDER_INFO"] and second == self.session:
            if len(data) == 1:
                if data[0] == ABI["EVO_SD"]:
                    return 0, (), b"\x01\x01\x40" + bytes(31)
                return 0, (), b"\x02" + self.identify
            if len(data) == 2 and data[1] in self.reply:
                self.commands.append(data)
                answer = self.reply[data[1]]
                if self.swap_after == data[1]:
                    self.word(10, 123)               # изменился серийный номер
                if isinstance(answer, int):
                    return ABI["OS_E_IO"], (answer,), b""
                return 0, (), answer[:request.out_size]
        if code == ABI["EVO_READ"] and session == self.session:
            self.reads.append((first, second, count))
            if self.bad in range(second, second + count):
                return ABI["OS_E_IO"], (ABI["EVO_E_IDE_ANSWER"],), b""
            return 0, (), bytes([self.fill]) * (count * 512)
        self.unexpected.append((code, tuple(request.arg), data))
        return ABI["OS_E_IO"], (ABI["EVO_E_ORDER"],), b""

    def open(self, disk):
        self.port = self.app.open("block.evo." + disk)
        self.app.call(self.port, ABI["BLOCK_INFO"], room=48)

    def smart(self):
        return REPORT.unpack(self.app.call(self.port, ABI["BLOCK_SMART"], room=REPORT.size)[1])

    def direct(self, first, size=512, skip=0):
        return self.app.call(self.port, ABI["BLOCK_READ_DIRECT"], first, skip, room=size)[1]

    def error(self, code, function, *args, **kwargs):
        with self.assertRaises(OsError) as failed:
            function(*args, **kwargs)
        self.assertEqual(failed.exception.status, ABI["OS_E_" + code])

    def test_smart_data(self):
        for disk, device in (("nemo1", NEMO), ("nemo2", ABI["EVO_NEMO_SLAVE"]),
                             ("smuc1", ABI["EVO_SMUC_MASTER"]), ("smuc2", ABI["EVO_SMUC_SLAVE"])):
            self.open(disk)
            self.commands.clear()
            self.assertEqual(self.smart(), (ABI["BLOCK_SMART_READY"], ABI["BLOCK_HEALTH_OK"], 1, page(98), page(14)))
            self.assertEqual(self.commands, [bytes([device, code]) for code in (DATA, LIMITS, STATUS)])
        self.reply[STATUS] = b"\xf4\x2c"
        self.assertEqual(self.smart()[1], ABI["BLOCK_HEALTH_FAIL"])

    def test_no_smart(self):
        self.version = 11
        self.assertEqual(self.smart()[0], ABI["BLOCK_SMART_LEGACY"])
        self.version = 12
        self.word(85, 0)
        self.assertEqual(self.smart()[0], ABI["BLOCK_SMART_DISABLED"])
        self.word(85, 1)
        for number, bad, good in ((82, 0, 1), (83, 0, 0x4000), (85, 0xffff, 1), (87, 0xffff, 0x4000)):
            self.word(number, bad)
            self.assertEqual(self.smart()[0], ABI["BLOCK_SMART_UNSUPPORTED"])
            self.word(number, good)
        self.open("sd")
        self.assertEqual(self.smart(), (ABI["BLOCK_SMART_UNSUPPORTED"], ABI["BLOCK_HEALTH_UNKNOWN"], 0, bytes(512), bytes(512)))
        self.assertEqual(self.commands, [])

    def test_optional(self):
        self.reply[LIMITS] = ABI["EVO_E_IDE_ANSWER"]
        self.reply[STATUS] = ABI["EVO_E_ORDER"]
        self.assertEqual(self.smart(), (ABI["BLOCK_SMART_READY"], ABI["BLOCK_HEALTH_UNKNOWN"], 0, page(98), bytes(512)))
        self.reply[DATA] = ABI["EVO_E_IDE_ANSWER"]
        self.error("IO", self.smart)

    def test_fast_read_is_opt_in(self):
        def read(at, flag):
            return self.app.call(self.port, ABI["BLOCK_READ"], at, 0, flag, room=15 * 512)[1]
        # Агент 0.12 не знает нового формата.
        read(51, ABI["BLOCK_READ_FAST"])
        self.assertEqual(self.reads.pop(), (NEMO, 51, 15))
        self.version = 13
        self.open("nemo2")
        self.reads.clear()
        data = read(34, ABI["BLOCK_READ_FAST"])
        self.assertEqual(data, bytes([self.fill]) * (15 * 512))
        self.assertEqual(self.reads.pop(), (ABI["EVO_NEMO_SLAVE"] | ABI["EVO_READ_FAST"], 34, 15))
        read(34, 0)
        self.assertEqual(self.reads.pop(), (ABI["EVO_NEMO_SLAVE"], 34, 15))
        self.direct(34)
        self.assertEqual(self.reads.pop(), (ABI["EVO_NEMO_SLAVE"], 34, 1))

    def test_bad_reply(self):
        for command in (DATA, LIMITS, STATUS):
            valid = self.reply[command]
            for bad in (valid[:-1], valid + b"\x00", bytes(len(valid)), valid[:-1] + bytes([valid[-1] ^ 1]), ABI["EVO_E_IDE_SILENT"]):
                with self.subTest(command=command, reply=str(bad)[:8]):
                    self.reply[command] = bad
                    self.error("IO", self.smart)
            self.reply[command] = valid
        self.assertEqual(self.smart()[0], ABI["BLOCK_SMART_READY"])

    def test_media_and_rights(self):
        self.error("TOO_BIG", self.app.call, self.port, ABI["BLOCK_SMART"], room=REPORT.size - 1)
        other = Client("guest")
        self.addCleanup(other.stop)
        self.error("DENIED", other.call, other.open("block.evo.nemo1"), ABI["BLOCK_SMART"], room=REPORT.size)
        self.assertEqual(self.commands, [])
        self.swap_after = DATA
        self.error("NO_MEDIA", self.smart)
        self.error("NO_MEDIA", self.direct, 0)
        self.swap_after = None
        self.open("nemo1")
        self.session += 1
        self.error("NO_MEDIA", self.smart)
        self.open("nemo1")
        self.reply[LIMITS] = ABI["EVO_E_NO_DEVICE"]
        self.error("NO_MEDIA", self.smart)

    def test_direct(self):
        # В кэше секторы 10…24. Обычное чтение попадает в кэш, проверка видит сбой именно в секторе 11.
        for disk, device in (("nemo1", NEMO), ("sd", ABI["EVO_SD"])):
            self.open(disk)
            self.fill, self.bad = 1, None
            self.assertEqual(self.app.call(self.port, ABI["BLOCK_READ"], 10, room=512)[1], b"\x01" * 512)
            self.fill, self.bad = 2, 11
            self.reads.clear()
            self.assertEqual(self.app.call(self.port, ABI["BLOCK_READ"], 11, room=512)[1], b"\x01" * 512)
            self.assertEqual(self.direct(10), b"\x02" * 512)
            self.error("IO", self.direct, 11)
            self.assertEqual(self.direct(12), b"\x02" * 512)
            self.assertEqual(self.reads, [(device, sector, 1) for sector in (10, 11, 11, 11, 12)])
            self.reads.clear()
            self.assertEqual(self.direct(12, 31 * 512, 513), b"\x02" * (31 * 512))
            self.assertEqual(self.reads, [(device, 13, 15), (device, 28, 15), (device, 43, 2)])
            self.error("BAD_VALUE", self.direct, 0xffffffff, 512, 512)
