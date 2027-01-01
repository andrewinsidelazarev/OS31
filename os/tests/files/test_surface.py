"""Диагностика физического диска, включая сектора вне выбранного тома."""
import struct
import time

from bench import ABI, Disk, E, F, FilesTest, images
from audit_support import finish, poll, start


SAMPLE = F["AUDIT_SURFACE"] | F["AUDIT_SAMPLE"]


def sample(app, name="/evo"):
    return app.path("AUDIT_START", name, SAMPLE)[0][0]


def surface(app, name="/evo"):
    return app.path("AUDIT_START", name, F["AUDIT_SURFACE"])[0][0]


class SurfaceTest(FilesTest):
    def test_device_not_volume(self):
        part = images.make("exfat", blocks=8192)
        raw = bytes(images.mbr(18013, [(7, 64, part), (7, 9000, part)]))
        disk = self.insert(raw, flags=ABI["BLOCK_FLAG_READ_ONLY"])
        name = "/evo-p2"
        reader = self.program(rights="files")
        for bad in (0, 100, 8999, 18012, -1):
            with self.subTest(bad=bad):
                disk.set(bad_block=bad)
                r = finish(reader, surface(reader, name), name)
                self.assertEqual((r.status, r.done, r.complete, r.scanned, r.total_sectors), (0, 1, 1, 18013, 18013), r)
                expected = int(bad >= 0)
                self.assertEqual((r.unreadable, r.retries, r.errors), (expected,) * 3)
                self.assertEqual((r.first_bad, r.last_bad), (bad & 0xFFFFFFFF,) * 2)
                self.assertEqual((r.flags, r.permille, r.fixed), (F["AUDIT_SURFACE"], 1000, 0))
        self.assertEqual(disk.counts()["writes"], 0)
        self.assertEqual(disk.image(), raw)

    def test_retry_and_stop(self):
        disk = self.insert(images.make("fat16"))
        disk.set(fail_reads=1)
        r = finish(self.app, surface(self.app))
        self.assertEqual((r.status, r.scanned, r.retries, r.unreadable, r.warnings), (0, disk.blocks, 1, 0, 1), r)
        disk.set(delay_ms=5)
        token = surface(self.app)
        self.app.path("AUDIT_CANCEL", "/evo", token)
        r = finish(self.app, token)
        self.assertEqual((r.status, r.complete), (E["STOPPED"], 0))
        self.assertLess(r.scanned, disk.blocks)
        self.assertEqual(disk.counts()["writes"], 0)

    def test_rights_and_legacy_poll(self):
        disk = self.insert(images.make("exfat", blocks=8192))
        for flag in (F["AUDIT_FULL"], F["AUDIT_REPAIR"], F["AUDIT_FORMAT"]):
            self.refuse("BAD_VALUE", self.app.path, "AUDIT_START", "/evo", F["AUDIT_SURFACE"] | flag)
        stranger = self.program(rights="")
        self.refuse("DENIED", surface, stranger)
        self.refuse("DENIED", stranger.path, "SMART", "/evo", room=1036)
        self.refuse("BAD_VALUE", self.app.path, "SMART", "/evo/data", room=1036)
        self.refuse("TOO_BIG", self.app.path, "SMART", "/evo", room=1035)
        self.assertEqual(self.app.path("SMART", "/evo", room=1036)[1], bytes(1036))
        token = start(self.app)
        r = finish(self.app, token)
        self.assertEqual(r.errors, 0)
        data = self.app.path("AUDIT_POLL", "/evo", token, room=156)[1]
        self.assertEqual(len(data), 156)
        self.assertEqual(struct.unpack_from("<4I", data), (0, 1, 7, 1000))
        self.assertEqual(disk.counts()["writes"], 0)

    def test_removed(self):
        disk = self.insert(images.make("fat12"))
        disk.set(vanish_after=5)
        r = finish(self.app, surface(self.app))
        self.assertEqual((r.status, r.complete, r.unreadable), (E["NO_MEDIA"], 0, 0))
        self.assertLess(r.scanned, disk.blocks)
        self.assertEqual(disk.counts()["writes"], 0)


class SampleTest(FilesTest):
    def test_physical_positions_and_gaps(self):
        # При таком размере начинаем с LBA 0, 128, 256, …, 511*128.
        # Середина выборки и конец лежат уже за обоими разделами.
        sectors = 511 * 128 + 64
        part = images.make("exfat", blocks=8192)
        raw = bytes(images.mbr(sectors, [(7, 64, part), (7, 9000, part)]))
        disk = self.insert(raw, flags=ABI["BLOCK_FLAG_READ_ONLY"])
        name = "/evo-p2"
        reader = self.program(rights="files")
        for bad in (0, 256 * 128 + 17, sectors - 1):
            with self.subTest(bad=bad):
                disk.set(bad_block=bad)
                r = finish(reader, sample(reader, name), name)
                self.assertEqual((r.status, r.done, r.complete, r.permille, r.flags), (0, 1, 1, 1000, SAMPLE), r)
                self.assertEqual((r.scanned, r.total_sectors, r.read_kb), (32768, sectors, 16383))
                self.assertEqual((r.unreadable, r.retries, r.errors, r.fixed), (1, 1, 1, 0))
                self.assertEqual((r.first_bad, r.last_bad), (bad, bad))

        # Сектор сразу за концом среднего участка виден только при полном чтении.
        bad = 256 * 128 + 64
        disk.set(bad_block=bad)
        before = disk.counts()
        quick = finish(reader, sample(reader, name), name)
        after = disk.counts()
        self.assertEqual((after["reads"] - before["reads"], after["read_blocks"] - before["read_blocks"]), (512, 32768))
        self.assertEqual((quick.status, quick.complete, quick.errors, quick.retries, quick.unreadable), (0, 1, 0, 0, 0))
        self.assertEqual((quick.scanned, quick.read_kb, quick.first_bad, quick.last_bad), (32768, 16384, 0xFFFFFFFF, 0xFFFFFFFF))
        full = finish(reader, surface(reader, name), name)
        self.assertEqual((full.status, full.complete, full.scanned, full.total_sectors), (0, 1, sectors, sectors))
        self.assertEqual((full.unreadable, full.first_bad, full.last_bad), (1, bad, bad))
        self.assertEqual(disk.counts()["writes"], 0)
        self.assertEqual(disk.image(), raw)

    def test_small_disk_and_sample_limit(self):
        # Неполный последний участок, ровно 16 МиБ, на сектор больше и сектор в 4 КиБ.
        for sectors, size in ((8193, 512), (32768, 512), (32769, 512), (8193, 4096)):
            with self.subTest(sectors=sectors, size=size):
                disk = self.insert(images.make("exfat", blocks=sectors, block_size=size), block_size=size)
                planned = min(sectors, 16 * 1024 * 1024 // size)
                disk.set(bad_block=sectors - 1)
                r = finish(self.app, sample(self.app))
                self.assertEqual((r.status, r.done, r.complete, r.permille), (0, 1, 1, 1000), r)
                self.assertEqual((r.total_sectors, r.sector_size, r.scanned), (sectors, size, planned))
                self.assertEqual((r.unreadable, r.first_bad, r.last_bad), (1, sectors - 1, sectors - 1))
                self.assertEqual(r.read_kb, (planned - 1) * size // 1024)
                self.assertEqual(disk.counts()["writes"], 0)
                self.detach("evo")

    def test_large_disk_progress_and_stop(self):
        # Для вычисления позиции последних участков 32-разрядного произведения недостаточно.
        sectors = (1 << 24) + 77
        disk = Disk(sectors, kept=8192)
        disk.load(images.make("exfat", blocks=sectors, cluster=256, kept=disk.kept))
        self.attach("evo", disk)
        self.wait_ready("evo")
        disk.set(bad_block=sectors - 1)
        r = finish(self.app, sample(self.app))
        self.assertEqual((r.status, r.complete, r.scanned, r.unreadable, r.first_bad), (0, 1, 32768, 1, sectors - 1))
        disk.set(bad_block=-1, delay_ms=3)
        token = sample(self.app)
        end = time.monotonic() + 5
        while True:
            r = poll(self.app, token)
            if r.scanned >= 1024 or r.done:
                break
            self.assertLess(time.monotonic(), end, r)
            time.sleep(.005)
        self.assertEqual((r.done, r.phase, r.total_sectors), (0, 5, sectors))
        self.assertEqual((r.read_kb, r.permille), (r.scanned // 2, r.scanned * 1000 // 32768))
        self.app.path("AUDIT_CANCEL", "/evo", token)
        stopped = finish(self.app, token)
        self.assertEqual((stopped.status, stopped.done, stopped.complete), (E["STOPPED"], 1, 0))
        self.assertLessEqual(r.scanned, stopped.scanned)
        self.assertLess(stopped.scanned, 32768)
        self.assertLess(stopped.permille, 1000)
        self.assertEqual(disk.counts()["writes"], 0)

    def test_flags_and_retry(self):
        disk = self.insert(images.make("exfat", blocks=40000))
        self.refuse("DENIED", sample, self.program(rights=""))
        self.refuse("BAD_VALUE", self.app.path, "AUDIT_START", "/evo", F["AUDIT_SAMPLE"])
        for flag in (F["AUDIT_FULL"], F["AUDIT_REPAIR"], F["AUDIT_FORMAT"], 0x80000000):
            for mode in (F["AUDIT_SAMPLE"], SAMPLE):
                self.refuse("BAD_VALUE", self.app.path, "AUDIT_START", "/evo", mode | flag)
        disk.set(fail_reads=1)
        r = finish(self.app, sample(self.app))
        self.assertEqual((r.status, r.complete, r.scanned, r.read_kb), (0, 1, 32768, 16384))
        self.assertEqual((r.retries, r.warnings, r.unreadable, r.errors), (1, 1, 0, 0))
        self.assertEqual(disk.counts()["writes"], 0)
