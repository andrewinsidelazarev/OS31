"""Чтение: тома и разделы, имена, содержимое, где файл лежит на диске."""
import os
import random
import struct
import time
import unittest

from bench import ABI, E, F, READ, WRITE, Disk, FilesTest, OsError, host, images, text_time
from images import DATA_GUID, EFI_GUID, File, extended, gpt, make, mbr

KINDS = ("fat12", "fat16", "fat32", "exfat")


def noise(size: int, seed: int = 1) -> bytes:
    return random.Random(seed).randbytes(size)


class VolumesTest(FilesTest):
    def one(self, image: bytes, system: str, label: str = "", **more) -> dict:
        self.insert(image, **more)
        view = self.app.volumes()["evo"]
        self.assertEqual((view["state"], view["system"], view["label"], view["device"]), (F["VOLUME_READY"], F[system], label, "Диск проверки"))
        return view

    def test_system_volume_is_there_at_once(self):
        view = self.wait_ready("sys")
        self.assertEqual((view["state"], view["system"], view["kbytes"]), (F["VOLUME_READY"], F["LITTLEFS"], 1024))
        self.assertEqual(list(self.app.list("/")), ["sys"])

    def test_whole_disk_without_table(self):
        for kind in KINDS:
            with self.subTest(kind):
                view = self.one(make(kind, {"a.txt": b"1"}, label="CARD"), kind.upper(), "CARD")
                self.assertEqual(view["flags"], F["VOLUME_REMOVABLE"])
                self.assertEqual(self.app.walk("/evo"), {"/evo/a.txt": b"1"})
                self.detach("evo")

    def test_primary_partitions(self):
        parts = [(6, 63, make("fat16", {"one": b"1"}, hidden=63)), (0x0C, 40000, make("fat32", {"two": b"2"}, hidden=40000)), (7, 130000, make("exfat", {"three": b"3"}, hidden=130000))]
        self.insert(bytes(mbr(170000, parts)))
        self.assertEqual([(n, v["system"]) for n, v in self.app.volumes().items()],
                         [("sys", F["LITTLEFS"]), ("evo", F["FAT16"]), ("evo-p2", F["FAT32"]), ("evo-p3", F["EXFAT"])])
        self.assertEqual(self.app.walk("/evo") | self.app.walk("/evo-p2") | self.app.walk("/evo-p3"), {"/evo/one": b"1", "/evo-p2/two": b"2", "/evo-p3/three": b"3"})
        self.assertEqual(sorted(self.app.list("/")), ["evo", "evo-p2", "evo-p3", "sys"])
        self.refuse("NOT_FOUND", self.app.list, "/evo-p4")
        self.refuse("NOT_FOUND", self.app.list, "/evo-p1")
        self.refuse("NOT_FOUND", self.app.list, "/evo-p02")

    def test_order_in_table_is_kept(self):  # раздел, стоящий на диске позже, может быть первым в таблице
        self.insert(bytes(mbr(100000, [(6, 50000, make("fat16", {"later": b""})), (6, 63, make("fat16", {"earlier": b""}))])))
        self.assertEqual((list(self.app.list("/evo")), list(self.app.list("/evo-p2"))), (["later"], ["earlier"]))

    def test_logical_partitions(self):
        logical = [(6, 40063, make("fat16", {"l1": b"1"})), (6, 80126, make("fat16", {"l2": b"2"})), (7, 120189, make("exfat", {"l3": b"3"}))]
        self.insert(bytes(extended(160000, [(6, 63, make("fat16", {"p": b"p"}))], 40000, logical)))
        self.assertEqual([list(self.app.list(f"/evo{n}")) for n in ("", "-p2", "-p3", "-p4")], [["p"], ["l1"], ["l2"], ["l3"]])

    def test_ring_of_logical_partitions_ends(self):
        image = extended(160000, [], 40000, [(6, 40063, make("fat16", {"l1": b"1"}))])
        at = 40000 * 512 + 462
        image[at:at + 16] = struct.pack("<B3sB3sII", 0, b"", 5, b"", 0x10000000, 1)     # следующее звено — за концом диска
        self.insert(bytes(image))
        self.assertEqual(list(self.app.list("/evo")), ["l1"])
        self.detach("evo")
        image[at:at + 16] = struct.pack("<B3sB3sII", 0, b"", 5, b"", 63, 1)             # следующее звено — не таблица, а том
        self.insert(bytes(image))
        self.assertEqual(list(self.app.list("/evo")), ["l1"])

    def test_gpt(self):
        for spoil, block_size in (("", 512), ("main", 512), ("", 4096)):
            with self.subTest(spoil=spoil, block_size=block_size):
                size = {512: 32768, 4096: 8192}[block_size]
                volume = make("exfat", {"data": b"d"}, blocks=size, block_size=block_size, cluster=4096 // block_size)
                small = make("fat16", {"efi": b""}, blocks=size, block_size=block_size)
                image = gpt(3 * size, [(EFI_GUID, 100, small), (DATA_GUID, 100 + size, volume)], block_size, spoil)
                self.insert(bytes(image), block_size=block_size)
                self.assertEqual(list(self.app.list("/evo")), ["data"])                 # служебный раздел EFI не показан
                self.assertNotIn("evo-p2", self.app.volumes())
                self.detach("evo")
        image = gpt(100000, [(DATA_GUID, 100, make("exfat"))], spoil="both")
        self.insert(bytes(image))
        self.assertEqual(self.app.volumes()["evo"]["state"], F["VOLUME_STRANGE"])

    def test_only_efi_partition(self):  # больше ничего нет — показать хоть его
        self.insert(bytes(gpt(100000, [(EFI_GUID, 100, make("fat16", {"efi": b""}))])))
        self.assertEqual(list(self.app.list("/evo")), ["efi"])

    def test_strange_disks(self):
        table = bytearray(512)
        table[510:512] = b"\x55\xAA"
        for name, image in (("нули", bytes(100 * 512)), ("шум", noise(100 * 512)), ("пустая таблица", bytes(table) + bytes(99 * 512)), ("#FF", b"\xFF" * 51200),
                            ("раздел без тома", bytes(mbr(1000, [(12, 63, noise(51200))])))):
            with self.subTest(name):
                self.insert(image)
                self.assertEqual(self.app.volumes()["evo"]["state"], F["VOLUME_STRANGE"])
                self.refuse("NOT_FOUND", self.app.list, "/evo")
                self.refuse("NOT_FOUND", self.app.open_file, "/evo/a")
                self.assertNotIn("evo", self.app.list("/"))
                self.detach("evo")

    def test_spoiled_boot_sector_does_not_crash(self):
        rng = random.Random(5)
        for kind in KINDS:
            good = make(kind, {"a": noise(3000), "папка": {"b": b"2"}}, cluster=1 if kind != "exfat" else 8)
            for _ in range(60):
                image = bytearray(good)
                for _ in range(rng.randrange(1, 5)):
                    image[rng.randrange(3, 120)] = rng.choice((0, 1, 0xFF, 0x80, rng.randrange(256)))
                self.insert(bytes(image))
                try:
                    self.app.walk("/evo")
                except (OsError, AssertionError, UnicodeDecodeError):
                    pass
                self.detach("evo")

    def test_spoiled_folders_do_not_crash(self):  # каждый байт таблиц и папок может быть любым
        rng = random.Random(6)
        for kind in KINDS:
            blocks = {"fat12": 2880, "fat16": 5000, "fat32": 67000, "exfat": 4000}[kind]
            good = make(kind, {f"Длинное имя {n}.txt": noise(1500, n) for n in range(6)} | {"папка": {"b": b"2" * 700}}, blocks=blocks, cluster=1)
            busy = [k for k in range(0, len(good), 512) if any(good[k:k + 512])]
            for _ in range(60):
                image = bytearray(good)
                for _ in range(rng.randrange(1, 40)):
                    image[rng.choice(busy) + rng.randrange(512)] = rng.randrange(256)
                self.insert(bytes(image))
                try:
                    self.app.walk("/evo")
                    self.app.put("/evo/new file.txt", noise(5000))
                    self.app.remove("/evo/папка/b")
                    self.app.space("/evo")
                except (OsError, AssertionError, UnicodeDecodeError):
                    pass
                self.detach("evo")
        self.assertEqual(self.app.volumes()["sys"]["state"], F["VOLUME_READY"])

    def test_block_sizes(self):
        for kind, block_size, blocks in (("fat16", 1024, 20000), ("fat16", 4096, 8192), ("fat32", 2048, 70000), ("exfat", 4096, 4000), ("exfat", 1024, 16000)):
            with self.subTest(kind=kind, block_size=block_size):
                tree = {"Большой файл.bin": noise(300000), "папка": {"b": noise(5000, 2)}}
                disk = self.insert(make(kind, tree, blocks=blocks, block_size=block_size, cluster=1), block_size=block_size)
                self.assertEqual(self.app.get("/evo/Большой файл.bin"), noise(300000))
                self.app.put("/evo/папка/новый", noise(20000, 3))
                self.app.flush("/evo")
                self.assertEqual(self.sound(disk.image()).files()["/папка/новый"], noise(20000, 3))
                self.detach("evo")

    def test_small_fat32(self):  # кластеров меньше, чем положено FAT32: такие карты делают mkfs.fat -F 32 и программы для ZX
        for blocks in (3000, 40000):
            disk = self.insert(make("fat32", {"a": noise(5000), "Папка": {"b": b"2"}}, blocks=blocks, small_fat32=True))
            self.assertEqual(self.app.volumes()["evo"]["system"], F["FAT32"])
            self.app.put("/evo/Папка/новый", noise(7000, 2))
            self.assertEqual(self.app.walk("/evo"), {"/evo/a": noise(5000), "/evo/Папка": None, "/evo/Папка/b": b"2", "/evo/Папка/новый": noise(7000, 2)})
            self.app.flush("/evo")
            self.sound(disk.image())
            self.detach("evo")

    def test_wrong_block_sizes(self):
        for block_size in (128, 256, 8192, 520):
            self.insert(bytes(64 * block_size), block_size=block_size)
            self.assertEqual(self.app.volumes()["evo"]["state"], F["VOLUME_STRANGE"])
            self.detach("evo")

    def test_later_disk_is_read_on_first_use(self):
        disk = self.insert(make("fat16", {"a": b"1"}), later=True)
        self.assertEqual((self.app.volumes()["evo"]["state"], disk.counts()["reads"], disk.counts()["infos"]), (F["VOLUME_UNKNOWN"], 0, 0))
        self.assertNotIn("evo", self.app.list("/"))
        self.assertEqual(self.app.get("/evo/a"), b"1")
        self.assertIn("evo", self.app.list("/"))

    def test_many_disks(self):  # томов в FatFs десять: остальные ждут места
        for n in range(12):
            self.insert(make("fat12", {f"file{n}": b""}), f"disk{n}", later=n >= 10)
        for n in range(10):
            self.assertEqual(list(self.app.list(f"/disk{n}")), [f"file{n}"])
        self.refuse("NOT_FOUND", self.app.list, "/disk11")
        self.detach("disk0")
        for _ in range(200):                                                            # свой том отключённый диск закрывает в своём потоке
            self.app.check("/disk11")
            if self.app.volumes()["disk11"]["state"] == F["VOLUME_READY"]:
                break
            time.sleep(0.01)
        self.assertEqual(list(self.app.list("/disk11")), ["file11"])

    def test_attach_rules(self):
        self.insert(make("fat12"))
        self.refuse("EXISTS", self.attach, "evo", Disk(100))
        for name in ("sys", "", "Evo", "e/x", "1a", "a-", "a--b", "диск", "a-p2", "x" * 25, "a b"):
            self.refuse("BAD_VALUE", self.attach, name, Disk(100))
        for name in ("a-p", "a-px2", "usb-1", "x" * 24):
            self.attach(name, Disk(100))
        self.refuse("DENIED", self.app.do, "ATTACH", 0, data=b"x", give=self.app.port())
        self.refuse("BAD_VALUE", self.source.call, self.source.files, F["ATTACH"], 0, data=b"x")
        self.refuse("BAD_VALUE", self.app.do, "DETACH", self.disks["evo"][1])           # чужой диск
        self.refuse("BAD_VALUE", self.source.call, self.source.files, F["DETACH"], 77)
        for n in range(20):
            try:
                self.attach(f"more{n}", Disk(100))
            except OsError as error:
                self.assertEqual((error.status, n), (E["FULL"], 7))                     # одной службе — половина мест, 12 дисков
                break
        else:
            self.fail("дисков без счёта")
        program = self.program("disk.source")
        taken = 0
        with self.assertRaises(OsError):
            for taken in range(20):
                program.do("ATTACH", data=b"p%d" % taken, give=program.port())
        self.assertEqual(taken, 3)

    def test_volume_longer_than_partition_is_read_only(self):
        volume = make("fat16", {"a": b"1"})
        image = mbr(40000, [(6, 63, volume)])
        image[446 + 12:446 + 16] = struct.pack("<I", 20000)
        view = self.one(bytes(image), "FAT16")
        self.assertEqual(view["flags"] & F["VOLUME_READ_ONLY"], F["VOLUME_READ_ONLY"])
        self.assertEqual(self.app.get("/evo/a"), b"1")
        self.refuse("READ_ONLY", self.app.put, "/evo/b", b"2")

    def test_space(self):
        for kind in KINDS:
            with self.subTest(kind):
                image = make(kind, {"a": noise(100000)}, scatter=1)
                self.insert(image)
                free = images.check(image).free * (4096 if kind == "exfat" else 512) // 1024
                total, got = self.app.space("/evo")
                self.assertEqual((got, total), (free, self.app.volumes()["evo"]["kbytes"]))
                self.detach("evo")
        self.insert(make("fat32", {"a": noise(100000)}, free_count=5, dirty=True))      # записанному счёту верить нельзя: том не закрыт
        self.assertGreater(self.app.space("/evo/a")[1], 30000)


class NamesTest(FilesTest):
    LONG = "Очень длинное имя файла, которое не влезает в 8.3 (копия 2).с расширением.TXT"

    def test_long_names_everywhere(self):
        tree = {self.LONG: b"1", "ABC.TXT": b"2", "smile \U0001F600.txt": b"3", "x" * 255: b"4", "№ 5.日本語": {"вложенный": b"5"}}
        for kind in KINDS:
            with self.subTest(kind):
                self.insert(make(kind, tree))
                self.assertEqual(self.app.walk("/evo"), {f"/evo/{self.LONG}": b"1", "/evo/ABC.TXT": b"2", "/evo/smile \U0001F600.txt": b"3", "/evo/" + "x" * 255: b"4",
                                                         "/evo/№ 5.日本語": None, "/evo/№ 5.日本語/вложенный": b"5"})
                self.detach("evo")

    def test_case_does_not_matter(self):
        for kind in KINDS:
            with self.subTest(kind):
                self.insert(make(kind, {"Папка": {"Файл Ёж.Txt": b"1"}, "ABC.TXT": b"2"}))
                self.assertEqual(self.app.get("/evo/пАПКА/фАЙЛ ёЖ.tXT"), b"1")
                self.assertEqual(self.app.get("/evo/abc.txt"), b"2")
                self.detach("evo")

    def test_short_names_in_cp866(self):
        tree = {"1": File(b"1", short="ПРИВЕТ".encode("cp866").ljust(8) + b"TXT"), "2": File(b"2", short="ФАЙЛ-№1 ".encode("cp866") + b"   "),
                "3": File(b"3", short=b"README  TXT", lower=24), "4": File(b"4", short=b"BOOT    $C ", lower=8)}
        for kind in KINDS[:3]:
            with self.subTest(kind):
                self.insert(make(kind, tree))
                self.assertEqual(self.app.walk("/evo"), {"/evo/ПРИВЕТ.TXT": b"1", "/evo/ФАЙЛ-№1": b"2", "/evo/readme.txt": b"3", "/evo/boot.$C": b"4"})
                self.assertEqual(self.app.get("/evo/привет.txt"), b"1")
                self.detach("evo")

    def test_short_name_of_long_one(self):
        self.insert(make("fat16", {"Program files": {"a": b"1"}}))
        self.assertEqual(self.app.get("/evo/PROGRA~1/a"), b"1")

    def test_attributes(self):
        tree = {"ro": File(b"", attributes=1), "hid": File(b"", attributes=2), "sys": File(b"", attributes=4), "dir": File(tree={}, attributes=2)}
        for kind in KINDS:
            with self.subTest(kind):
                self.insert(make(kind, tree))
                file, folder = F["IS_FILE"], F["IS_FOLDER"]
                self.assertEqual({n: v[0] for n, v in self.app.list("/evo").items()},
                                 {"ro": file | F["READ_ONLY"], "hid": file | F["HIDDEN"], "sys": file | F["SYSTEM"], "dir": folder | F["HIDDEN"]})
                self.assertEqual(self.app.stat("/evo/ro")[0], file | F["READ_ONLY"])
                self.detach("evo")

    def test_paths(self):
        self.insert(make("fat16", {"папка": {"b": b"2", "c": {"d": b"4"}}}))
        for path in ("//evo///папка//b", "/evo/./папка/./b", "/evo/папка/c/../b", "/../evo/папка/b", "/sys/../evo/папка/b", "/evo/папка/b/", "/evo/нет/../папка/b"):
            self.assertEqual(self.app.get(path), b"2", path)
        self.assertEqual(self.app.stat("/")[0], F["IS_FOLDER"])
        self.assertEqual(self.app.stat("/evo")[0], F["IS_FOLDER"])
        self.assertEqual(self.app.stat("/evo/папка/..")[0], F["IS_FOLDER"])
        for path in ("evo/папка", "", "/evo/\\b", "/evo/a\0b", "/evo/a\nb", "/" + "a" * 1024):
            self.refuse("BAD_VALUE", self.app.stat, path)
        for raw in (b"/evo/\xff", b"/evo/\xc0\xaf", b"/evo/\xed\xa0\x80", b"/evo/\xd0", b"/evo/\xf5\x80\x80\x80", b"/evo/\xe0\x80\x80"):
            self.refuse("BAD_VALUE", self.app.do, "STAT", data=raw)
        self.refuse("NOT_FOUND", self.app.stat, "/нет/a")
        self.refuse("NOT_FOUND", self.app.stat, "/evo/нет/a")
        self.refuse("NOT_FOUND", self.app.stat, "/evo/папка/b/a")
        self.refuse("NOT_FOUND", self.app.stat, "/EVO/папка")                           # имена томов различают буквы
        self.refuse("BAD_VALUE", self.app.list, "/evo/папка/b")
        self.refuse("BAD_VALUE", self.app.open_file, "/evo/папка")
        self.refuse("BAD_VALUE", self.app.open_file, "/evo")
        self.refuse("BAD_VALUE", self.app.open_file, "/")

    def test_forbidden_letters(self):
        for kind in ("fat16", "exfat"):
            self.insert(make(kind))
            for name in ("a:b", "a*", "a?", 'a"b', "a<b", "a>b", "a|b"):
                self.refuse("BAD_VALUE", self.app.put, f"/evo/{name}", b"")
            self.app.put("/evo/точки в конце. . .", b"1")                               # как в Windows: хвост отбрасывается
            self.assertEqual(list(self.app.list("/evo")), ["точки в конце"])
            self.detach("evo")

    def test_big_folder_page_by_page(self):
        tree = {f"Файл номер {n}": b"" for n in range(1500)}
        for kind in ("fat32", "exfat"):
            with self.subTest(kind):
                disk = self.insert(make(kind, {"много": tree}, scatter=2))
                for room in (300, 4096, 65536):
                    before = disk.counts()["reads"]
                    self.assertEqual(list(self.app.list("/evo/много", room)), list(tree))
                    self.assertLess(disk.counts()["reads"] - before, 600)               # продолжает, а не читает папку заново
                other = self.program()
                mixed: list = [[], []]
                at = [0, 0]
                while True:                                                             # две программы читают одну папку вперемешку
                    for k, app in enumerate((self.app, other)):
                        if at[k] is None:
                            continue
                        ret, data = app.path("LIST", "/evo/много", at[k], room=1000 + 500 * k)
                        place = 0
                        while place < len(data):
                            size = struct.unpack_from("<H", data, place)[0]
                            mixed[k].append(data[place + 16:place + size].split(b"\0")[0].decode())
                            place += size
                        at[k] = ret[0] or None
                    if at == [None, None]:
                        break
                self.assertEqual(mixed, [list(tree)] * 2)
                self.detach("evo")
        self.refuse("TOO_BIG", self.app.list, "/", 10)

    def test_list_continues_after_change(self):
        self.insert(make("fat16", {f"file{n:03}": b"" for n in range(200)}))
        ret, data = self.app.path("LIST", "/evo", 0, room=600)
        self.app.put("/evo/новый", b"1")
        ret, data = self.app.path("LIST", "/evo", ret[0], room=600)
        self.assertEqual(data[16:23], b"file%03d" % (600 // 24))


class ReadTest(FilesTest):
    def test_contents(self):
        sizes = (0, 1, 511, 512, 513, 4095, 4096, 4097, 32768, 100001)
        tree = {f"f{size}": noise(size, size) for size in sizes}
        for kind in KINDS:
            for scatter in (None, 3):
                with self.subTest(kind=kind, scatter=scatter):
                    self.insert(make(kind, tree, scatter=scatter))
                    self.assertEqual(self.app.walk("/evo"), {f"/evo/{n}": d for n, d in tree.items()})
                    self.detach("evo")

    def test_random_places(self):
        data = noise(700001)
        rng = random.Random(1)
        for kind in ("fat16", "fat32", "exfat"):
            for scatter in (None, 4):
                with self.subTest(kind=kind, scatter=scatter):
                    self.insert(make(kind, {"f": data}, scatter=scatter))
                    number, size = self.app.open_file("/evo/f")
                    self.assertEqual(size, len(data))
                    for _ in range(150):
                        at, count = rng.randrange(len(data) + 1000), rng.choice((1, 512, rng.randrange(1, 90000)))
                        self.assertEqual(self.app.read(number, at, count), data[at:at + count])
                    self.assertEqual(self.app.read(number, 1 << 40, 10), b"")
                    self.app.close_file(number)
                    self.detach("evo")

    def test_exact_and_fast_read(self):
        for kind in ("fat32", "exfat"):
            data = noise(128 * 1024)
            disk = self.insert(make(kind, {"f": data}, cluster=1 if kind == "fat32" else 8))
            def fast():
                return host.host().host_disk_fast_blocks(disk.pointer)
            number, _ = self.app.open_file("/evo/f")
            self.assertEqual(self.app.read(number, 0, 4096), data[:4096])
            self.assertEqual(fast(), 0)
            for mode in (F["READ_FAST"], F["READ_EXACT"], F["READ_FAST"]):
                before = fast()
                result = self.app.do("READ", number, 8192, 0, mode, room=65536)[1]
                self.assertEqual(result, data[8192:8192+65536])
                self.assertEqual(fast() - before, 128 if mode == F["READ_FAST"] else 0)
            # Неполные секторы в начале и конце пойдут через проверяемое окно FatFs.
            before = fast()
            piece = self.app.do("READ", number, 3, 0, F["READ_FAST"], room=3 * 512)[1]
            self.assertEqual(piece, data[3:3+3*512])
            self.assertEqual(fast() - before, 2)
            self.app.close_file(number)
            # Даже явный запрос FAST не меняет чтение при совместном доступе на запись.
            number, _ = self.app.open_file("/evo/f", READ | WRITE)
            before = fast()
            self.assertEqual(self.app.do("READ", number, 0, 0, F["READ_FAST"], room=8192)[1], data[:8192])
            self.assertEqual(fast(), before)
            self.app.close_file(number)
            self.detach("evo")

    def test_big_read_goes_to_disk_in_big_pieces(self):
        disk = self.insert(make("exfat", {"f": noise(1 << 20)}, cluster=64))
        number, _ = self.app.open_file("/evo/f")
        before = disk.counts()["reads"]
        self.assertEqual(self.app.read(number, 0, 1 << 20), noise(1 << 20))
        self.assertLessEqual(disk.counts()["reads"] - before, 40)                       # по 32 КБ, а не по блоку

    def test_exfat_not_written_part_reads_as_zeros(self):
        data = noise(50000)
        disk = self.insert(make("exfat", {"f": File(data, valid=20000), "g": File(data, valid=0)}))
        self.assertEqual(self.app.get("/evo/f"), data[:20000] + bytes(30000))
        self.assertEqual(self.app.get("/evo/g"), bytes(50000))
        number, _ = self.app.open_file("/evo/f")
        self.assertEqual(self.app.read(number, 19990, 20), data[19990:20000] + bytes(10))
        self.app.close_file(number)
        number, _ = self.app.open_file("/evo/f", WRITE)                                 # пишут — мусор затирается по-настоящему
        self.app.write(number, 100, b"!")
        self.app.close_file(number)
        self.assertEqual(self.sound(disk.image()).files()["/f"], data[:100] + b"!" + data[101:20000] + bytes(30000))

    def test_exfat_file_over_4_gigabytes(self):
        size, blocks = 5 << 30, 12 << 21
        image = make("exfat", {"before": b"tail", "huge": File(b"head", size=size, valid=4)}, blocks=blocks, cluster=256, kept=65536)
        disk = Disk(blocks, kept=65536)
        disk.load(image)
        self.attach("evo", disk)
        number, got = self.app.open_file("/evo/huge")
        self.assertEqual(got, size)
        self.assertEqual(self.app.read(number, 0, 6), b"head\0\0")
        self.assertEqual(self.app.read(number, size - 3, 100), bytes(3))
        pieces, block = self.app.where(number)
        self.assertEqual(sum(count for _, count in pieces) * block, size)
        self.app.close_file(number)
        self.assertEqual(self.app.stat("/evo/huge")[1], size)
        self.assertEqual(self.app.list("/evo")["huge"][1], size)

    def test_where(self):
        data = noise(200000)
        for kind in KINDS:
            for scatter in (None, 5):
                with self.subTest(kind=kind, scatter=scatter):
                    volume = make(kind, {"f": data, "пусто": b""}, scatter=scatter)
                    image = bytes(mbr(len(volume) // 512 + 100, [(12, 77, volume)]))
                    self.insert(image)
                    number, _ = self.app.open_file("/evo/f")
                    for room in (8, 100, 60000):
                        pieces, block = self.app.where(number, room)
                        self.assertEqual(block, 512)
                        self.assertEqual(b"".join(image[b * 512:(b + n) * 512] for b, n in pieces)[:len(data)], data)
                        self.assertEqual(sum(n for _, n in pieces), -(-len(data) // 512))
                        if scatter is None:
                            self.assertEqual(len(pieces), 1)
                    self.refuse("TOO_BIG", self.app.where, number, 7)
                    empty, _ = self.app.open_file("/evo/пусто")
                    self.assertEqual(self.app.where(empty), ([], 512))
                    writer, _ = self.app.open_file("/evo/пусто2", WRITE | READ | F["CREATE"])
                    self.refuse("BAD_VALUE", self.app.where, writer)
                    self.detach("evo")
        self.app.put("/sys/a", b"1")
        self.refuse("NO_OPERATION", self.app.where, self.app.open_file("/sys/a")[0])

    def test_rights(self):
        self.insert(make("fat16", {"a": b"1"}))
        nobody, reader, service, guest = self.program(""), self.program("files"), self.program("system.write", host.SERVICE), self.program("", host.SERVICE)
        for app in (nobody, service, guest):
            for function in (lambda: app.get("/evo/a"), lambda: app.list("/evo"), lambda: app.stat("/evo/a"), lambda: app.space("/evo")):
                self.refuse("DENIED", function)
        self.app.put("/sys/s", b"s")
        self.assertEqual((nobody.get("/sys/s"), service.get("/sys/s"), reader.get("/evo/a")), (b"s", b"s", b"1"))
        service.put("/sys/s", b"t")
        self.refuse("DENIED", nobody.put, "/sys/s", b"x")
        self.refuse("DENIED", guest.put, "/sys/s", b"x")                                 # звания службы мало: ftp и smb говорят за посторонних
        for function in (lambda: reader.put("/evo/a", b"x"), lambda: reader.remove("/evo/a"), lambda: reader.rename("/evo/a", "/evo/b"), lambda: reader.folder("/evo/c"),
                         lambda: reader.open_file("/evo/a", WRITE)):
            self.refuse("DENIED", function)
        self.refuse("DENIED", reader.where, reader.open_file("/evo/a")[0])
        writer = self.program("files.write")
        writer.put("/evo/b", b"2")
        self.assertEqual(writer.get("/evo/b"), b"2")

    def test_file_numbers_belong_to_client(self):
        self.insert(make("fat16", {"a": b"1"}))
        number, _ = self.app.open_file("/evo/a")
        other = self.program()
        self.refuse("BAD_HANDLE", other.read, number, 0, 1)
        self.refuse("BAD_HANDLE", other.close_file, number)
        self.refuse("BAD_HANDLE", self.app.read, number + 1, 0, 1)
        self.refuse("BAD_HANDLE", self.app.read, 0, 0, 1)
        self.refuse("BAD_HANDLE", self.app.write, number, 0, b"x")                      # открыт только для чтения
        self.app.close_file(number)
        self.refuse("BAD_HANDLE", self.app.read, number, 0, 1)

    def test_no_clock(self):
        self.insert(make("fat16", {"a": File(b"1", time=(1980, 1, 1, 0, 0, 0))}))
        self.app.put("/evo/new", b"2")
        self.assertEqual((self.app.stat("/evo/a")[2], self.app.stat("/evo/new")[2]), (0, 0))  # неизвестно — так и сказано


class ClockTest(FilesTest):
    zone, kind = 180, "fat16"

    def start(self) -> None:
        self.now = text_time((2026, 12, 22, 10, 0, 0))
        self.clock = host.Service("clock", "clock", lambda r, d: (0, (self.now, 0, self.zone, 3), b""))
        super().start()

    def tearDown(self) -> None:
        super().tearDown()
        self.clock.stop()

    def test_time_of_files(self):
        when = (2026, 12, 22, 21, 30, 44)
        disk = self.insert(make(self.kind, {"a": File(b"1", time=when)}))
        self.assertEqual(self.app.stat("/evo/a")[2], text_time(when) - self.zone * 60)
        self.assertEqual(self.app.list("/evo")["a"][2], text_time(when) - self.zone * 60)
        self.app.put("/evo/new", b"2")
        self.assertAlmostEqual(self.app.stat("/evo/new")[2], self.now, delta=2)
        self.app.flush("/evo")
        stamp = text_time(images.check(disk.image()).tree["/new"].time)
        self.assertAlmostEqual(stamp, self.now + self.zone * 60, delta=2)


class ClockWestTest(ClockTest):
    zone, kind = -210, "exfat"

    def test_time_of_files(self):  # пояс к западу от Гринвича
        super().test_time_of_files()


REAL = [r"E:\zx\esp\unreal-fat32test\run\disk.img", r"E:\zx\FreeDOS\FD13-LiteUSB\FD13LITE.img", r"E:\zx\HMM2\Diagnostics\sd.img", r"E:\zx\micro_rts\exe\unreal\wc.img",
        r"E:\zx\R-Type VDAC2\Build\V30Z80\rtype_sd.img", r"E:\zx\HMM2\Diagnostics\brc_sd.img"]


class RealImagesTest(FilesTest):
    """Образы, сделанные другими программами: содержимое сверяется с 7-Zip."""

    def test_real_images(self):
        import subprocess
        import tempfile
        from pathlib import Path
        seen = 0
        for path in map(Path, REAL):
            if not path.is_file() or path.stat().st_size > 600 << 20:
                continue
            seen += 1
            with self.subTest(str(path)), tempfile.TemporaryDirectory(dir=r"E:\zx\cache\tmp") as folder:
                image = path.read_bytes()
                if "evo" in self.disks:
                    self.detach("evo")
                self.insert(image[:len(image) // 512 * 512])
                view = self.app.volumes()["evo"]
                self.assertEqual(view["state"], F["VOLUME_READY"], view)
                got = self.app.walk("/evo")
                source = path
                start = 0
                if image[0] not in (0xEB, 0xE9):                                        # таблица разделов: 7-Zip даём сам раздел
                    start = struct.unpack_from("<I", image, 446 + 8)[0]
                    source = Path(folder) / "part.img"
                    source.write_bytes(image[start * 512:])
                out = Path(folder) / "out"
                run = subprocess.run([r"C:\Program Files\7-Zip\7z.exe", "x", "-tFAT", "-y", f"-o{out}", str(source)], capture_output=True)
                self.assertEqual(run.returncode, 0, run.stdout[-500:])
                wanted = {"/evo/" + p.relative_to(out).as_posix(): p.read_bytes() for p in out.rglob("*") if p.is_file()}
                self.assertEqual(sorted(p for p, d in got.items() if d is not None), sorted(wanted))
                for name, data in wanted.items():
                    self.assertEqual(got[name], data, name)
        self.assertTrue(seen)


if __name__ == "__main__":
    unittest.main()
