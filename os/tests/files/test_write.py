"""Запись: содержимое, размер, имена, папки, кто кому мешает, нехватка места."""
import random
import re
import threading
import time
import unittest

from bench import ALL_RIGHTS, CREATE, E, EMPTY, F, NEW, READ, WRITE, Disk, FilesTest, OsError, host, images
from images import File, make
from test_read import KINDS, noise


class WriteTest(FilesTest):
    def saved(self, disk: Disk, lost: int = 0) -> dict:
        self.app.flush("/evo")
        return self.sound(disk.image(), lost).files()

    def test_new_files(self):
        sizes = (0, 1, 511, 512, 513, 4096, 32768, 32769, 100001)
        for kind in KINDS:
            for scatter in (None, 1):
                with self.subTest(kind=kind, scatter=scatter):
                    disk = self.insert(make(kind, {"старый": noise(3000)}, scatter=scatter))
                    self.app.folder("/evo/Новая папка")
                    wanted = {"/старый": noise(3000)}
                    for size in sizes:
                        name = f"/Новая папка/Файл размером {size}.bin"
                        self.app.put("/evo" + name, noise(size, size), step=7777)
                        wanted[name] = noise(size, size)
                    self.assertEqual(self.saved(disk), wanted)
                    self.assertEqual({p[4:]: d for p, d in self.app.walk("/evo").items() if d is not None}, wanted)
                    self.detach("evo")

    def test_write_inside(self):
        rng = random.Random(3)
        for kind in KINDS:
            with self.subTest(kind):
                data = bytearray(noise(60000))
                disk = self.insert(make(kind, {"f": bytes(data)}, scatter=7))
                number, _ = self.app.open_file("/evo/f", READ | WRITE)
                for n in range(60):
                    part = noise(rng.choice((1, 512, 700, 9000)), n)
                    at = rng.randrange(len(data))
                    self.assertEqual(self.app.write(number, at, part), len(part))
                    data[at:at + len(part)] = part
                    place = rng.randrange(len(data))
                    self.assertEqual(self.app.read(number, place, 3000), data[place:place + 3000])
                self.app.close_file(number)
                self.assertEqual(self.saved(disk)["/f"], data)
                self.detach("evo")

    def test_gap_is_zeros(self):
        for volume in ("/sys", "/evo"):
            for kind in KINDS if volume == "/evo" else (None,):
                with self.subTest(volume=volume, kind=kind):
                    if kind:                            # свободные кластеры полны чужих данных: они не должны выйти наружу
                        image = bytearray(make(kind))
                        report_free = images.check(bytes(image)).free
                        self.assertGreater(report_free, 100)
                        disk = self.insert(bytes(image))
                        self.app.put("/evo/мусор", b"\xEE" * 400000)
                        self.app.remove("/evo/мусор")
                    number, _ = self.app.open_file(f"{volume}/f", READ | WRITE | CREATE)
                    self.app.write(number, 0, b"abc")
                    self.app.write(number, 100000, b"def")
                    self.assertEqual(self.app.read(number, 0, 200000), b"abc" + bytes(99997) + b"def")
                    self.app.resize(number, 50000)
                    self.app.resize(number, 150000)
                    self.app.close_file(number)
                    self.assertEqual(self.app.get(f"{volume}/f"), b"abc" + bytes(149997))
                    if kind:
                        self.assertEqual(self.saved(disk)["/f"], b"abc" + bytes(149997))
                        self.detach("evo")

    def test_resize(self):
        for kind in KINDS:
            with self.subTest(kind):
                disk = self.insert(make(kind, {"f": noise(50000), "g": noise(9000)}, scatter=2))
                number, _ = self.app.open_file("/evo/f", WRITE)
                for size in (30000, 30000, 4096, 1, 0, 600, 40000):
                    self.app.resize(number, size)
                self.app.close_file(number)
                self.assertEqual(self.saved(disk), {"/f": bytes(40000), "/g": noise(9000)})
                self.detach("evo")

    def test_open_modes(self):
        disk = self.insert(make("fat32", {"f": noise(9000), "ro": File(b"r", attributes=1), "папка": {}}))
        for volume in ("/sys", "/evo"):
            self.app.put(f"{volume}/f", noise(9000))
            self.refuse("NOT_FOUND", self.app.open_file, f"{volume}/x", WRITE)
            self.refuse("NOT_FOUND", self.app.open_file, f"{volume}/x/y", WRITE | CREATE)
            self.refuse("EXISTS", self.app.open_file, f"{volume}/f", WRITE | NEW)
            for how in (0, 32, NEW, CREATE, EMPTY, READ | NEW, READ | EMPTY):
                self.refuse("BAD_VALUE", self.app.open_file, f"{volume}/f", how)
            number, size = self.app.open_file(f"{volume}/f", WRITE | CREATE)
            self.assertEqual(size, 9000)
            self.refuse("BAD_HANDLE", self.app.read, number, 0, 10)                     # открыт только для записи
            self.app.close_file(number)
            number, size = self.app.open_file(f"{volume}/f", WRITE | EMPTY)
            self.assertEqual(size, 0)
            self.app.close_file(number)
            number, _ = self.app.open_file(f"{volume}/new", WRITE | NEW)
            self.app.close_file(number)
            self.assertEqual(self.app.stat(f"{volume}/new")[:2], (F["IS_FILE"], 0))
        self.refuse("READ_ONLY", self.app.open_file, "/evo/ro", WRITE)
        self.assertEqual(self.app.get("/evo/ro"), b"r")
        self.refuse("EXISTS", self.app.open_file, "/evo/папка", WRITE | NEW)
        self.refuse("EXISTS", self.app.open_file, "/evo/ro", WRITE | NEW)
        self.refuse("BAD_VALUE", self.app.open_file, "/evo/папка", WRITE | CREATE)
        self.assertEqual(self.saved(disk), {"/f": b"", "/ro": b"r", "/new": b""})

    def test_folders(self):
        disk = self.insert(make("exfat", {"полная": {"a": b"1"}, "f": b""}))
        for volume in ("/sys", "/evo"):
            self.app.folder(f"{volume}/one")
            self.app.folder(f"{volume}/one/two")
            self.app.put(f"{volume}/one/two/f", b"1")
            self.refuse("EXISTS", self.app.folder, f"{volume}/one")
            self.refuse("NOT_FOUND", self.app.folder, f"{volume}/x/y")
            self.refuse("EXISTS", self.app.folder, volume)
            self.refuse("EXISTS", self.app.remove, f"{volume}/one")
            self.refuse("NOT_FOUND", self.app.remove, f"{volume}/one/x")
            self.app.remove(f"{volume}/one/two/f")
            self.app.remove(f"{volume}/one/two")
            self.app.remove(f"{volume}/one")
            self.assertNotIn("one", self.app.list(volume))
            for path in ("/", volume):
                self.refuse("BAD_VALUE", self.app.remove, path)
        self.assertEqual(self.saved(disk), {"/полная/a": b"1", "/f": b""})

    def test_folder_grows(self):
        for kind in KINDS:
            with self.subTest(kind):
                disk = self.insert(make(kind, {"d": {}}))
                names = {f"/d/Файл с именем подлиннее {n}": noise(20, n) for n in range(250)}
                for name, data in names.items():
                    self.app.put("/evo" + name, data)
                self.assertEqual(self.saved(disk), names)
                for name in list(names)[::2]:
                    self.app.remove("/evo" + name)
                    del names[name]
                self.assertEqual(self.saved(disk), names)
                self.detach("evo")

    def test_root_of_fat16_is_limited(self):
        disk = self.insert(make("fat12"))
        made = 0
        with self.assertRaises(OsError) as caught:
            for made in range(300):
                self.app.put(f"/evo/F{made}", b"")
        self.assertEqual((made, host.ERRORS[caught.exception.status]), (224, "OS_E_NO_SPACE"))
        self.assertEqual(len(self.saved(disk)), 224)

    def test_rename(self):
        for kind in KINDS:
            with self.subTest(kind):
                tree = {"a": b"a", "Б.txt": b"b", "папка": {"c": b"c", "глубже": {"d": b"d"}}, "пустая": {}, "ro": File(b"r", attributes=1)}
                disk = self.insert(make(kind, tree))
                self.app.rename("/evo/a", "/evo/Длинное новое имя")
                self.app.rename("/evo/Б.txt", "/evo/б.TXT")                             # меняются только буквы
                self.app.rename("/evo/папка/c", "/evo/пустая/c2")
                self.app.rename("/evo/папка/глубже", "/evo/пустая/рядом")
                self.app.rename("/evo/пустая", "/evo/не пустая")
                self.assertEqual(self.saved(disk), {"/Длинное новое имя": b"a", "/б.TXT": b"b", "/не пустая/c2": b"c", "/не пустая/рядом/d": b"d", "/ro": b"r"})
                self.app.rename("/evo/Длинное новое имя", "/evo/не пустая/c2")          # готовый файл заменяется
                self.assertEqual(self.saved(disk), {"/б.TXT": b"b", "/не пустая/c2": b"a", "/не пустая/рядом/d": b"d", "/ro": b"r"})
                self.app.rename("/evo/б.TXT", "/evo/б.TXT")                             # сам в себя — ничего не изменилось
                self.assertIn("/б.TXT", self.saved(disk))
                self.refuse("NOT_FOUND", self.app.rename, "/evo/нет", "/evo/x")
                self.refuse("NOT_FOUND", self.app.rename, "/evo/б.TXT", "/evo/нет/x")
                self.refuse("EXISTS", self.app.rename, "/evo/б.TXT", "/evo/папка")      # файл — на место папки
                self.refuse("EXISTS", self.app.rename, "/evo/папка", "/evo/б.TXT")
                self.refuse("EXISTS", self.app.rename, "/evo/папка", "/evo/не пустая")
                self.refuse("READ_ONLY", self.app.rename, "/evo/б.TXT", "/evo/ro")
                self.assertEqual(self.saved(disk), {"/б.TXT": b"b", "/не пустая/c2": b"a", "/не пустая/рядом/d": b"d", "/ro": b"r"})
                self.detach("evo")

    def test_folder_into_itself(self):
        for kind in KINDS:
            with self.subTest(kind):
                disk = self.insert(make(kind, {"Длинное имя папки": {"b": {"c": b"1"}}, "Длинное имя": {}}))
                short = "/evo/ДЛИННО~1" if kind != "exfat" else "/evo/длинное ИМЯ папки"
                names = [n for n in ("/evo/Длинное имя папки", "/evo/ДЛИННОЕ ИМЯ ПАПКИ", short)]
                for target in names:                    # одна и та же папка под разными именами
                    self.refuse("BAD_VALUE", self.app.rename, "/evo/Длинное имя папки", target + "/x")
                    self.refuse("BAD_VALUE", self.app.rename, "/evo/Длинное имя папки", target + "/b/x")
                self.app.rename("/evo/Длинное имя папки", "/evo/Длинное имя/x")         # а это другая, хоть имя и начинается так же
                self.assertEqual(self.saved(disk), {"/Длинное имя/x/b/c": b"1"})
                self.detach("evo")

    def test_other_volume(self):
        self.insert(make("fat16", {"a": b"1"}))
        self.refuse("BAD_VALUE", self.app.rename, "/evo/a", "/sys/a")
        self.refuse("BAD_VALUE", self.app.rename, "/evo", "/evo2")
        self.refuse("BAD_VALUE", self.app.rename, "/evo/a", "/")
        self.refuse("BAD_VALUE", self.app.do, "RENAME", data=b"/evo/a")
        self.refuse("BAD_VALUE", self.app.do, "RENAME", data=b"/evo/a\0/evo/b\0/evo/c")

    def test_read_only_file(self):
        self.insert(make("fat16", {"ro": File(b"1", attributes=1)}))
        self.refuse("READ_ONLY", self.app.remove, "/evo/ro")
        self.app.rename("/evo/ro", "/evo/ro2")
        self.assertEqual(self.app.get("/evo/ro2"), b"1")

    def test_limits(self):
        self.insert(make("fat32", {"f": b"1"}))
        number, _ = self.app.open_file("/evo/f", READ | WRITE)
        self.refuse("TOO_BIG", self.app.resize, number, 1 << 32)
        self.refuse("TOO_BIG", self.app.write, number, (1 << 32) - 1, b"x")
        self.refuse("TOO_BIG", self.app.write, number, 1 << 63, b"x")
        self.refuse("TOO_BIG", self.app.write, number, (1 << 64) - 1, b"xy")
        self.assertEqual(self.app.read(number, 0, 10), b"1")
        self.assertEqual(self.app.write(number, 1 << 40, b""), 0)                       # пустая запись ничего не меняет
        self.app.close_file(number)
        self.assertEqual(self.app.get("/evo/f"), b"1")

    def test_file_over_4_gigabytes(self):
        size, blocks = (4 << 30) - 100000, 12 << 21
        disk = Disk(blocks, kept=65536)
        disk.load(make("exfat", {"huge": File(b"head", size=size)}, blocks=blocks, cluster=256, kept=65536))
        self.attach("evo", disk)
        number, _ = self.app.open_file("/evo/huge", READ | WRITE)
        data = noise(300000)
        self.assertEqual(self.app.write(number, size, data), len(data))                 # через границу 4 ГБ
        self.assertEqual(self.app.read(number, size - 10, 400000), bytes(10) + data)
        self.assertEqual(self.app.write(number, (4 << 30) - 5, b"0123456789"), 10)
        self.app.close_file(number)
        self.assertEqual(self.app.stat("/evo/huge")[1], size + len(data))
        number, _ = self.app.open_file("/evo/huge")
        self.assertEqual(self.app.read(number, (4 << 30) - 5, 10), b"0123456789")
        self.assertEqual(self.app.read(number, 0, 4), b"head")


class SpaceTest(FilesTest):
    def test_disk_full(self):
        for kind, blocks, cluster in (("fat12", 720, 2), ("fat16", 4400, 1), ("exfat", 4000, 8)):
            with self.subTest(kind):
                disk = self.insert(make(kind, {"keep": noise(3000)}, blocks=blocks, cluster=cluster))
                free = images.check(disk.image()).free * (4096 if kind == "exfat" else 512 * cluster)
                number, _ = self.app.open_file("/evo/big", READ | WRITE | CREATE)
                ret = self.refuse("NO_SPACE", self.app.write, number, 0, noise(free + 5000)).ret
                self.assertEqual(ret[0], free)                                          # записано столько, сколько влезло
                self.assertEqual(self.app.read(number, 0, free + 5000), noise(free + 5000)[:free])
                self.refuse("NO_SPACE", self.app.write, number, free, b"x")
                self.app.close_file(number)
                self.assertEqual(self.app.space("/evo")[1], 0)
                self.refuse("NO_SPACE", self.app.folder, "/evo/d")
                self.app.flush("/evo")
                self.assertEqual(self.sound(disk.image()).files(), {"/keep": noise(3000), "/big": noise(free + 5000)[:free]})
                self.app.remove("/evo/big")
                self.assertEqual(self.app.space("/evo")[1], free // 1024)
                self.detach("evo")

    def test_growing_failure_is_undone(self):  # RESIZE не удался — размер прежний, место снова свободно
        for kind, blocks, cluster in (("fat12", 720, 2), ("fat16", 4400, 1), ("exfat", 4000, 8)):
            with self.subTest(kind):
                disk = self.insert(make(kind, {"f": noise(3000)}, blocks=blocks, cluster=cluster))
                free = self.app.space("/evo")[1]
                number, _ = self.app.open_file("/evo/f", READ | WRITE)
                self.refuse("NO_SPACE", self.app.resize, number, 10 << 20)
                self.refuse("NO_SPACE", self.app.write, number, 10 << 20, b"x")
                self.assertEqual(self.app.read(number, 0, 10000), noise(3000))
                self.app.close_file(number)
                self.assertEqual(self.app.space("/evo")[1], free)
                self.app.flush("/evo")
                self.assertEqual(self.sound(disk.image()).files(), {"/f": noise(3000)})
                self.detach("evo")

    def test_system_disk_full(self):
        number, _ = self.app.open_file("/sys/big", READ | WRITE | CREATE)
        self.refuse("NO_SPACE", self.app.write, number, 0, noise(2 << 20))
        self.app.close_file(number)
        self.app.remove("/sys/big")
        self.app.put("/sys/a", noise(100000))
        self.assertEqual(self.app.get("/sys/a"), noise(100000))


class BusyTest(FilesTest):
    def test_rules(self):
        self.insert(make("fat32", {"Длинное имя.txt": noise(5000), "g": b"g"}))
        for volume, other_name in (("/evo", "/evo/ДЛИННО~1.TXT"), ("/sys", "/sys/Длинное имя.txt")):
            with self.subTest(volume):
                self.app.put(f"{volume}/g", b"g")
                self.app.put(f"{volume}/Длинное имя.txt", noise(5000))
                one, two = self.app, self.program()
                name = f"{volume}/Длинное имя.txt"
                first, _ = one.open_file(name)
                second, _ = two.open_file(other_name)                                   # читать могут многие
                self.assertEqual(two.read(second, 0, 10), one.read(first, 0, 10))
                self.refuse("BUSY", two.open_file, other_name, WRITE)
                self.refuse("BUSY", two.open_file, other_name, WRITE | EMPTY)
                self.refuse("BUSY", two.remove, other_name)
                self.refuse("BUSY", two.rename, other_name, f"{volume}/x")
                self.refuse("BUSY", two.rename, f"{volume}/g", other_name)
                one.close_file(first)
                self.refuse("BUSY", one.open_file, name, WRITE)
                two.close_file(second)
                writer, _ = one.open_file(name, WRITE)
                self.refuse("BUSY", two.open_file, other_name)
                self.refuse("BUSY", one.open_file, name)
                self.assertEqual(two.get(f"{volume}/g"), b"g")                          # остальным не мешает
                one.write(writer, 0, b"!")
                one.close_file(writer)
                self.assertEqual(two.get(other_name), b"!" + noise(5000)[1:])

    def test_folder_with_open_file_is_renamed(self):
        disk = self.insert(make("fat32", {"папка": {"глубже": {"f": noise(9000)}}, "папка2": {"f": b"2"}}))
        self.app.folder("/sys/папка")
        self.app.folder("/sys/папка/глубже")
        self.app.put("/sys/папка/глубже/f", noise(9000))
        self.app.folder("/sys/папка2")
        self.app.put("/sys/папка2/f", b"2")
        for volume in ("/evo", "/sys"):
            with self.subTest(volume):
                number, _ = self.app.open_file(f"{volume}/папка/глубже/f", READ | WRITE)
                other, _ = self.app.open_file(f"{volume}/папка2/f")
                self.app.rename(f"{volume}/папка", f"{volume}/новая")
                self.app.write(number, 9000, b"end")
                self.refuse("BUSY", self.app.open_file, f"{volume}/новая/глубже/f")
                self.refuse("BUSY", self.app.remove, f"{volume}/новая/глубже/f")
                self.assertEqual(self.app.read(other, 0, 10), b"2")
                self.app.close_file(number)
                self.app.close_file(other)
                self.assertEqual(self.app.get(f"{volume}/новая/глубже/f"), noise(9000) + b"end")
        self.app.flush("/evo")
        self.assertEqual(self.sound(disk.image()).files(), {"/новая/глубже/f": noise(9000) + b"end", "/папка2/f": b"2"})

    def test_client_left(self):  # программа закончилась или упала: её файлы закрыты, записанное цело
        disk = self.insert(make("fat16"))
        gone = self.program()
        number, _ = gone.open_file("/evo/f", WRITE | CREATE)
        gone.write(number, 0, noise(5000))
        gone.stop()
        self.assertEqual(self.app.get("/evo/f"), noise(5000))
        self.app.open_file("/evo/f", WRITE)
        self.assertEqual(self.sound(disk.image()).files(), {"/f": noise(5000)})

    def test_file_open_when_client_is_gone(self):  # вызов бросили на полпути: файл не остаётся открытым
        disk = self.insert(make("fat16", {"f": b"1"}))
        app = self.program()
        disk.set(delay_ms=200)
        for _ in range(3):
            host.advance(2500)                          # давно не обращались: прежде чем открыть, служба спросит диск
            self.refuse("TIMEOUT", app.path, "OPEN", "/evo/f", WRITE, timeout=20)
        disk.set(delay_ms=0)
        self.app.list("/evo")
        number, _ = self.app.open_file("/evo/f", WRITE)
        self.app.close_file(number)

    def test_many_programs_at_once(self):
        disk = self.insert(make("fat32", {f"f{n}": noise(200000, n) for n in range(6)}, scatter=3))
        errors = []

        def work(n: int, app) -> None:
            try:
                for turn in range(4):
                    assert app.get(f"/evo/f{n}", 50000) == noise(200000, n)
                    app.put(f"/evo/w{n}", noise(70000, n + turn), 9999)
                    assert app.get(f"/evo/w{n}") == noise(70000, n + turn)
                    app.put(f"/sys/w{n}", noise(5000, n))
                    app.list("/evo")
            except Exception as error:                                                  # noqa: BLE001
                errors.append((n, repr(error)))

        threads = [threading.Thread(target=work, args=(n, self.program())) for n in range(6)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.assertEqual(errors, [])
        self.app.flush("/evo")
        self.assertEqual(self.sound(disk.image()).files(), {f"/f{n}": noise(200000, n) for n in range(6)} | {f"/w{n}": noise(70000, n + 3) for n in range(6)})

    def test_flood(self):  # вызовов больше, чем служба берёт сразу: ждут, никому не отказано
        disk = self.insert(make("fat16", {"f": noise(3000)}))
        disk.set(delay_ms=2)
        done, errors = [], []

        def work() -> None:
            app = App_(self)
            for _ in range(3):
                try:
                    done.append(app.get("/evo/f") == noise(3000))
                except OsError as error:
                    errors.append(host.ERRORS[error.status])

        apps = [self.program() for _ in range(90)]
        App_ = lambda test: apps.pop()                                                  # noqa: E731
        threads = [threading.Thread(target=work) for _ in range(90)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.assertEqual((errors, done), ([], [True] * 270))
        self.assertEqual(self.app.get("/evo/f"), noise(3000))

    def test_slow_disk_does_not_stop_others(self):
        import time
        disk = self.insert(make("fat16", {"f": noise(300000)}), "slow")
        self.insert(make("fat16", {"g": noise(3000)}), "fast")
        disk.set(delay_ms=300)
        thread = threading.Thread(target=self.program().get, args=("/slow/f",))
        thread.start()
        time.sleep(0.05)
        start = time.time()
        for _ in range(20):
            self.app.put("/sys/a", b"1")
            self.assertEqual(self.app.get("/fast/g"), noise(3000))
        self.assertLess(time.time() - start, 0.3)
        disk.set(delay_ms=0)
        thread.join()

    def test_small_read_between_big_ones(self):  # длинное чтение уступает короткому с того же диска
        import time
        disk = self.insert(make("exfat", {"big": noise(3 << 20), "small": noise(100)}, cluster=64))
        disk.set(delay_ms=5)
        other = self.program()
        number, _ = self.app.open_file("/evo/small")
        big, _ = other.open_file("/evo/big")
        thread = threading.Thread(target=other.read, args=(big, 0, 3 << 20))            # не меньше 96 порций по 5 мс
        start = time.time()
        thread.start()
        time.sleep(0.05)
        self.assertEqual(self.app.read(number, 0, 100), noise(100))
        short = time.time() - start
        thread.join()
        self.assertLess(short, (time.time() - start) / 2)


class ShareTest(FilesTest):
    """Что бы ни взяла одна программа, другим остаётся (modules/common/fair.hpp)."""

    def take(self, app, path: str = "/evo/f", how: int = READ) -> list:
        taken = []
        with self.assertRaises(OsError) as caught:
            while True:
                taken.append(app.open_file(path, how)[0])
        self.assertEqual(caught.exception.status, E["FULL"])
        return taken

    def test_open_files(self):
        self.insert(make("fat16", {"f": noise(3000)}))
        self.insert(make("exfat", {"g": noise(3000)}), "two")
        greedy = [self.program() for _ in range(5)]
        taken = [self.take(app, path) for app, path in zip(greedy, ("/evo/f", "/two/g") * 3)]
        self.assertEqual([len(t) for t in taken], [48, 36, 27, 21, 15])                 # диск не важен: счёт один на всех
        greedy[0].files = greedy[0].open("files")                                       # и вторая связь со службой лишнего не даёт
        self.refuse("FULL", greedy[0].open_file, "/two/g")
        self.assertEqual(self.app.get("/evo/f"), noise(3000))
        self.app.put("/sys/a", b"1")
        service = self.program(kind=host.SERVICE)
        self.assertEqual(len(self.take(service)), 55)
        other = self.program(kind=host.SERVICE)
        other.put("/sys/b", b"2")                                                       # одна служба другой не мешает
        self.assertEqual(self.app.get("/two/g"), noise(3000))
        greedy[1].close_file(taken[1][0])
        self.assertEqual(len(self.take(greedy[1], "/two/g")), 0)                        # у неё и так больше, чем у других
        greedy[1].stop()
        self.app.list("/evo")
        self.assertGreater(len(self.take(self.app)), 15)

    def test_refused_opens_take_nothing(self):
        disk = self.insert(make("fat16", {"f": noise(3000), "папка": {}}))
        writer, _ = self.app.open_file("/evo/w", WRITE | CREATE)
        for _ in range(300):
            self.refuse("NOT_FOUND", self.app.open_file, "/evo/нет")
            self.refuse("BUSY", self.app.open_file, "/evo/w")
            self.refuse("BAD_VALUE", self.app.open_file, "/evo/папка")
            self.app.close_file(self.app.open_file("/evo/f")[0])
        self.assertEqual(len(self.take(self.app)), 47)
        disk.set(present=0)                                                             # носитель вынули: места заняты, пока файлы не закрыты
        host.advance(5000)
        self.refuse("NO_MEDIA", self.app.write, writer, 0, b"1")
        self.refuse("FULL", self.app.open_file, "/sys/a", WRITE | CREATE)
        self.refuse("NO_MEDIA", self.app.close_file, writer)
        self.app.put("/sys/a", b"1")

    def test_maps(self):
        """Файл из двадцати тысяч кусков, карта — 160 КБ. Десять раз открыт одной программой: карты — у первых трёх, данные верны у всех."""
        data = noise(10 << 20)
        self.insert(make("fat32", {"f": data, "g": noise(5000)}, cluster=1, scatter=7))
        before = self.files.memory()[0]
        numbers = [self.app.open_file("/evo/f")[0] for _ in range(10)]
        rng = random.Random(3)
        for number in numbers:
            for _ in range(2):
                at = rng.randrange(len(data) - 100)
                self.assertEqual(self.app.read(number, at, 100), data[at:at + 100])
        self.rest(before + 700_000)                                                     # память кэша вернулась, карты остались
        self.assertGreater(self.files.memory()[0] - before, 450_000)
        other = self.program()
        number, _ = other.open_file("/evo/f")
        held = self.files.memory()[0]
        self.assertEqual(other.read(number, 5 << 20, 100), data[5 << 20:(5 << 20) + 100])
        self.assertGreater(self.files.memory()[0] - held, 100_000)                      # другой программе карта досталась
        for number in numbers:
            self.app.close_file(number)
        other.stop()
        self.app.list("/evo")
        self.rest(before + 10_000)

    def test_abandoned_calls(self):
        """Программа зовёт и бросает, не дождавшись. Ядро такой вызов уже не считает, поэтому предел держит служба: 64 работы у диска."""
        disk = self.insert(make("fat16", {"f": noise(3000), "g": noise(100)}))
        greedy = self.program()
        greedy.list("/evo")
        disk.set(delay_ms=30)
        before = self.files.memory()[1]
        ends = {}
        for n in range(400):
            with self.assertRaises(OsError) as caught:
                greedy.path("SPACE" if n % 2 else "FLUSH", "/evo", timeout=1)
            name = host.ERRORS[caught.exception.status]
            ends[name] = ends.get(name, 0) + 1
        self.assertLess(self.files.memory()[1] - before, 150)                          # по два куска памяти на работу
        self.assertGreater(ends["OS_E_FULL"], 100)
        start = disk.counts()["reads"]
        self.assertEqual(self.app.get("/evo/g"), noise(100))                            # остальным отказа нет, и ждать всю очередь не нужно
        self.assertLess(disk.counts()["reads"] - start, 25)
        disk.set(delay_ms=0)
        self.app.list("/evo")
        for _ in range(1000):
            if self.files.memory()[1] - before < 20:
                break
            time.sleep(0.005)
        self.assertEqual(greedy.get("/evo/f"), noise(3000))                             # и ей самой снова можно

    def test_queue_goes_in_circles(self):
        """Четырнадцать программ ждут по шестнадцать чтений: двести больших работ. Чужое короткое чтение ждёт только круг."""
        disk = self.insert(make("exfat", {"big": noise(3 << 20), "small": noise(100)}, cluster=64))
        number, _ = self.app.open_file("/evo/small")
        disk.set(delay_ms=2)
        threads = []
        for _ in range(14):
            app = self.program()
            big, _ = app.open_file("/evo/big")
            threads += [threading.Thread(target=app.read, args=(big, n * 65536, 100_000)) for n in range(16)]
        for thread in threads:
            thread.start()
        time.sleep(0.3)
        waited = []
        for _ in range(5):
            before = disk.counts()["reads"]
            self.assertEqual(self.app.read(number, 0, 100), noise(100))
            waited.append(disk.counts()["reads"] - before)
        self.assertTrue(any(thread.is_alive() for thread in threads))
        disk.set(delay_ms=0)
        for thread in threads:
            thread.join()
        self.assertLess(sorted(waited)[2], 40)                                          # без кругов было бы больше двухсот


class CountTest(FilesTest):
    """Свободное место, которого никто не знает заранее: счёт идёт порциями, а диск в это время работает для других."""

    BIG = {"fat16": dict(blocks=130000, cluster=2), "fat32": dict(blocks=68000, cluster=1, free_count=0xFFFFFFFF), "exfat": dict(blocks=2000000, cluster=1, kept=24000)}
    READS = {"fat16": 4, "fat32": 9, "exfat": 8}                                       # порций в таблице

    def big(self, kind: str, tree: dict | None = None, **more) -> Disk:
        settings = self.BIG[kind] | more
        image = make(kind, tree or {}, **settings)
        disk = Disk(settings["blocks"], 512)
        disk.load(image)
        self.attach("evo", disk)
        self.wait_ready("evo")
        return disk

    def free_now(self, disk: Disk) -> int:                                              # килобайты, счёт независимой проверки
        self.app.flush("/evo")
        report = self.sound(disk.image())
        return report.free * (2 if report.kind == "fat16" else 1) // 2

    def test_portions(self):
        for kind in self.BIG:
            with self.subTest(kind):
                disk = self.big(kind, {"a": noise(100000)}, scatter=1) if kind != "exfat" else self.big(kind, {"a": noise(100000)})
                before = disk.counts()["reads"]
                free = self.app.space("/evo")[1]
                self.assertLessEqual(disk.counts()["reads"] - before, self.READS[kind] + 1)
                self.assertEqual(free, self.free_now(disk))
                before = disk.counts()["reads"]
                self.app.put("/evo/b", noise(50000))
                now = self.app.space("/evo")[1]                                         # дальше число ведёт FatFs
                self.assertEqual(now, self.free_now(disk))
                self.assertLess(now, free)
                self.detach("evo")

    def test_others_do_not_wait(self):
        for kind in self.BIG:
            with self.subTest(kind):
                disk = self.big(kind, {"small": noise(100)})
                number, _ = self.app.open_file("/evo/small")
                disk.set(delay_ms=40)
                thread = threading.Thread(target=self.program().space, args=("/evo",))
                thread.start()
                time.sleep(0.02)
                before = disk.counts()["reads"]
                self.assertEqual(self.app.read(number, 0, 100), noise(100))
                self.assertLessEqual(disk.counts()["reads"] - before, 2)                # своё чтение и, может быть, одна чужая порция
                self.assertTrue(thread.is_alive())
                disk.set(delay_ms=0)
                thread.join()
                self.app.close_file(number)
                self.detach("evo")

    def changes_while_counting(self, kind: str) -> None:
        """Пока идёт счёт, файлы пишут, удаляют и укорачивают — и в пройденной части тома, и дальше. Итог обязан сойтись до кластера."""
        met = 0                                                                         # сколько перемен пришлось на время счёта
        for variant in range(3):
            with self.subTest(variant):
                rng = random.Random(variant)
                old = {f"old{n}": noise(rng.randrange(1, 7000), n) for n in range(100)}
                disk = self.big(kind, old) if kind == "exfat" else self.big(kind, old, scatter=variant + 1)
                disk.set(delay_ms=2)
                counting = threading.Thread(target=self.program().space, args=("/evo",))
                finished = threading.Event()
                names, done, errors = list(old), [], []
                rng.shuffle(names)
                left = iter(names)

                def change(app) -> None:
                    try:
                        while not finished.is_set() and (name := next(left, None)):
                            what = rng.randrange(6)
                            if what < 2:
                                app.path("REMOVE", f"/evo/{name}")
                            elif what < 4:
                                app.path("FOLDER", f"/evo/folder of {name}")
                            elif what == 4:
                                number, size = app.open_file(f"/evo/{name}", WRITE)
                                app.resize(number, size // 3)
                                app.close_file(number)
                            else:
                                app.put(f"/evo/new of {name}", noise(rng.randrange(1, 4000)))
                            if counting.is_alive():
                                done.append(what)
                    except Exception as error:                                          # noqa: BLE001
                        errors.append(repr(error))

                others = [threading.Thread(target=change, args=(self.program(),)) for _ in range(4)]
                for thread in others:
                    thread.start()
                time.sleep(0.05)
                counting.start()
                counting.join()
                finished.set()
                for thread in others:
                    thread.join()
                disk.set(delay_ms=0)
                self.assertEqual(errors, [])
                met += len(done)
                self.assertEqual(self.app.space("/evo")[1], self.free_now(disk))
                self.detach("evo")
        self.assertGreater(met, 5)

    def test_changes_while_counting_fat16(self):
        self.changes_while_counting("fat16")

    def test_changes_while_counting_fat32(self):
        self.changes_while_counting("fat32")

    def test_changes_while_counting_exfat(self):
        self.changes_while_counting("exfat")

    def test_client_leaves(self):
        """Спросили и бросили, спросили двое сразу: счёт у тома один, начатое не пропадает."""
        disk = self.big("fat32", {"a": noise(3000)})
        disk.set(delay_ms=30)
        gone = self.program()
        with self.assertRaises(OsError):
            gone.path("SPACE", "/evo", timeout=80)
        gone.stop()
        disk.set(delay_ms=5)
        found, before = [], disk.counts()["reads"]
        threads = [threading.Thread(target=lambda app=self.program(): found.append(app.space("/evo")[1])) for _ in range(4)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.assertLess(disk.counts()["reads"] - before, 9 + 4)                              # один счёт на всех: порознь вышло бы вчетверо больше
        self.assertEqual(found, [self.free_now(disk)] * 4)

    def test_other_disk_in_the_middle(self):
        """Посреди счёта носитель сменили: считается новый, с начала."""
        disk = self.big("fat32", {"a": noise(3000)})
        disk.set(delay_ms=30)
        found = []
        thread = threading.Thread(target=lambda: found.append(self.app.space("/evo")[1]))
        thread.start()
        time.sleep(0.1)
        other = make("fat32", {"b": noise(900000)}, **self.BIG["fat32"])
        disk.swap(other)
        disk.set(delay_ms=0)
        thread.join()
        self.assertEqual(found, [images.check(other).free // 2])

    def test_unreadable_table(self):
        disk = self.big("fat32", {"a": noise(3000)})
        disk.set(bad_block=300)
        self.refuse("IO", self.app.space, "/evo")
        self.assertEqual(self.app.get("/evo/a"), noise(3000))
        disk.set(bad_block=-1)
        self.assertEqual(self.app.space("/evo")[1], self.free_now(disk))


class BigFolderTest(FilesTest):
    """Папки на тысячи файлов и длинные цепочки кластеров: диск читается крупно, а прочитанное один раз остаётся в памяти."""

    VOLUMES = {"fat16": dict(blocks=1 << 17, cluster=4), "fat32": dict(blocks=1 << 18, cluster=1), "exfat": dict(blocks=1 << 18, cluster=8)}
    NAMES = [f"file number {n}.txt" for n in range(3000)]

    def cost(self, disk: Disk, action) -> tuple[int, int]:                              # чтений, прочитано блоков
        before = disk.counts()
        action()
        after = disk.counts()
        return after["reads"] - before["reads"], after["read_blocks"] - before["read_blocks"]

    def test_cache_shrinks_and_returns(self):
        """При нехватке памяти кэш отдаёт старые куски, а когда свободно, опять вмещает всю папку."""
        tree = {name: b"" for name in self.NAMES}
        disk = self.insert(make("fat32", {"many": tree}, **self.VOLUMES["fat32"]))
        last = f"/evo/many/{self.NAMES[-1]}"
        self.app.stat(last)
        full = self.files.memory()[0]
        self.files.room(full + (4 << 20))
        end = time.monotonic() + 6
        while self.files.memory()[0] > full - 256 * 1024:
            self.assertLess(time.monotonic(), end, self.files.memory())
            time.sleep(0.05)
        self.assertGreater(self.cost(disk, lambda: self.app.stat(last))[0], 10)
        self.assertLess(self.files.memory()[0], full - 256 * 1024)
        self.files.room(0)
        end = time.monotonic() + 6
        while self.cost(disk, lambda: self.app.stat(last))[0] > 1:
            self.assertLess(time.monotonic(), end, self.files.memory())
            time.sleep(0.1)
        self.assertEqual(sorted(self.app.list("/evo/many")), sorted(self.NAMES))

    def test_reads(self):
        for kind, settings in self.VOLUMES.items():
            with self.subTest(kind):
                tree = {name: b"" for name in self.NAMES}
                disk = self.insert(make(kind, {"many": tree, "x": b"1"}, **settings))
                last = f"/evo/many/{self.NAMES[-1]}"
                reads, blocks = self.cost(disk, lambda: self.app.stat(last))
                self.assertLess(reads, 60)                                              # папка — 750 секторов
                self.assertLess(blocks, 1300)                                           # с кластером в сектор к ней ещё 24 сектора таблицы
                self.assertLessEqual(self.cost(disk, lambda: self.app.stat(last))[0], 1)
                self.refuse("NOT_FOUND", self.app.stat, "/evo/many/no")
                self.assertLessEqual(self.cost(disk, lambda: self.app.put("/evo/many/new", b"abc"))[0], 8)
                self.assertLessEqual(self.cost(disk, lambda: self.app.remove(last))[0], 3)
                self.assertEqual(sorted(self.app.list("/evo/many")), sorted(self.NAMES[:-1] + ["new"]))
                self.app.flush("/evo")
                self.assertEqual(self.sound(disk.image()).files(), {f"/many/{n}": b"" for n in self.NAMES[:-1]} | {"/x": b"1", "/many/new": b"abc"})
                self.detach("evo")

    def test_chain(self):
        """Первый переход в конец файла на 40 тысяч кластеров, а потом укоротить его и удалить."""
        data = noise(1000) * 20000
        disk = self.insert(make("fat32", {"big": data}, blocks=1 << 17, cluster=1))
        number, _ = self.app.open_file("/evo/big")
        self.assertLess(self.cost(disk, lambda: self.assertEqual(self.app.read(number, len(data) - 700, 100), data[-700:-600]))[0], 25)
        self.app.close_file(number)
        number, _ = self.app.open_file("/evo/big", WRITE)
        self.assertLess(self.cost(disk, lambda: self.app.resize(number, 10_000_000))[0], 25)
        self.app.close_file(number)
        self.assertLess(self.cost(disk, lambda: self.app.remove("/evo/big"))[0], 25)
        self.app.flush("/evo")
        self.assertEqual(self.sound(disk.image()).files(), {})

    def test_small_question_is_cheap(self):
        disk = self.insert(make("fat32", {"a": b"1", "b": {"c": b"2"}}, blocks=1 << 18, cluster=2))
        reads, blocks = self.cost(disk, lambda: self.app.stat("/evo/b/c"))
        self.assertLessEqual((reads, blocks), (3, 24))

    def test_clusters_change_hands(self):
        """Кластер был папкой, стал данными файла, потом таблицей следующей папки: в кэше ничего прежнего остаться не должно."""
        for kind, settings in (("fat16", dict(blocks=9000, cluster=1)), ("exfat", dict(blocks=9000, cluster=1))):
            with self.subTest(kind):
                disk = self.insert(make(kind, {}, **settings))
                kept = {}
                for turn in range(12):
                    self.app.folder("/evo/d")
                    for n in range(60):
                        self.app.put(f"/evo/d/turn {turn} file {n}", bytes([turn, n]))
                    self.assertEqual(len(self.app.list("/evo/d")), 60)
                    for n in range(60):
                        self.app.remove(f"/evo/d/turn {turn} file {n}")
                    self.app.remove("/evo/d")
                    name = f"/data {turn % 4}"
                    self.app.put(f"/evo{name}", noise(700_000, turn))                  # проходит по всему свободному месту тома
                    kept[name] = noise(700_000, turn)
                    self.assertEqual(self.app.get(f"/evo{name}"), kept[name])
                self.app.flush("/evo")
                self.assertEqual(self.sound(disk.image()).files(), kept)
                self.detach("evo")

    def test_bad_block_ahead(self):
        """В папке один сектор не читается. Кусок с ним не прочтётся, но файлы до него — на месте, и диск не мучают без конца."""
        names = [f"name {n}" for n in range(400)]
        image = make("fat16", {"many": {n: b"" for n in names}}, blocks=1 << 15, cluster=4)
        entry = re.search(rb"An\0a\0m\0e\0 \0\x0f\0.2\x000\x000\0", image, re.DOTALL)   # запись с длинным именем «name 200»
        disk = self.insert(image)
        disk.set(bad_block=entry.start() // 512)
        reads, _ = self.cost(disk, lambda: [self.app.stat(f"/evo/many/{n}") for n in names[:198]])
        self.assertLess(reads, 40)
        self.refuse("IO", self.app.stat, f"/evo/many/{names[-1]}")
        disk.set(bad_block=-1)
        self.assertEqual(len(self.app.list("/evo/many")), 400)

    def test_shares(self):
        """Кэш на все диски — 1,5 МБ, одной программе на её диски — 384 КБ. Кончилось — диски работают без него. Без дела память возвращается."""
        image = make("fat16", {"many": {n: b"" for n in self.NAMES}, "f": noise(3000)}, blocks=1 << 15, cluster=1)
        before = self.files.memory()[0]
        guest = self.program(ALL_RIGHTS + " disk.source")
        for n in range(3):
            disk = Disk(1 << 15)
            disk.load(image)
            self.attach(f"mine{n}", disk, by=guest)
            self.wait_ready(f"mine{n}")
        for n in range(3):
            self.assertEqual(len(self.app.list(f"/mine{n}/many")), 3000)
            self.assertEqual(self.app.stat(f"/mine{n}/many/{self.NAMES[-1]}")[1], 0)
            self.assertEqual(self.app.get(f"/mine{n}/f"), noise(3000))
        self.assertLess(self.files.memory()[0] - before, (384 + 3 * 60) << 10)
        self.assertGreater(self.files.memory()[0] - before, 384 << 10)
        disk = self.insert(image)                                                       # служба своё получит
        self.app.stat(f"/evo/many/{self.NAMES[-1]}")
        self.assertLessEqual(self.cost(disk, lambda: self.app.stat(f"/evo/many/{self.NAMES[-1]}"))[0], 1)
        held = self.files.memory()[0]
        self.rest(held - (700 << 10))
        self.assertEqual(self.app.stat(f"/evo/many/{self.NAMES[-1]}")[1], 0)

    def test_open_answers(self):
        """Создание идёт одним вызовом FatFs, но ответы — прежние."""
        for kind in ("fat16", "exfat"):
            with self.subTest(kind):
                self.insert(make(kind, {"d": {"x": b"1"}, "ro": File(b"2", attributes=1), "f": b"3"}))
                for how, folder, closed, plain, absent in ((WRITE, "BAD_VALUE", "READ_ONLY", "", "NOT_FOUND"), (WRITE | CREATE, "BAD_VALUE", "READ_ONLY", "", ""), (WRITE | NEW, "EXISTS", "EXISTS", "EXISTS", "")):
                    for name, answer in (("d", folder), ("ro", closed), ("f", plain), ("absent", absent), ("d/y/z", "NOT_FOUND")):
                        if answer:
                            self.refuse(answer, self.app.open_file, f"/evo/{name}", how)
                        else:
                            self.app.close_file(self.app.open_file(f"/evo/{name}", how)[0])
                    if not absent:
                        self.app.remove("/evo/absent")
                self.assertEqual(self.app.walk("/evo"), {"/evo/d": None, "/evo/d/x": b"1", "/evo/ro": b"2", "/evo/f": b"3"})
                self.detach("evo")


if __name__ == "__main__":
    unittest.main()
