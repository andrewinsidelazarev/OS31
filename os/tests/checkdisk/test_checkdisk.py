"""Окно CheckDisk и служба screen настоящие. Диски — в памяти ПК."""
import struct
import sys
import time
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(TESTS / "screen"), str(TESTS / "files")]
import test_screen as screen  # noqa: E402
import bench  # noqa: E402
from audit_support import FIELDS, RESULT  # noqa: E402
from host import ABI, Module, OS_ROOT  # noqa: E402


class AuditFiles(screen.Files):
    def __init__(self):
        self.volumes = [
            (b"sys", b"", ABI["FILES_LITTLEFS"], 0),
            (b"evo", b"EVO", ABI["FILES_FAT32"], 0),
            (b"usb", b"USB", ABI["FILES_EXFAT"], ABI["FILES_VOLUME_READ_ONLY"]),
            (b"tmp", b"", ABI["FILES_FAT16"], 0),
        ]
        self.starts, self.syncs, self.cancelled, self.after_stop = [], [], [], 0
        self.prepared, self.started, self.stage, self.ticket = [], [], 8, 793
        self.smart_calls = []
        self.smart_state = ABI["BLOCK_SMART_READY"]
        self.health = ABI["BLOCK_HEALTH_OK"]
        self.finish, self.fail_start = False, 0
        self.sample_total = 7_831_152
        self.blocker = None
        self.token = 88
        super().__init__()

    def answer(self, request, data):
        code, arg = request.code, request.arg[0]
        if code == ABI["FILES_BUSY"]:
            if self.blocker is None:
                return ABI["OS_E_NO_OPERATION"], (), b""
            if data != b"/evo" or arg != ABI["FILES_BUSY_INCLUDE_OPEN"]:
                return ABI["OS_E_BAD_VALUE"], (), b""
            return 0, (), struct.pack("<3I24s", *self.blocker)
        if code == ABI["FILES_VOLUME"]:
            if arg >= len(self.volumes):
                return ABI["OS_E_NOT_FOUND"], (), b""
            name, label, system, flags = self.volumes[arg]
            row = struct.pack("<4I32s48s48s", ABI["FILES_VOLUME_READY"], system, flags, 8192, name, label, b"Test SD")
            return 0, (), row
        if code == ABI["FILES_CHECK"]:
            return 0, (), b""
        if code == ABI["FILES_SMART"]:
            self.smart_calls.append(data)
            attrs, limits = bytearray(512), bytearray(512)
            for i in range(16):
                entry = struct.pack("<BHBB6sB", i + 1, 0, 100, 92, bytes([42 + i, 0, 0, 0, 0, 0]), 0)
                attrs[2 + 12 * i:14 + 12 * i] = entry
                at = 2 + 12 * (15 - i)
                limits[at:at + 2] = bytes([i + 1, 10 + i])
            return 0, (), struct.pack("<3I512s512s", self.smart_state, self.health, 1, attrs, limits)
        if code == ABI["FILES_OPEN"]:
            if arg & ABI["FILES_NEW"] and data.decode() in self.files:
                return ABI["OS_E_EXISTS"], (), b""
        if code == ABI["FILES_SYNC"]:
            self.syncs.append(self.open_files[arg])
            return 0, (), b""
        if code == ABI["FILES_AUDIT_START"]:
            self.starts.append((data, arg))
            return self.fail_start, (self.token,), b""
        if code == ABI["FILES_FORMAT_PREPARE"]:
            label = struct.pack("<3I", *request.arg[1:]).rstrip(b"\0")
            self.prepared.append((data, arg, label, request.client))
            return 0, (self.ticket,), b""
        if code == ABI["FILES_FORMAT_START"]:
            self.started.append((data, arg, request.client))
            self.starts.append((data, ABI["FILES_AUDIT_FORMAT"]))
            return 0, (self.token,), b""
        if code in (ABI["FILES_AUDIT_CANCEL"], ABI["FILES_AUDIT_POLL"]):
            if arg != self.token or data != self.starts[-1][0]:
                return ABI["OS_E_BAD_HANDLE"], (), b""
            if code == ABI["FILES_AUDIT_CANCEL"]:
                self.cancelled.append((data, arg))
                return 0, (), b""
            if self.cancelled:
                self.after_stop += 1
            stopped = self.after_stop >= 2
            done = int(self.finish or stopped)
            flags = self.starts[-1][1]
            system = ABI["FILES_EXFAT" if data == b"/usb" else "FILES_FAT32"]
            phase = 3
            if flags == ABI["FILES_AUDIT_FORMAT"]:
                path, system, label, owner = self.prepared[-1]
                if self.started[-1] != (path, self.ticket, owner) or request.client != owner:
                    return ABI["OS_E_BAD_HANDLE"], (), b""
                phase = self.stage
                if done:
                    self.volumes[2] = (b"usb", label, system, 0)
            status = ABI["OS_E_STOPPED"] if stopped else 0
            fixed = int(done and flags == ABI["FILES_AUDIT_REPAIR"])
            audit = dict(status=status, done=done, phase=7 if done else phase, permille=1000 if self.finish else 250,
                         elapsed_ms=4000, read_kb=2048, total_sectors=16384, sector_size=512, cluster_size=4096,
                         clusters=2048, free=1031, files=102, dirs=3, fsinfo=1031, fixed=fixed, system=system,
                         complete=int(self.finish), flags=flags, bytes_lo=5678, first_bad=0xFFFFFFFF, first_issue=0xFFFFFFFF)
            if flags == ABI["FILES_AUDIT_SURFACE"]:
                audit.update(phase=7 if done else 5, scanned=16384 if self.finish else 4096,
                             unreadable=2, first_bad=128, last_bad=2356, retries=3, max_ms=116)
            if flags == ABI["FILES_AUDIT_SURFACE"] | ABI["FILES_AUDIT_SAMPLE"]:
                plan = min(self.sample_total, 32768)
                scanned = plan if self.finish else plan // 4
                audit.update(phase=7 if done else 5, scanned=scanned, total_sectors=self.sample_total, read_kb=scanned // 2, max_ms=116)
            return 0, (), RESULT.pack(*(audit.get(field, 0) for field in FIELDS))
        return super().answer(request, data)


class Window(unittest.TestCase):
    def open(self):
        self.desktop = screen.WindowTest()
        self.desktop.setUp()
        self.addCleanup(self.desktop.tearDown)
        self.desktop.settings.put("shell.language", "en")
        self.keys = self.desktop.keyboard
        self.tang = self.desktop.tang
        app = Module("checkdisk", folder=OS_ROOT / "apps" / "checkdisk")
        self.addCleanup(app.stop)
        self.wait("Quick check", "Start check", "/evo", "/usb")

    def wait(self, *text):
        end = time.monotonic() + 8
        while time.monotonic() < end:
            lines = "\n".join(self.tang.lines())
            if all("".join(word.split()) in "".join(lines.split()) for word in text):
                return lines
            time.sleep(0.02)
        self.fail(f"Не дождались {text}\n{lines}")

    def click(self, text):
        self.wait(text)
        x, y = self.tang.where(text)
        self.desktop.hand.click(x + 4, y + 4)

    def format_usb(self):
        self.click("Format")
        self.wait("Formatting unavailable")
        self.click("/usb")
        self.wait("New file system", "Volume label", "Continue")

    def erase_usb(self):
        self.keys.type("/usb")
        self.wait("Select Erase")
        self.keys.press("\t")
        self.keys.press("\t")
        self.keys.press("\r")


class CheckDiskTest(Window):
    def setUp(self):
        screen.host.forget()
        self.files = AuditFiles()
        self.addCleanup(self.files.stop)
        self.open()

    def test_quick_report_and_save(self):
        self.assertNotIn("/sys", self.wait("Quick check"))
        self.assertNotIn("/tmp", self.wait("Quick check"))
        self.files.finish = True
        self.keys.press("\r")
        self.wait("No issues found", "Sector bytes")
        self.assertEqual(self.files.starts, [(b"/evo", 0)])
        self.keys.press("end")
        self.wait("FSInfo", "1031")
        self.keys.press("s", ABI["INPUT_CTRL"])
        self.wait("Full path")
        self.files.files["/data/out.txt"] = b"old"
        self.keys.type("/data/out.txt\r")
        self.wait("File already exists")
        self.assertEqual(self.files.files["/data/out.txt"], b"old")
        self.keys.press("a", ABI["INPUT_CTRL"])
        self.keys.type("/data/test.txt\r")
        self.wait("Saved")
        self.assertEqual(self.files.syncs, ["/data/test.txt"])
        report = self.files.files["/data/test.txt"].decode()
        self.assertIn("CheckDisk  /evo  FAT32", report)
        self.assertIn("Clusters", report)
        self.assertIn("FSInfo  1031", report)
        self.assertFalse(self.files.open_files)

    def test_full_progress_and_cancel(self):
        self.keys.press("down")
        self.wait("Read only")
        self.keys.press("right")
        self.keys.press("\r")
        self.wait("Files and folders", "25.0 %", "512 KB/s", "00:00:12")
        self.assertEqual(self.files.starts, [(b"/usb", ABI["FILES_AUDIT_FULL"])])
        self.keys.press("esc")
        self.wait("Check cancelled", "exFAT")
        self.assertEqual(self.files.cancelled, [(b"/usb", self.files.token)])
        self.assertEqual(self.files.after_stop, 2)

    def test_read_only_never_offers_repair(self):
        self.keys.press("down")
        self.wait("Read only")
        self.keys.press("left")
        self.click("Repair")
        self.files.finish = True
        self.keys.press("\r")
        self.wait("No issues found")
        self.assertEqual(self.files.starts, [(b"/usb", ABI["FILES_AUDIT_FULL"])])

    def test_volume_changed_during_confirmation(self):
        self.keys.press("left")
        self.keys.press("\r")
        self.wait("Allow changes")
        self.files.volumes[1] = (b"evo", b"OTHER", ABI["FILES_FAT32"], 0)
        self.keys.press("\t")
        self.keys.press("\r")
        self.wait("Media removed or changed")
        self.assertFalse(self.files.starts)

    def test_repair_requires_consent(self):
        self.keys.press("left")
        self.wait("Continue")
        self.keys.press("\r")
        self.wait("Allow changes", "Back up")
        self.keys.press("\r")
        self.wait("Start check")
        self.assertFalse(self.files.starts)
        self.click("Repair")
        self.click("Continue")
        self.wait("Allow changes")
        self.assertFalse(self.files.starts)
        self.files.finish = True
        self.keys.press("\t")
        self.keys.press("\r")
        self.wait("Counter repaired")
        self.assertEqual(self.files.starts, [(b"/evo", ABI["FILES_AUDIT_REPAIR"])])

    def test_languages_refresh_and_busy(self):
        self.desktop.settings.put("shell.language", "ru")
        self.wait("Быстрая проверка", "Проверить")
        self.files.fail_start = ABI["OS_E_BUSY"]
        self.keys.press("\r")
        self.wait("Том занят")
        self.desktop.settings.put("shell.language", "it")
        self.wait("Volume occupato", "Verifica rapida")
        self.files.volumes.clear()
        self.keys.press("f5")
        self.wait("Volume non disponibile")
        self.assertEqual(len(self.files.starts), 1)

    def test_busy_process_activity_and_language(self):
        self.files.fail_start = ABI["OS_E_BUSY"]
        self.files.blocker = (18, ABI["FILES_BUSY_SURFACE"], 123, b"console")
        self.keys.press("\r")
        self.wait("console (PID 18)", "Surface test, 12%")
        self.desktop.settings.put("shell.language", "ru")
        self.wait("console (PID 18)", "Проверка поверхности, 12%")
        self.desktop.settings.put("shell.language", "it")
        self.wait("Test della superficie, 12%")
        self.files.blocker = (9, ABI["FILES_BUSY_READ"], 0, b"video")
        self.keys.press("\r")
        current = self.wait("video (PID 9)", "File aperto in lettura")
        self.assertNotIn("console", current)
        self.files.blocker = None
        self.keys.press("\r")
        self.assertNotIn("PID 9", self.wait("Volume occupato"))

    def test_smart_attributes_scroll_status_and_save(self):
        self.keys.press("\t", ABI["INPUT_CTRL"])
        self.wait("Drive health", "Read S.M.A.R.T.")
        self.assertFalse(self.files.smart_calls)
        self.keys.press("\r")
        self.wait("Drive reports no failure", "00000000002A")
        self.keys.press("end")
        self.wait("000000000039", "RAW values depend")
        self.keys.press("s", ABI["INPUT_CTRL"])
        self.wait("Full path")
        self.keys.type("/data/smart.txt\r")
        self.wait("Saved")
        report = self.files.files["/data/smart.txt"].decode()
        self.assertIn("CheckDisk  /evo  S.M.A.R.T.", report)
        self.assertIn("016 100 92 25 000000000039", " ".join(report.split()))
        for state, health, wording in [
            ("READY", "FAIL", "Drive predicts failure"),
            ("READY", "UNKNOWN", "Overall status unknown"),
            ("DISABLED", "UNKNOWN", "disabled on drive"),
            ("UNSUPPORTED", "UNKNOWN", "not supported"),
            ("LEGACY", "UNKNOWN", "Requires OS.SPG"),
        ]:
            self.keys.press("esc")
            self.wait("Drive health")
            self.files.smart_state, self.files.health = ABI["BLOCK_SMART_" + state], ABI["BLOCK_HEALTH_" + health]
            self.keys.press("\r")
            lines = self.wait(wording)
            self.assertNotIn("no failure", lines)
        self.assertEqual(self.files.smart_calls, [b"/evo"] * 6)
        self.assertFalse(self.files.starts)

    def test_surface_on_read_only_drive_can_be_cancelled(self):
        self.click("Surface")
        self.wait("Whole drive test", "Start test", "Read only")
        self.click("/usb")
        self.wait("USB")
        self.click("Start test")
        self.wait("LBA 4095", "4096 / 16384", "512 KB/s", "2356", "116 ms", "00:00:12")
        self.assertEqual(self.files.starts, [(b"/usb", ABI["FILES_AUDIT_SURFACE"])])
        self.keys.press("esc")
        self.wait("Cancelled", "Whole disk", "First bad LBA")
        self.assertEqual(self.files.cancelled, [(b"/usb", self.files.token)])
        self.assertEqual(self.files.after_stop, 2)
        self.keys.press("esc")
        self.wait("Start test")
        self.keys.press("f5")
        self.wait("Whole drive test")

    def test_quick_surface_progress_and_save(self):
        self.click("Surface")
        self.wait("Whole drive test", "Quick test", "512 blocks of 32 KiB")
        self.click("Quick test")
        self.wait("start and end of the drive", "only to the sectors tested")
        self.click("/usb")
        self.wait("USB", "start and end")
        self.click("Start test")
        progress = self.wait("Reading sample", "8192 / 32768", "25.0 %", "00:00:12")
        self.assertNotIn("LBA 8191", progress)  # номер сектора при разреженном чтении неизвестен
        self.assertEqual(self.files.starts, [(b"/usb", ABI["FILES_AUDIT_SURFACE"] | ABI["FILES_AUDIT_SAMPLE"])])
        self.files.finish = True
        lines = self.wait("Quick test complete", "32768 / 7831152", "All sampled sectors read", "Coverage", "0.41%")
        self.assertNotIn("Incomplete check", lines)
        self.assertNotIn("All sectors read", lines)
        self.keys.press("s", ABI["INPUT_CTRL"])
        self.wait("Full path")
        self.keys.type("/data/sample.txt\r")
        self.wait("Saved")
        report = self.files.files["/data/sample.txt"].decode()
        self.assertIn("CheckDisk  /usb  Quick surface test", report)
        self.assertIn("All sampled sectors read", report)
        self.assertIn("Coverage  0.41%", report)
        self.assertIn("Sectors tested  32768", report)
        self.assertIn("Total sectors  7831152", report)
        self.assertNotIn("All sectors read", report)
        self.assertNotIn("Whole disk", report)

    def test_quick_surface_keys_and_cancel(self):
        self.keys.press("\t", ABI["INPUT_CTRL"])
        self.wait("Drive health")
        self.keys.press("\t", ABI["INPUT_CTRL"])
        self.wait("This may take hours")
        self.keys.press("right")
        self.wait("start and end")
        self.keys.press("left")
        self.wait("This may take hours")
        self.keys.press("right")
        self.wait("start and end")
        self.assertFalse(self.files.starts)
        self.keys.press("\r")
        self.wait("Reading sample", "25.0 %")
        self.keys.press("esc")
        lines = self.wait("Cancelled", "Quick surface test", "8192 / 7831152")
        self.assertNotIn("Quick test complete", lines)
        self.assertEqual(self.files.cancelled, [(b"/evo", self.files.token)])
        self.keys.press("esc")
        self.wait("start and end")
        self.keys.press("esc")
        self.wait("Quick check")
        self.click("Surface")
        self.wait("This may take hours")  # при входе на вкладку по умолчанию полный тест

    def test_quick_surface_busy_and_small_disk(self):
        self.click("Surface")
        self.click("Quick test")
        self.wait("start and end")
        self.files.fail_start = ABI["OS_E_BUSY"]
        self.files.blocker = (18, ABI["FILES_BUSY_READ"], 0, b"video")
        self.keys.press("\r")
        self.wait("video (PID 18)", "File open for reading")
        self.files.fail_start = 0
        self.files.sample_total = 16384
        self.files.finish = True
        self.keys.press("\r")
        lines = self.wait("Quick test complete", "All sampled sectors read", "16384 / 16384", "100.00%")
        self.assertNotIn("All sectors read", lines)
        self.keys.press("esc")
        self.wait("start and end")
        self.desktop.settings.put("shell.language", "ru")
        self.wait("Полный тест", "Быстрый тест", "512 участков по 32 КиБ", "начало и конец диска")
        self.desktop.settings.put("shell.language", "it")
        self.wait("Test completo", "Test rapido", "512 blocchi da 32 KiB", "fine del disco")

    def test_physical_tabs_also_offer_fat16(self):
        self.click("S.M.A.R.T.")
        self.wait("Drive health", "/tmp")
        self.click("/tmp")
        self.keys.press("\r")
        self.wait("Drive reports no failure")
        self.assertEqual(self.files.smart_calls, [b"/tmp"])
        self.keys.press("esc")
        self.wait("Drive health")
        self.keys.press("\t", ABI["INPUT_CTRL"])
        self.wait("Whole drive test", "FAT16")
        self.files.finish = True
        self.keys.press("\r")
        self.wait("Unreadable sectors found", "Last bad LBA", "2356")
        self.assertEqual(self.files.starts, [(b"/tmp", ABI["FILES_AUDIT_SURFACE"])])


class FormatTest(Window):
    def setUp(self):
        screen.host.forget()
        self.files = AuditFiles()
        self.addCleanup(self.files.stop)
        self.files.volumes[2] = (b"usb", b"OLD", ABI["FILES_EXFAT"], 0)
        self.open()

    def test_boot_partitions_and_read_only(self):
        self.files.volumes += [(b"evo-p2", b"MORE", ABI["FILES_FAT32"], 0),
                               (b"ro", b"RO", ABI["FILES_EXFAT"], ABI["FILES_VOLUME_READ_ONLY"])]
        self.keys.press("f5")
        self.wait("/evo-p2", "/ro")
        self.keys.press("\t", ABI["INPUT_CTRL"] | ABI["INPUT_SHIFT"])
        self.wait("Formatting unavailable", "protected")
        self.keys.press("\r")
        self.click("/evo-p2")
        self.wait("Formatting unavailable", "MORE")
        self.keys.press("\r")
        self.click("/ro")
        self.wait("Formatting unavailable", "Read only")
        self.keys.press("\r")
        self.keys.press("\t", ABI["INPUT_CTRL"])
        self.wait("Quick check")
        self.assertFalse(self.files.prepared)
        self.assertFalse(self.files.started)

    def test_invalid_labels_and_expiry(self):
        self.format_usb()
        self.click("Volume label")
        for label in ["ABC*", " ABC", "abc ", "ABВ", "abcdefghijkl"]:
            self.keys.press("a", ABI["INPUT_CTRL"])
            self.keys.type(label + "\r")
            self.wait("Invalid label")
            self.assertFalse(self.files.prepared)
        self.keys.press("a", ABI["INPUT_CTRL"])
        self.keys.type("abc-12_3 xy\r")
        self.wait("Delete all files", "ABC-12_3 XY")
        self.assertEqual(self.files.prepared[-1][:3], (b"/usb", ABI["FILES_EXFAT"], b"ABC-12_3 XY"))
        self.keys.type("/usb")
        self.wait("Select Erase")
        screen.host.advance(121000)
        self.wait("Time expired")
        self.click("Erase")
        self.keys.press("esc")
        self.wait("New file system")
        self.assertFalse(self.files.started)

    def test_exact_name_same_connection_no_cancel_and_refresh(self):
        self.format_usb()
        self.keys.press("right")
        self.click("Volume label")
        self.keys.type("my drive\r")
        self.wait("Delete all files", "MY DRIVE", "Pasting is disabled")
        self.keys.press("\r")
        self.wait("New file system")
        self.assertFalse(self.files.started)
        self.click("Continue")
        self.wait("Delete all files")
        for wrong in ("usb", "/USB", "/usb "):
            self.keys.press("a", ABI["INPUT_CTRL"])
            self.keys.type(wrong)
            self.wait("does not match")
            self.click("Erase")
            self.assertFalse(self.files.started)
        self.keys.press("a", ABI["INPUT_CTRL"])
        self.erase_usb()
        self.wait("Formatting", "Keep the drive connected until")
        self.assertEqual(len(self.files.prepared), 2)
        self.assertEqual(self.files.prepared[-1][:3], (b"/usb", ABI["FILES_FAT32"], b"MY DRIVE"))
        self.assertEqual(self.files.started, [(b"/usb", self.files.ticket, self.files.prepared[-1][-1])])
        self.keys.press("esc")
        self.desktop.shell()
        self.addCleanup(self.desktop.doCleanups)
        shell, desk = self.desktop.shell_client, self.desktop.shell_desk
        number = shell.call(desk, ABI["SCREEN_LIST"], 0, room=128)[0][0]
        shell.call(desk, ABI["SCREEN_SHUT"], number)
        self.files.stage = 3
        self.wait("Files and folders")
        self.files.finish = True
        self.wait("Volume formatted and verified")
        self.assertFalse(self.files.cancelled)
        self.keys.press("esc")
        self.wait("Quick check", "MY DRIVE")


class ImageTest(Window):
    def test_quick_surface_includes_last_sector_of_physical_disk(self):
        fs = bench.FilesTest()
        fs.setUp()
        self.addCleanup(fs.tearDown)
        volume = bench.images.make("fat32", blocks=12000, small_fat32=True)
        before = bytes(bench.images.mbr(65536, [(12, 2048, volume)]))
        evo = fs.insert(before, flags=ABI["BLOCK_FLAG_READ_ONLY"])
        fs.insert(volume, name="usb")
        self.open()
        self.click("Surface")
        self.click("Quick test")
        self.wait("start and end")
        evo.set(bad_block=65535)
        self.keys.press("\r")
        self.wait("Unreadable sectors found", "Quick surface test", "32768 / 65536", "50.00%", "65535")
        self.assertEqual(evo.counts()["writes"], 0)
        self.assertTrue(evo.image() == before)

    def test_surface_reads_even_outside_the_selected_partition_without_writing(self):
        fs = bench.FilesTest()
        fs.setUp()
        self.addCleanup(fs.tearDown)
        first = bench.images.make("fat32", blocks=12000, small_fat32=True)
        second = bench.images.make("exfat", blocks=8192, cluster=1)
        before = bytes(bench.images.mbr(25000, [(12, 63, first), (7, 12500, second)]))
        evo = fs.insert(before, flags=ABI["BLOCK_FLAG_READ_ONLY"])
        fs.insert(second, name="usb")
        self.open()
        self.click("S.M.A.R.T.")
        self.wait("Drive health")
        self.click("/evo-p2")
        self.keys.press("\r")
        self.wait("S.M.A.R.T. not supported", "/evo-p2")
        self.keys.press("esc")
        self.wait("Drive health")
        self.click("Surface")
        self.wait("Start test", "/evo-p2")
        evo.set(bad_block=21987)  # после обоих разделов
        self.keys.press("\r")
        self.wait("Unreadable sectors found", "25000", "21987")
        self.keys.press("s", ABI["INPUT_CTRL"])
        self.wait("Full path")
        self.keys.type("/usb/surface.txt\r")
        self.wait("Saved")
        report = fs.app.get("/usb/surface.txt").decode()
        self.assertIn("CheckDisk  /evo-p2  Whole disk", report)
        self.assertIn("Sectors tested  25000", report)
        self.assertIn("First bad LBA  21987", report)
        self.assertIn("Last bad LBA  21987", report)
        self.assertEqual(evo.counts()["writes"], 0)
        self.assertTrue(evo.image() == before)

    def test_format_usb_then_verify_from_image(self):
        fs = bench.FilesTest()
        fs.setUp()
        self.addCleanup(fs.tearDown)
        boot = bench.images.make("exfat", {"KEEP": b"data"}, blocks=8192, cluster=1)
        evo = fs.insert(boot)
        old = bench.images.make("fat32", {"OLD": b"gone"}, label="OLD")
        usb = fs.insert(old, name="usb")
        self.open()
        self.format_usb()
        self.keys.press("right")
        self.keys.press("\r")
        self.wait("Delete all files", "No label")
        self.assertEqual(usb.counts()["writes"], 0)
        self.keys.press("esc")
        self.wait("Volume label")
        self.click("Volume label")
        self.keys.type("new-card\r")
        self.wait("Delete all files", "NEW-CARD")
        self.assertTrue(usb.image() == old)
        self.erase_usb()
        self.wait("Volume formatted and verified")
        volume = fs.app.volumes()["usb"]
        self.assertEqual((volume["system"], volume["label"]), (ABI["FILES_EXFAT"], "NEW-CARD"))
        self.assertEqual(fs.sound(usb.image()).files(), {})
        self.keys.press("esc")
        self.wait("Quick check", "NEW-CARD")
        self.click("Format")
        self.wait("Volume label")
        self.keys.press("left")
        self.click("Volume label")
        self.keys.type("archive\r")
        self.wait("Delete all files", "ARCHIVE")
        self.erase_usb()
        self.wait("Volume formatted and verified")
        volume = fs.app.volumes()["usb"]
        self.assertEqual((volume["system"], volume["label"]), (ABI["FILES_FAT32"], "ARCHIVE"))
        self.assertEqual(fs.sound(usb.image()).files(), {})
        self.assertTrue(evo.image() == boot)
        self.assertEqual(evo.counts()["writes"], 0)

    def test_check_repair_and_save_on_another_disk(self):
        # Настоящие files и CheckDisk. Храним неверное значение в FSInfo, чтобы увидеть
        # и предупреждение без записи, и точное исправление после согласия.
        fs = bench.FilesTest()
        fs.setUp()
        self.addCleanup(fs.tearDown)
        before = bench.images.make("fat32", {"old.txt": b"data"}, free_count=12345)
        evo = fs.insert(before, later=True)
        fs.insert(bench.images.make("exfat", {}, blocks=8192, cluster=1), name="usb")
        self.open()
        self.click("/evo")
        self.keys.press("\r")
        self.wait("Issues found", "FSInfo", "12345", "FAT count")
        self.assertEqual(evo.counts()["writes"], 0)
        self.keys.press("esc")
        self.wait("Quick check")
        self.keys.press("left")
        self.keys.press("\r")
        self.wait("Allow changes")
        self.assertEqual(evo.counts()["writes"], 0)
        self.keys.press("\t")
        self.keys.press("\r")
        self.wait("Counter repaired")
        expected = bytearray(before)
        struct.pack_into("<I", expected, 512 + 488, fs.sound(before).free)
        self.assertTrue(evo.image() == expected)
        self.keys.press("s", ABI["INPUT_CTRL"])
        self.wait("Full path", "/usb/CheckDisk")
        self.keys.type("/usb/result.txt\r")
        self.wait("Saved")
        saved = fs.app.get("/usb/result.txt")
        self.assertIn(b"Counter repaired", saved)
        self.assertIn(f"FSInfo  12345 -> {fs.sound(before).free}".encode(), saved)
        self.assertTrue(evo.image() == expected)


if __name__ == "__main__":
    unittest.main()
