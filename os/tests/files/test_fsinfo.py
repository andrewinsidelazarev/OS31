"""FAT32 после записи. Счётчик FSInfo сверяем с самой FAT в образе диска, независимо от службы files."""
import struct
import time

from bench import Disk, FilesTest, advance, images

UNKNOWN = 0xFFFFFFFF


class FsInfoTest(FilesTest):
    def saved(self, disk: Disk, files: dict, *, flush: bool = True) -> int:
        if flush:
            self.app.flush("/evo")
        image = disk.image()
        report = self.sound(image)
        self.assertEqual(report.files(), files)
        sector = struct.unpack_from("<H", image, 48)[0]  # BPB_FSInfo относительно начала тома
        info = image[sector * disk.block_size:(sector + 1) * disk.block_size]
        self.assertEqual((info[:4], info[484:488], info[508:512]), (b"RRaA", b"rrAa", b"\0\0\x55\xAA"))
        self.assertEqual(struct.unpack_from("<I", info, 488)[0], report.free)
        return report.free

    def write_and_remove(self, free_count: int | None) -> None:
        # До обеих сверок не спрашиваем FILES_SPACE. Сам запрос мог бы запустить пересчёт.
        disk = self.insert(images.make("fat32", {"old.txt": b"old"}, free_count=free_count))
        data = b"x" * 16385  # 33 кластера, в ответе FILES_SPACE половина килобайта потерялась бы
        self.app.put("/evo/new.bin", data)
        after = self.saved(disk, {"/old.txt": b"old", "/new.bin": data})
        self.detach("evo")
        self.attach("evo", disk)
        self.wait_ready("evo")
        self.assertEqual(self.app.get("/evo/new.bin"), data)
        self.app.remove("/evo/new.bin")
        freed = self.saved(disk, {"/old.txt": b"old"})
        self.assertEqual(freed, after + 33)
        self.assertEqual(self.app.space("/evo")[1], freed // 2)

    def test_correct_count_without_space(self):
        self.write_and_remove(None)

    def test_stale_count_without_space(self):
        self.write_and_remove(12345)

    def test_unknown_count_without_space(self):
        self.write_and_remove(UNKNOWN)

    def test_stale_zero_does_not_prevent_allocation(self):
        self.write_and_remove(0)

    def test_remove_before_any_write(self):
        disk = self.insert(images.make("fat32", {"old.bin": b"z" * 2049}, scatter=3, free_count=12345))
        self.app.remove("/evo/old.bin")
        self.saved(disk, {})

    def test_overwrite_on_unclean_volume(self):
        # По два сектора 1024 байта в кластере. Укорачиваем файл с пяти кластеров до одного.
        image = images.make("fat32", {"f": b"x" * 8193}, blocks=12000, cluster=2, block_size=1024, small_fat32=True, dirty=True, free_count=7)
        disk = self.insert(image, block_size=1024)
        before = self.sound(image).free
        self.app.put("/evo/f", b"new")
        self.assertEqual(self.saved(disk, {"/f": b"new"}), before + 4)

    def test_space_then_write(self):
        disk = self.insert(images.make("fat32", free_count=12345))
        before = self.sound(disk.image()).free
        self.assertEqual(self.app.space("/evo")[1], before // 2)
        self.assertEqual(disk.counts()["writes"], 0)
        self.app.put("/evo/f", b"new")
        self.assertEqual(self.saved(disk, {"/f": b"new"}), before - 1)

    def test_count_once_per_mount(self):
        disk = self.insert(images.make("fat32", free_count=0))
        before = disk.counts()["read_blocks"]
        self.app.put("/evo/new", b"1")
        # Начало передачи не ждёт чтения целой FAT (здесь более 600 секторов).
        self.assertLess(disk.counts()["read_blocks"] - before, 100)
        first = self.saved(disk, {"/new": b"1"})
        reads = disk.counts()["read_blocks"]
        self.app.put("/evo/other", b"2")
        self.assertEqual(self.saved(disk, {"/new": b"1", "/other": b"2"}), first - 1)
        self.assertLess(disk.counts()["read_blocks"] - reads, 100)

    def test_read_failure_leaves_unknown_until_retry(self):
        disk = self.insert(images.make("fat32", free_count=12345))
        self.app.put("/evo/new", b"1")
        disk.set(bad_block=300)
        self.refuse("IO", self.app.flush, "/evo")
        self.assertEqual(struct.unpack_from("<I", disk.bytes, 512 + 488)[0], UNKNOWN)
        disk.set(bad_block=-1)
        self.saved(disk, {"/new": b"1"})

    def test_write_failures_are_reported(self):
        image = images.make("fat32", blocks=12000, small_fat32=True, free_count=1234)
        mirror = struct.unpack_from("<H", image, 14)[0] + struct.unpack_from("<I", image, 36)[0]
        # Определяем номера операций по успешному проходу. Записью в FSInfo завершаются
        # сначала изменение файла, затем пересчёт после явного FLUSH.
        disk = self.insert(image)
        disk.set(logging=1)
        self.app.put("/evo/f", b"new")
        self.app.flush("/evo")
        writes = [block for block, data in disk.log()]
        self.detach("evo")
        self.assertEqual(writes.count(1), 2)
        for step in (writes.index(mirror), writes.index(1), len(writes) - 1):
            with self.subTest(step=step):
                disk = self.insert(image)
                disk.set(fail_write_after=step + 1)
                if step == len(writes) - 1:
                    self.app.put("/evo/f", b"new")
                    self.refuse("IO", self.app.flush, "/evo")
                    self.assertEqual(struct.unpack_from("<I", disk.bytes, 512 + 488)[0], UNKNOWN)
                else:
                    self.refuse("IO", self.app.put, "/evo/f", b"new")
                self.detach("evo")

    def test_reads_and_queries_leave_disk_unchanged(self):
        # Носитель допускает запись, но даже устаревший счётчик нельзя исправлять после одного чтения.
        image = images.make("fat32", {"old.txt": b"old"}, free_count=12345)
        disk = self.insert(image)
        self.assertEqual(disk.counts()["writes"], 0)
        self.assertEqual(self.app.get("/evo/old.txt"), b"old")
        self.app.check("/evo")
        self.assertEqual(self.app.space("/evo")[1], self.sound(image).free // 2)
        self.app.flush("/evo")
        advance(5000)
        self.app.flush("/evo")
        self.detach("evo")
        self.assertEqual(disk.counts()["writes"], 0)
        self.assertEqual(disk.image()[512:1024], image[512:1024])

    def test_do_not_overwrite_untrusted_sector(self):
        for case in ("backup_boot", "bad_signature", "outside_reserved"):
            with self.subTest(case):
                image = bytearray(images.make("fat32", blocks=12000, small_fat32=True, free_count=1234))
                if case == "backup_boot":
                    struct.pack_into("<H", image, 50, 1)  # BPB_BkBootSec тоже указывает на сектор 1
                elif case == "bad_signature":
                    image[512 + 484] ^= 1
                else:
                    reserved = struct.unpack_from("<H", image, 14)[0]
                    struct.pack_into("<H", image, 48, reserved)  # BPB_FSInfo указывает уже на FAT
                disk = self.insert(bytes(image))
                self.app.put("/evo/f", b"new")
                self.app.flush("/evo")
                self.detach("evo")
                after = disk.image()
                self.assertEqual(after[512:1024], image[512:1024])
                self.assertEqual(self.sound(after).files(), {"/f": b"new"})

    def test_background_save_without_space_or_flush(self):
        disk = self.insert(images.make("fat32", free_count=12345))
        data = b"x" * 16385
        self.app.put("/evo/new.bin", data)
        expected = self.sound(disk.image()).free
        advance(2100)
        for _ in range(100):
            # Читаем память стенда, не будим службу запросами. До конца подсчёта допустим только UNKNOWN.
            value = struct.unpack_from("<I", disk.bytes, 512 + 488)[0]
            if value == expected:
                break
            self.assertEqual(value, UNKNOWN)
            advance(100)
            time.sleep(0.01)
        self.assertEqual(self.saved(disk, {"/new.bin": data}, flush=False), expected)
