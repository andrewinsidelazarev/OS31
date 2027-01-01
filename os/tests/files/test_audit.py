"""CheckDisk с настоящей службой files. Только образы в памяти, включая испорченные."""
import struct
import time

from bench import ABI, E, F, FilesTest, OsError, images
from audit_support import audit, finish, poll, start


def make(tree=None, **options):
    return bytearray(images.make("fat32", tree, **({"blocks": 12000, "small_fat32": True} | options)))


def number(disk, offset):
    return struct.unpack_from("<I", disk, offset)[0]


def root(disk):
    return (32 + 2 * number(disk, 36)) * 512


def link(disk, cluster, value, copies=(0, 1)):
    for copy in copies:
        struct.pack_into("<I", disk, (32 + copy * number(disk, 36)) * 512 + 4 * cluster, value)


class FatAuditTest(FilesTest):
    def inspect(self, data, repair=False, block=512):
        before = bytes(data)
        disk = self.insert(before, block_size=block)
        try:
            r = audit(self.app, repair=repair)
            self.assertEqual((r.status, r.done, r.system, r.phase, r.permille), (0, 1, F["FAT32"], 7, 1000), r)
            self.assertEqual(r.fixed, 0)
            self.assertEqual(disk.counts()["writes"], 0)
            self.assertEqual(disk.image(), before)
            return r
        finally:
            self.detach("evo")

    def test_fragmented_folders_and_names(self):
        tree = {"Сцена": {"Пример": {f"Картинка {n}.bmp": b"x" * (n * 113) for n in range(40)}},
                "x": {}, "Я" * 255: b"text"}
        for block, spc, copies in ((512, 1, 2), (4096, 2, 1)):
            with self.subTest(block=block, copies=copies):
                raw = make(tree, label="КАРТА", scatter=7, fats=copies, cluster=spc, block_size=block)
                r = self.inspect(raw, repair=True, block=block)
                self.assertEqual((r.complete, r.errors, r.warnings, r.dirs, r.files), (1, 0, 0, 4, 41), r)
                self.assertEqual((r.free, r.cluster_size, r.bytes_lo), (number(raw, block + 488), block * spc, 4 + 780 * 113))

    def test_wide_and_deep(self):
        tree = {"END": b"!"}
        for n in range(130):
            tree = {f"L{n}": tree}
        tree.update({f"SIDE{i}": {} for i in range(280)})
        r = self.inspect(make(tree))
        self.assertEqual((r.complete, r.errors, r.files, r.dirs), (1, 0, 1, 411), r)

    def test_repair_only_primary_count(self):
        for stale in (1, 0xFFFFFFFF):
            with self.subTest(stale=stale):
                raw = make({"A.BIN": b"xyz" * 2000}, blocks=80000, free_count=stale)
                disk = self.insert(bytes(raw))
                check = audit(self.app)
                self.assertEqual((check.fsinfo_errors, check.fsinfo), (int(stale != 0xFFFFFFFF), stale))
                self.assertEqual(check.errors, 0)
                self.assertEqual(check.free, self.sound(bytes(raw)).free)
                self.assertEqual(disk.image(), raw)
                r = audit(self.app, repair=True)
                self.assertEqual((r.status, r.fixed), (0, 1), r)
                struct.pack_into("<I", raw, 512 + 488, check.free)
                self.assertEqual(disk.image(), raw)
                self.assertEqual(self.app.space("/evo")[1], check.free // 2)
                self.detach("evo")
                self.attach("evo", disk)
                self.wait_ready("evo")
                clean = audit(self.app, repair=True)
                self.assertEqual((clean.errors, clean.warnings, clean.fixed, clean.fsinfo), (0, 0, 0, check.free))
                self.assertEqual(disk.counts()["writes"], 1)
                self.detach("evo")

    def test_boot_and_info_signatures(self):
        for pos in (6 * 512 + 67, 512, 512 + 484, 512 + 508):
            with self.subTest(pos=pos):
                raw = make(free_count=1)
                raw[pos] ^= 1
                r = self.inspect(raw, repair=True)
                self.assertEqual(r.boot_errors, 1, r)
                self.assertTrue(r.errors)

    def test_inactive_and_mirrored_fat(self):
        raw = make({"A": b"x"})
        link(raw, 3, 0, (0,))
        r = self.inspect(raw, repair=True)
        self.assertEqual((r.mismatch, r.first_issue), (1, 32 + number(raw, 36)), r)
        for offset in (0, 6 * 512):
            struct.pack_into("<H", raw, offset + 40, 0x81)
        r = self.inspect(raw)
        self.assertEqual((r.mismatch, r.complete, r.errors, r.files, r.warnings), (0, 1, 0, 1, 0), r)

    def test_no_repair_with_lost_bad_or_dirty(self):
        for key, value in (("bad", 0xFFFFFF7), ("lost", 0xFFFFFFF), ("dirty", 0)):
            with self.subTest(key=key):
                raw = make(free_count=3, dirty=not value)
                if value:
                    link(raw, 70, value)
                r = self.inspect(raw, repair=True)
                self.assertEqual(getattr(r, key), 1, r)
                self.assertEqual(r.fsinfo_errors, 1)

    def test_chain_damage(self):
        for key, value in (("cycles", 3), ("cross_links", 5), ("broken", 1), ("sizes", 0xFFFFFFF)):
            with self.subTest(key=key):
                raw = make({"A": b"A" * 800, "B": b"B"}, free_count=123)
                link(raw, 3, value)
                r = self.inspect(raw, repair=True)
                self.assertGreater(getattr(r, key), 0, r)
                self.assertGreater(r.errors, 0)
                if key != "sizes":
                    self.assertFalse(r.complete)
                    self.assertEqual(r.lost, 0)  # при незавершённом обходе о потерях не судим

    def test_name_checksum_and_invalid_entry(self):
        raw = make({"Длинное имя.txt": b"example"}, free_count=2)
        raw[root(raw) + 13] ^= 1
        self.assertGreater(self.inspect(raw, repair=True).names, 0)
        raw = make({"A": b"x"}, free_count=2)
        struct.pack_into("<H", raw, root(raw) + 26, 0x7FFF)
        self.assertGreater(self.inspect(raw, repair=True).broken, 0)

    def test_illegal_name_and_missing_dots(self):
        for ch in (0xD800, 0xDFFF, 47, 0, 0xFFFF):
            raw = make({"test.txt": b"data"})
            struct.pack_into("<H", raw, root(raw) + 1, ch)
            self.assertGreater(self.inspect(raw, repair=True).names, 0)
        raw = make({"DIR": {}})
        raw[root(raw) + 512 + 32] = 0xE5
        self.assertGreater(self.inspect(raw, repair=True).broken, 0)

    def test_created_by_service(self):
        disk = self.insert(bytes(make()))
        self.app.folder("/evo/Снимки")
        for n in range(20):
            self.app.put(f"/evo/Снимки/кадр {n}.bmp", bytes(n * 131))
        self.app.remove("/evo/Снимки/кадр 7.bmp")
        self.app.flush("/evo")
        before = disk.image()
        r = audit(self.app)
        self.assertEqual((r.files, r.dirs, r.errors, r.warnings, r.complete), (19, 2, 0, 0, 1), r)
        self.assertEqual(disk.image(), before)

    def test_unreadable_metadata(self):
        disk = self.insert(bytes(make(free_count=1)))
        disk.set(bad_block=43)
        for full in (False, True):
            r = audit(self.app, full=full, repair=True)
            self.assertEqual((r.status, r.first_bad, r.unreadable, r.fixed), (E["IO"], 43, 1, 0), r)
        self.assertEqual(disk.counts()["writes"], 0)

    def test_full_scan_bad_sector_on_second_partition(self):
        first, second = make(), make(free_count=1)
        raw = images.mbr(25000, [(12, 63, first), (12, 12500, second)])
        disk = self.insert(bytes(raw))
        disk.set(bad_block=12500 + 11998)
        r = audit(self.app, "/evo-p2", full=True, repair=True)
        self.assertEqual((r.status, r.total_sectors, r.unreadable, r.first_bad, r.fixed), (0, 12000, 1, 11998, 0), r)
        self.assertEqual(disk.image(), raw)
        disk.set(bad_block=1)  # за пределами тома
        r = audit(self.app, "/evo-p2", full=True, repair=True)
        self.assertEqual((r.status, r.unreadable, r.fixed), (0, 0, 1), r)
        struct.pack_into("<I", raw, (12500 + 1) * 512 + 488, r.free)
        self.assertEqual(disk.image(), raw)

    def test_repair_write_error(self):
        raw = make(free_count=1)
        disk = self.insert(bytes(raw))
        disk.set(fail_write_after=1)
        r = audit(self.app, repair=True)
        self.assertEqual((r.status, r.fixed), (E["IO"], 0), r)
        self.assertEqual(disk.image(), raw)

class AuditLockTest(FilesTest):
    def test_medium_replaced_before_repair(self):
        first = bytes(make(free_count=1))
        disk = self.insert(first)
        second = bytes(make({"NEW": b"new"}, free_count=1))
        disk.swap(second)
        self.refuse("CHANGED", start, self.app, repair=True)
        self.assertEqual(disk.image(), second)
        self.assertEqual(disk.counts()["writes"], 0)

    def test_rights_and_paths(self):
        disk = self.insert(bytes(make()), flags=ABI["BLOCK_FLAG_READ_ONLY"])
        self.refuse("DENIED", start, self.program(rights=""))
        reader = self.program(rights="files")
        self.refuse("DENIED", start, reader, repair=True)
        self.refuse("READ_ONLY", start, self.app, repair=True)
        self.refuse("BAD_VALUE", start, self.app, "/evo/file")
        self.refuse("BAD_VALUE", self.app.path, "AUDIT_START", "/evo", 4)
        self.refuse("NO_OPERATION", start, self.app, "/sys")
        self.assertEqual(audit(reader).errors, 0)
        self.assertEqual(disk.counts()["writes"], 0)

    def test_audit_locks_both_partitions_not_other_devices(self):
        other = self.program()
        self.insert(bytes(make({"OK": b"data"})), "nemo")
        first, second = make({"A": b"x"}), make(free_count=1)
        raw = images.mbr(25000, [(12, 63, first), (12, 12500, second)])
        disk = self.insert(bytes(raw))
        handle, _ = other.open_file("/evo/A")
        self.refuse("BUSY", start, self.app, "/evo-p2")
        other.close_file(handle)
        disk.set(delay_ms=5)
        token = start(self.app, full=True, repair=True)
        self.refuse("BUSY", start, other)
        self.refuse("BUSY", other.open_file, "/evo/A")
        self.refuse("BUSY", other.put, "/evo-p2/NO", b"x")
        self.refuse("BAD_HANDLE", poll, other, token)
        self.refuse("BAD_HANDLE", poll, self.app, token, "/evo-p2")
        self.refuse("BAD_HANDLE", other.path, "AUDIT_CANCEL", "/evo", token)
        self.assertEqual(other.get("/nemo/OK"), b"data")
        self.app.path("AUDIT_CANCEL", "/evo", token)
        r = finish(self.app, token)
        self.assertEqual((r.status, r.fixed), (E["STOPPED"], 0), r)
        self.assertEqual(disk.counts()["writes"], 0)
        self.assertEqual(disk.image(), raw)
        self.assertEqual(other.get("/evo/A"), b"x")

    def test_owner_exit_releases_disk(self):
        disk = self.insert(bytes(make({"A": b"x"}, free_count=1)))
        disk.set(delay_ms=10)
        owner = self.program()
        start(owner, full=True, repair=True)
        owner.stop()
        end = time.monotonic() + 2
        while True:
            try:
                self.assertEqual(self.app.get("/evo/A"), b"x")
                break
            except OsError as e:
                if e.status != E["BUSY"] or time.monotonic() > end:
                    raise
                time.sleep(0.005)
        self.assertEqual(disk.counts()["writes"], 0)
