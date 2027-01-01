"""Быстрое форматирование из консоли. Только образ диска в памяти."""
import struct
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "files")]
from bench import FilesTest, images                                                     # noqa: E402
from fakes import Serial, Settings                                                      # noqa: E402
from host import ABI, Module, Service, advance                                          # noqa: E402

PROMPT = "os31> "
CONFIRM = "press Enter to cancel.\n> "
PATH = "/evo-nemo1"


class FormatTest(unittest.TestCase):
    def setUp(self) -> None:
        self.prepared, self.started, self.stopped = [], [], False
        self.busy, self.readonly, self.changed, self.hold, self.failed = False, False, False, False, False
        self.serial = Serial()
        self.addCleanup(self.serial.stop)
        self.addCleanup(Settings().stop)
        self.addCleanup(Service("files", "files", self.answer).stop)
        self.addCleanup(Module("console").stop)
        self.serial.wait(PROMPT)

    def answer(self, request, data):
        if request.code == ABI["FILES_VOLUME"]:
            if request.arg[0]:
                return ABI["OS_E_NOT_FOUND"], (), b""
            flags = ABI["FILES_VOLUME_READ_ONLY"] if self.readonly else 0
            return 0, (), struct.pack("<4I32s48s48s", ABI["FILES_VOLUME_READY"], ABI["FILES_FAT32"], flags, 40000, b"evo-nemo1", b"OLD", b"Nemo IDE Master")
        if request.code == ABI["FILES_FORMAT_PREPARE"]:
            if self.busy:
                return ABI["OS_E_BUSY"], (), b""
            self.owner, self.target = request.client, request.arg[0]
            self.prepared.append((data, self.target, struct.pack("<3I", *request.arg[1:]).rstrip(b"\0")))
            return 0, (123,), b""
        if data != PATH.encode() or request.client != self.owner:
            return ABI["OS_E_BAD_VALUE"], (), b""
        if request.code == ABI["FILES_FORMAT_START"] and request.arg[0] == 123:
            if self.changed:
                return ABI["OS_E_CHANGED"], (), b""
            self.started.append(data)
            self.polls = 0
            return 0, (456,), b""
        if request.code == ABI["FILES_AUDIT_CANCEL"]:
            self.stopped = True
        if request.code == ABI["FILES_AUDIT_POLL"] and request.arg[0] == 456:
            self.polls += 1
            done = self.polls > 1 and not self.hold
            status = ABI["OS_E_IO"] if done and self.failed else 0
            report = bytearray(request.out_size)
            struct.pack_into("<i3I", report, 0, status, done, 7 if done else 8, 1000 if done else 125)
            struct.pack_into("<3I", report, 30 * 4, self.target, done and not status, ABI["FILES_AUDIT_FORMAT"])
            return 0, (), bytes(report)
        return ABI["OS_E_NO_OPERATION"], (), b""

    def command(self, line: str, until: str = PROMPT) -> str:
        self.serial.type(line + "\r\n")
        self.serial.wait(line + "\n")
        return self.serial.wait(until)

    def test_confirm(self) -> None:
        self.assertIn("fat32", self.command("help format"))
        prompt = self.command(f'format {PATH} exFAT "Evo Games"', CONFIRM)
        for item in (PATH, "erase ALL files", "40000 KiB", "Nemo IDE Master", "FAT32", "OLD", "exFAT", "EVO GAMES"):
            self.assertIn(item, prompt)
        self.assertEqual(self.prepared, [(PATH.encode(), ABI["FILES_EXFAT"], b"EVO GAMES")])
        self.assertEqual(self.started, [])
        self.hold = True
        self.serial.type(PATH + "\r")
        self.serial.wait("12%")
        self.serial.type("\x03")
        self.serial.wait("Formatting cannot be interrupted.")
        self.hold = False
        self.assertIn("Volume formatted and verified", self.serial.wait(PROMPT))
        self.assertEqual(self.started, [PATH.encode()])
        self.assertFalse(self.stopped)

    def test_cancel(self) -> None:
        # Даже если в истории уже есть подходящая строка, стрелкой взять её для подтверждения нельзя.
        self.command(PATH)
        for answer in ("", "yes", "evo-nemo1", PATH.upper(), PATH + " ", "/evo", "\x1b[A\x1b[A", "\x03"):
            self.command(f"format {PATH} fat32", CONFIRM)
            self.serial.type(answer if answer == "\x03" else answer + "\r")
            self.assertIn("Cancelled", self.serial.wait(PROMPT), answer)
        self.assertEqual(self.started, [])

    def test_pasted_answer(self) -> None:
        self.serial.type(f"format {PATH} exfat\r\n{PATH}\r\n")
        self.assertIn("No changes made", self.serial.wait(PROMPT))
        self.assertEqual(self.started, [])

    def test_timeout(self) -> None:
        self.command(f"format {PATH} fat32", CONFIRM)
        advance(121000)
        self.assertIn("Cancelled", self.serial.wait(PROMPT))
        self.assertEqual(self.started, [])

    def test_reject(self) -> None:
        for args in ("", "/evo-nemo1", "/ FAT32", "nemo FAT32", "/evo-nemo1/folder exfat", "/evo-nemo1 ntfs", "/evo-nemo1 exfat -y",
                     '/evo-nemo1 exfat "bad', "/evo-nemo1 exfat bad?", "/evo-nemo1 exfat LONGERTHAN11", "/evo-nemo1 exfat label yes"):
            self.assertIn("Usage", self.command("format " + args), args)
        for path in ("/evo", "/sys", "/evo-p2"):
            self.assertIn("protected", self.command(f"format {path} exfat"))
        self.assertEqual(self.prepared, [])
        self.assertIn("No disk", self.command("format /absent exfat"))
        self.busy = True
        self.assertIn("busy", self.command(f"format {PATH} fat32"))
        self.busy, self.readonly = False, True
        self.assertIn("read-only", self.command(f"format {PATH} fat32"))
        self.assertEqual(self.started, [])

    def test_change_and_failure(self) -> None:
        self.command(f"format {PATH} fat32", CONFIRM)
        self.changed = True
        self.serial.type(PATH + "\r")
        self.assertIn("changed", self.serial.wait(PROMPT))
        self.assertEqual(self.started, [])
        self.changed, self.failed = False, True
        self.command(f"format {PATH} fat32", CONFIRM)
        self.serial.type(PATH + "\r")
        result = self.serial.wait(PROMPT)
        self.assertIn("Format or verification failed", result)
        self.assertNotIn("formatted and verified", result)


class FormatIntegration(FilesTest):
    def test_round_trip(self) -> None:
        image = images.make("fat32", {"Song.bin": bytes(4096)}, blocks=160000, label="ORIGINAL")
        disk = self.insert(image, name=PATH[1:])
        serial, settings = Serial(), Settings()
        console = Module("console")
        self.processes.extend((console, serial, settings))
        serial.wait(PROMPT)
        serial.type(f"format {PATH} exfat\r")
        serial.wait(CONFIRM)
        serial.type("yes\r")
        self.assertIn("Cancelled", serial.wait(PROMPT))
        self.assertEqual(disk.counts()["writes"], 0)
        self.assertTrue(disk.image() == image)
        for kind, label in (("exfat", "NEMO IDE"), ("fat32", "BACK")):
            serial.type(f'format {PATH} {kind} "{label.lower()}"\r')
            self.assertIn(PATH, serial.wait(CONFIRM))
            serial.type(PATH + "\r")
            self.assertIn("Volume formatted and verified", serial.wait(PROMPT))
            report = images.check(disk.image())
            self.assertEqual((report.kind, report.label, report.errors, report.lost, report.files()), (kind, label, [], 0, {}))
        self.assertEqual(console.faults(), 0)
