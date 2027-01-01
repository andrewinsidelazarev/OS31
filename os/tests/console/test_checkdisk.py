"""Команда checkdisk. Сначала управляем ответами files, затем проверяем саму службу на образе в памяти."""
import struct
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "files")]
from bench import FilesTest, images                                                     # noqa: E402
from fakes import Serial, Settings                                                      # noqa: E402
from host import ABI, Module, Service                                                   # noqa: E402

PROMPT = "os31> "


class CheckDiskTest(unittest.TestCase):
    def setUp(self) -> None:
        self.started, self.stopped, self.done = [], False, False
        self.blocker = None
        self.hold, self.readonly, self.system, self.busy = False, False, ABI["FILES_FAT32"], False
        self.serial = Serial()
        self.addCleanup(self.serial.stop)
        self.addCleanup(Settings().stop)
        self.addCleanup(Service("files", "files", self.answer).stop)
        self.addCleanup(Module("console").stop)
        self.serial.wait(PROMPT)

    def answer(self, request, data):
        if request.code == ABI["FILES_BUSY"]:
            if self.blocker is None:
                return ABI["OS_E_NO_OPERATION"], (), b""
            if data != b"/evo" or request.arg[0] != ABI["FILES_BUSY_INCLUDE_OPEN"]:
                return ABI["OS_E_BAD_VALUE"], (), b""
            return 0, (), struct.pack("<3I24s", *self.blocker)
        if request.code == ABI["FILES_SMART"]:
            raw, limits = bytearray(512), bytearray(512)
            raw[:13] = bytes([1, 0, 5, 3, 0, 98, 94, 0x34, 0x12, 0, 0, 0, 0])
            limits[14:16] = bytes([5, 11])  # порог во второй строке, найти по идентификатору
            return 0, (), struct.pack("<3I512s512s", ABI["BLOCK_SMART_READY"], ABI["BLOCK_HEALTH_FAIL"], 1, raw, limits)
        if request.code == ABI["FILES_VOLUME"]:
            if request.arg[0]:
                return ABI["OS_E_NOT_FOUND"], (), b""
            flags = ABI["FILES_VOLUME_READ_ONLY"] if self.readonly else 0
            return 0, (), struct.pack("<4I32s48s48s", ABI["FILES_VOLUME_READY"], self.system, flags, 40000, b"evo", b"", b"")
        if request.code == ABI["FILES_AUDIT_START"]:
            if self.busy:
                return ABI["OS_E_BUSY"], (), b""
            self.started.append((data, request.arg[0]))
            self.owner, self.polls = request.client, 0
            return 0, (42,), b""
        if data != b"/evo" or request.client != self.owner or request.arg[0] != 42:
            return ABI["OS_E_BAD_VALUE"], (), b""
        if request.code == ABI["FILES_AUDIT_CANCEL"]:
            self.stopped = True
            return 0, (), b""
        if request.code == ABI["FILES_AUDIT_POLL"]:
            self.polls += 1
            self.done = self.stopped or self.polls > 1 and not self.hold
            status = ABI["OS_E_STOPPED"] if self.stopped else 0
            reply = bytearray(request.out_size)
            struct.pack_into("<i8I", reply, 0, status, self.done, 2, 125, 100, 800, 80000, 512, 512)
            struct.pack_into("<III", reply, 30 * 4, self.system, not self.stopped, self.started[-1][1])
            return 0, (), bytes(reply)
        return ABI["OS_E_NO_OPERATION"], (), b""

    def command(self, line: str, until: str = PROMPT) -> str:
        self.serial.type(line + "\r\n")
        self.serial.wait(line + "\n")
        return self.serial.wait(until)

    def test_smart_read_only(self) -> None:
        report = self.command("smart /evo")
        self.assertIn("Drive predicts failure", report)
        self.assertRegex(report, r"005\s+98\s+94\s+11\s+000000001234")
        self.assertIn("Usage", self.command("smart /evo --enable"))
        self.assertIn("Usage", self.command("surface /evo --repair"))
        self.assertIn("Usage", self.command("surface /evo --quick --quick"))
        self.assertIn("Usage", self.command("surface /evo/foo --quick"))
        self.assertIn("Usage", self.command("surface --quick"))
        self.assertIn("--quick", self.command("help surface"))
        self.assertEqual(self.started, [])

    def test_check(self) -> None:
        self.assertIn("--repair", self.command("help checkdisk"))
        report = self.command("checkdisk /evo")
        self.assertIn("12%", report)
        self.assertRegex(report, r"FAT32\s+Quick")
        self.assertEqual(self.started, [(b"/evo", 0)])
        self.system = ABI["FILES_EXFAT"]
        self.assertRegex(self.command("checkdisk /evo/ --full"), r"exFAT\s+Full")
        self.assertEqual(self.started[-1], (b"/evo", ABI["FILES_AUDIT_FULL"]))

    def test_only_with_consent(self) -> None:
        for answer in ("", "no", "ok", "\x03"):
            self.assertIn("/evo", self.command("checkdisk /evo --repair", "[y/N] "))
            self.serial.type(answer if answer == "\x03" else answer + "\r")
            self.assertIn("No changes", self.serial.wait(PROMPT))
        self.command("checkdisk --full --repair /evo", "[y/N] ")
        self.assertEqual(self.started, [])
        self.serial.type("yes\r")
        self.assertIn("FAT32", self.serial.wait(PROMPT))
        self.assertEqual(self.started, [(b"/evo", ABI["FILES_AUDIT_FULL"] | ABI["FILES_AUDIT_REPAIR"])])

    def test_bad_arguments(self) -> None:
        for args in ("", "/", "/ /evo", "/evo/x", "/evo /usb", "/evo --rep", "/evo --repair --repair", "/evo --repair yes"):
            self.assertIn("Usage", self.command("checkdisk " + args), args)
        self.assertIn("No disk", self.command("checkdisk /missing"))
        self.busy = True
        self.assertIn("Close open files", self.command("checkdisk /evo"))
        self.busy = False
        self.readonly = True
        self.assertIn("read-only", self.command("checkdisk /evo --repair"))
        self.system = ABI["FILES_FAT16"]
        self.assertIn("supports FAT32", self.command("checkdisk /evo"))
        self.assertEqual(self.started, [])

    def test_owner_of_busy_disk(self) -> None:
        self.busy = True
        self.blocker = (18, ABI["FILES_BUSY_SURFACE"], 123, b"checkdisk")
        text = self.command("checkdisk /evo")
        self.assertIn("Process checkdisk (PID 18)", text)
        self.assertIn("Surface test, 12%", text)
        self.assertNotIn("Close open files", text)
        self.blocker = (7, ABI["FILES_BUSY_WRITE"], 0, b"share")
        text = self.command("surface /evo")
        self.assertIn("Process share (PID 7)", text)
        self.assertIn("File open for writing", text)
        self.assertNotIn("0%", text)

    def test_stop(self) -> None:
        self.hold = True
        self.command("checkdisk /evo --full", "12%")
        self.serial.type("\x03help checkdisk\r")
        end = self.serial.wait(PROMPT)
        self.assertIn("Stopping", end)
        self.assertIn("Cancelled", end)
        self.assertTrue(self.stopped and self.done)
        self.assertIn("--repair", self.serial.wait(PROMPT))


class CheckDiskIntegration(FilesTest):
    def test_quick_surface(self) -> None:
        image = images.make("exfat", blocks=65536)
        disk = self.insert(image)
        serial, settings = Serial(), Settings()
        self.processes.extend((Module("console"), serial, settings))
        serial.wait(PROMPT)
        serial.type("surface /evo --quick\r")
        text = serial.wait(PROMPT)
        self.assertIn("Quick surface test", text)
        self.assertIn("All sampled sectors read", text)
        self.assertNotIn("All sectors read", text)
        self.assertRegex(text, r"Coverage\s+50\.00%")
        self.assertRegex(text, r"Sectors tested\s+32768")
        self.assertRegex(text, r"Total sectors\s+65536")
        disk.set(bad_block=65535)
        serial.type("surface --quick /evo\r")
        text = serial.wait(PROMPT)
        self.assertIn("Unreadable sectors found", text)
        self.assertRegex(text, r"First bad LBA\s+65535")
        self.assertEqual(disk.counts()["writes"], 0)
        self.assertEqual(disk.image(), image)

    def test_surface_and_smart(self) -> None:
        image = images.make("exfat", blocks=8192)
        disk = self.insert(image)
        serial, settings = Serial(), Settings()
        console = Module("console")
        self.processes.extend((console, serial, settings))
        serial.wait(PROMPT)
        serial.type("smart /evo\r")
        self.assertIn("S.M.A.R.T. not supported", serial.wait(PROMPT))
        disk.set(bad_block=8191)
        serial.type("surface /evo\r")
        text = serial.wait(PROMPT)
        self.assertIn("Unreadable sectors found", text)
        self.assertRegex(text, r"First bad LBA\s+8191")
        self.assertRegex(text, r"Sectors tested\s+8192")
        self.assertEqual(disk.counts()["writes"], 0)
        self.assertEqual(disk.image(), image)

    def test_repair_and_stop(self) -> None:
        """Настоящие console и files. После согласия меняются лишь четыре байта счётчика FSInfo."""
        image = images.make("fat32", {"Song.bin": bytes(4096)}, free_count=1)
        disk = self.insert(image)
        serial, settings = Serial(), Settings()
        console = Module("console")
        self.processes.extend((console, serial, settings))
        serial.wait(PROMPT)
        serial.type("checkdisk /evo\r")
        self.assertIn("FSInfo", serial.wait(PROMPT))
        serial.type("checkdisk /evo --repair\r")
        serial.wait("[y/N] ")
        self.assertEqual(disk.counts()["writes"], 0)
        serial.type("yes\r")
        self.assertRegex(serial.wait(PROMPT), r"Repaired\s+1")
        expected = bytearray(image)
        struct.pack_into("<I", expected, 512 + 488, images.check(image).free)
        self.assertTrue(disk.image() == expected)
        disk.set(delay_ms=12)
        serial.type("checkdisk /evo --full\r")
        serial.wait("KiB read")
        serial.type("\x03")
        self.assertIn("Cancelled", serial.wait(PROMPT))
        self.assertTrue(disk.image() == expected)
        self.assertEqual(console.faults(), 0)
