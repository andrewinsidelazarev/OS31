"""Проверка exFAT службой files на дисках в памяти. Запросы к реальным носителям не нужны."""
import struct

from bench import Disk, E, F, FilesTest, images
from audit_support import audit, finish, start


class Volume:
    """Смещения в тестовых томах images.make. В корне сначала метка, карта и таблица регистра букв."""

    def __init__(self, tree, **options):
        self.data = bytearray(images.make("exfat", tree, **({"blocks": 8192, "cluster": 1} | options)))
        self.block, self.spc = 1 << self.data[108], 1 << self.data[109]
        fat, _, self.heap, self.clusters, self.root = struct.unpack_from("<IIIII", self.data, 80)
        self.table = fat * self.block
        self.top = self.offset(self.root)
        self.bitmap = self.offset(self.number(self.top + 32 + 20))
        self.letters = self.offset(self.number(self.top + 64 + 20))
        self.first = self.top + 96

    def offset(self, cluster):
        return (self.heap + (cluster - 2) * self.spc) * self.block

    def number(self, offset):
        return struct.unpack_from("<I", self.data, offset)[0]

    def set_link(self, cluster, link):
        struct.pack_into("<I", self.data, self.table + cluster * 4, link)

    def toggle(self, cluster):
        self.data[self.bitmap + (cluster - 2) // 8] ^= 1 << ((cluster - 2) % 8)

    def checksum(self, offset):
        end = offset + 32 * (1 + self.data[offset + 1])
        struct.pack_into("<H", self.data, offset + 2, images.sum16(self.data[offset:end]))


class ExfatAuditTest(FilesTest):
    def inspect(self, vol, repair=False):
        before = bytes(vol.data)
        disk = self.insert(before, block_size=vol.block)
        try:
            result = audit(self.app, repair=repair)
            self.assertEqual(result.status, 0, result)
            self.assertEqual(result.system, F["EXFAT"])
            self.assertEqual(result.fixed, 0, result)
            self.assertEqual(disk.counts()["writes"], 0)
            self.assertEqual(disk.image(), before)
            return result
        finally:
            self.detach("evo")

    def test_fragmented_and_straight(self):
        # Имена и наборы записей пересекают границы секторов и кластеров.
        folder = {f"Картинка {n:02d}.bin": bytes([n]) * (n * 53) for n in range(43)}
        folder["Я" * 255] = b"!"
        tree = {"Test": {"Образцы": folder, "Пустая": {}}, "copy": images.File(b"abcd" * 1500, valid=1501)}
        for block, spc, scatter in [(512, 1, None), (512, 1, 21), (4096, 2, 7)]:
            with self.subTest(block=block, scatter=scatter):
                vol = Volume(tree, block_size=block, cluster=spc, scatter=scatter, label="Карта")
                ref = self.sound(bytes(vol.data))
                r = self.inspect(vol)
                self.assertEqual((r.errors, r.warnings, r.complete), (0, 0, 1), r)
                self.assertEqual((r.free, r.clusters, r.cluster_size), (ref.free, vol.clusters, block * spc))
                self.assertEqual((r.files, r.dirs), (len(ref.files()), 4))
                self.assertEqual(r.bytes_hi << 32 | r.bytes_lo, sum(map(len, ref.files().values())))

    def test_large_file_no_data_reads(self):
        # Носитель на 4 с лишним ГиБ. В памяти только метаданные.
        size = 2**32 + 12345
        blocks, kept = 9_000_000, 3072
        image = images.make("exfat", {"movie": images.File(size=size, valid=0)}, blocks=blocks, cluster=128, kept=kept)
        disk = Disk(blocks, 512, kept=kept)
        disk.load(image)
        self.attach("evo", disk)
        self.wait_ready("evo")
        r = audit(self.app)
        self.assertEqual((r.status, r.complete, r.errors), (0, 1, 0), r)
        self.assertEqual((r.files, r.dirs, r.bytes_hi, r.bytes_lo), (1, 1, 1, 12345))
        self.assertLess(disk.counts()["read_blocks"], kept)
        self.assertEqual(disk.counts()["writes"], 0)

    def test_no_fat_chain_ignores_old_links(self):
        vol = Volume({"file": b"x" * 2000})
        first = vol.number(vol.first + 52)
        self.assertEqual(vol.data[vol.first + 33], 3)
        for i, link in enumerate((0xFFFFFFF7, vol.root, first + 2, 1)):
            vol.set_link(first + i, link)
        r = self.inspect(vol)
        self.assertEqual((r.errors, r.bad, r.lost, r.files), (0, 0, 0, 1), r)
        self.assertGreater(r.warnings, 0)
        self.inspect(vol, repair=True)

    def test_no_fat_chain_bounds(self):
        vol = Volume({"file": b"x" * 2000})
        struct.pack_into("<I", vol.data, vol.first + 52, vol.clusters + 1)
        vol.checksum(vol.first)
        r = self.inspect(vol, repair=True)
        self.assertGreater(r.broken, 0, r)
        self.assertEqual((r.complete, r.lost), (0, 0))

    def test_both_boot_regions(self):
        for sector in (11, 12, 23):
            with self.subTest(sector=sector):
                vol = Volume({})
                vol.data[sector * 512 + 508] ^= 1
                r = self.inspect(vol, repair=True)
                self.assertGreater(r.boot_errors, 0, r)
        # Вторая область имеет верную собственную контрольную сумму, но другой серийный номер.
        vol = Volume({})
        vol.data[12 * 512 + 100] ^= 1
        check = images.sum32(vol.data[12 * 512:23 * 512], (106, 107, 112))
        vol.data[23 * 512:24 * 512] = struct.pack("<I", check) * 128
        self.assertGreater(self.inspect(vol, repair=True).boot_errors, 0)

    def test_missing_and_lost(self):
        vol = Volume({"file": b"data"})
        first = vol.number(vol.first + 52)
        vol.toggle(first)                         # занятый кластер объявлен свободным
        vol.toggle(vol.clusters)                 # свободный объявлен занятым
        vol.toggle(vol.clusters + 1)
        vol.set_link(vol.clusters + 1, 0xFFFFFFF7)
        r = self.inspect(vol, repair=True)
        self.assertEqual((r.bitmap_errors, r.lost, r.bad, r.first_cluster), (1, 1, 1, first), r)

    def test_bitmap_itself_is_owned(self):
        vol = Volume({})
        vol.toggle(vol.number(vol.top + 32 + 20))
        self.assertEqual(self.inspect(vol, repair=True).bitmap_errors, 1)
        vol = Volume({})
        struct.pack_into("<Q", vol.data, vol.top + 32 + 24, 1)
        r = self.inspect(vol, repair=True)
        self.assertGreater(r.bitmap_errors, 0)
        self.assertFalse(r.complete)

    def test_upcase_checksum_and_runs(self):
        for valid_sum in (True, False):
            with self.subTest(valid_sum=valid_sum):
                vol = Volume({"Тест": b"xyz"})
                # 0xFFFF открывает сжатую серию. Нулевая длина невозможна.
                vol.data[vol.letters:vol.letters + 4] = b"\xff\xff\0\0"
                if valid_sum:
                    size = vol.number(vol.top + 64 + 24)
                    check = images.sum32(vol.data[vol.letters:vol.letters + size])
                    struct.pack_into("<I", vol.data, vol.top + 64 + 4, check)
                self.assertGreater(self.inspect(vol, repair=True).upcase_errors, 0)

    def test_corrupt_names_and_sizes(self):
        for where in ("checksum", "hash", "sequence", "length", "valid", "folder"):
            with self.subTest(where=where):
                vol = Volume({"examples": {}})
                if where in ("checksum", "hash", "sequence", "length"):
                    vol.data[vol.first + {"checksum": 2, "hash": 36, "sequence": 64, "length": 35}[where]] ^= 1
                elif where == "valid":
                    struct.pack_into("<Q", vol.data, vol.first + 40, 513)
                else:
                    struct.pack_into("<Q", vol.data, vol.first + 56, 513)
                if where != "checksum":
                    vol.checksum(vol.first)
                r = self.inspect(vol, repair=True)
                self.assertGreater(r.sizes if where in ("valid", "folder") else r.names, 0, r)

    def test_duplicate_owner_and_recursive_directory(self):
        for folder in (False, True):
            with self.subTest(folder=folder):
                vol = Volume({"a": b"x", "b": {} if folder else b"y"})
                second = vol.first + 96
                owner = vol.root if folder else vol.number(vol.first + 52)
                struct.pack_into("<I", vol.data, second + 52, owner)
                vol.checksum(second)
                r = self.inspect(vol, repair=True)
                self.assertEqual((r.cross_links, r.first_cluster, r.complete, r.lost), (1, owner, 0, 0), r)

    def test_cycle_and_broken_link(self):
        for mode in ("cycle", "broken", "short"):
            with self.subTest(mode=mode):
                vol = Volume({"file": b"x" * 1700}, scatter=15)
                first = vol.number(vol.first + 52)
                self.assertEqual(vol.data[vol.first + 33], 1)
                second = vol.number(vol.table + first * 4)
                vol.set_link(second, {"cycle": first, "broken": vol.clusters + 10, "short": 0xFFFFFFFF}[mode])
                r = self.inspect(vol, repair=True)
                self.assertGreater({"cycle": r.cycles, "broken": r.broken, "short": r.sizes}[mode], 0, r)

    def test_percent_on_partition(self):
        # Меняется только PercentInUse основной области. Флаги и процент резервной в сумму не входят.
        vol = Volume({"data": b"x" * 123456}, hidden=63)
        vol.data[112] = 92
        vol.data[12 * 512 + 106] = 2
        vol.data[12 * 512 + 112] = 80
        expected = 100 * (vol.clusters - self.sound(bytes(vol.data)).free) // vol.clusters
        image = images.mbr(8400, [(7, 63, bytes(vol.data))])
        disk = self.insert(bytes(image))
        before = audit(self.app)
        self.assertEqual((before.status, before.fsinfo, before.fsinfo_errors, before.boot_errors), (0, 92, 1, 0), before)
        self.assertEqual(disk.counts()["writes"], 0)
        result = audit(self.app, repair=True)
        self.assertEqual((result.status, result.errors, result.fixed), (0, 0, 1), result)
        image[63 * 512 + 112] = expected
        self.assertEqual(disk.image(), bytes(image))
        after = audit(self.app, repair=True)
        self.assertEqual((after.fsinfo, after.fsinfo_errors, after.fixed), (expected, 0, 0))
        self.assertEqual(disk.counts()["writes"], 1)

    def test_percent_not_updated_when_dirty(self):
        vol = Volume({}, dirty=True)
        vol.data[112] = 99
        r = self.inspect(vol, repair=True)
        self.assertEqual((r.dirty, r.fsinfo_errors), (1, 1))
        self.assertGreater(r.warnings, 0)

    def test_unreadable_data_prevents_repair(self):
        vol = Volume({"file": b"1234"})
        disk = self.insert(bytes(vol.data))
        sector = vol.offset(vol.number(vol.first + 52)) // vol.block
        disk.set(bad_block=sector)
        quick = audit(self.app)
        self.assertEqual((quick.status, quick.errors, quick.unreadable), (0, 0, 0), quick)
        full = audit(self.app, full=True, repair=True)
        self.assertEqual((full.status, full.unreadable, full.first_bad, full.fixed), (0, 1, sector, 0), full)
        self.assertEqual(disk.counts()["writes"], 0)

    def test_failed_metadata_read(self):
        vol = Volume({})
        disk = self.insert(bytes(vol.data))
        disk.set(bad_block=vol.letters // vol.block)
        r = audit(self.app, repair=True)
        self.assertEqual((r.status, r.complete, r.fixed), (E["IO"], 0, 0), r)
        self.assertEqual(disk.counts()["writes"], 0)

    def test_created_by_service(self):
        disk = self.insert(images.make("exfat", blocks=8192, cluster=1))
        self.app.folder("/evo/Игры")
        for i in range(18):
            self.app.put(f"/evo/Игры/файл {i}.bin", bytes([i]) * (270 * i))
        self.app.rename("/evo/Игры/файл 7.bin", "/evo/Игры/страница.bin")
        self.app.remove("/evo/Игры/файл 5.bin")
        image = disk.image()
        ref = self.sound(image)
        r = audit(self.app)
        self.assertEqual((r.status, r.complete, r.errors), (0, 1, 0), r)
        self.assertEqual((r.free, r.dirs, r.files), (ref.free, 2, 17))
        self.assertEqual(disk.image(), image)

    def test_wide_and_deep(self):
        tree = {"end": b"x"}
        for n in range(150):
            tree = {f"level-{n}": tree}
        tree.update({f"side-{n}": {} for n in range(270)})
        r = self.inspect(Volume(tree, scatter=3))
        self.assertEqual((r.complete, r.errors, r.files, r.dirs), (1, 0, 1, 421), r)

    def test_percent_unknown_then_filled(self):
        vol = Volume({"sample": b"test" * 12345})
        disk = self.insert(bytes(vol.data))
        old = audit(self.app)
        self.assertEqual((old.fsinfo, old.fsinfo_errors, old.warnings), (255, 0, 0))
        result = audit(self.app, repair=True)
        self.assertEqual((result.status, result.errors, result.fixed), (0, 0, 1), result)
        vol.data[112] = (old.clusters - old.free) * 100 // old.clusters
        self.assertEqual(disk.image(), bytes(vol.data))

    def test_cancel_during_metadata_prevents_repair(self):
        disk = self.insert(images.make("exfat", blocks=8192))
        disk.set(delay_ms=5)
        token = start(self.app, repair=True)
        self.app.path("AUDIT_CANCEL", "/evo", token)
        result = finish(self.app, token)
        self.assertEqual((result.status, result.fixed), (E["STOPPED"], 0), result)
        self.assertEqual(disk.counts()["writes"], 0)

    def test_bad_cluster_excludes_repair(self):
        for linked in (False, True):
            with self.subTest(linked=linked):
                vol = Volume({"test": b"x" * 2048}, scatter=15)
                cluster = vol.number(vol.first + 52) if linked else vol.clusters
                if not linked:
                    vol.toggle(cluster)
                vol.set_link(cluster, 0xFFFFFFF7)
                r = self.inspect(vol, repair=True)
                self.assertEqual(r.first_cluster, cluster, r)
                self.assertEqual(r.bad, 1)
                if linked:
                    self.assertGreater(r.broken, 0)
                else:
                    self.assertGreater(r.warnings, 0)

    def test_replacement_during_audit(self):
        old = images.make("exfat", {"a": b"a"}, blocks=8192)
        new = images.make("exfat", {"b": b"b"}, blocks=8192)
        disk = self.insert(old)
        disk.set(delay_ms=5)
        token = start(self.app, repair=True)
        disk.swap(new)
        result = finish(self.app, token)
        self.assertEqual((result.status, result.fixed, result.complete), (E["NO_MEDIA"], 0, 0), result)
        self.assertEqual(disk.counts()["writes"], 0)
        self.assertEqual(disk.image(), new)

    def test_failed_write_not_reported_as_repair(self):
        before = images.make("exfat", {"a": b"x"}, blocks=8192)
        disk = self.insert(before)
        disk.set(fail_writes=1)
        result = audit(self.app, repair=True)
        self.assertEqual((result.status, result.fixed), (E["IO"], 0), result)
        self.assertEqual(disk.image(), before)
