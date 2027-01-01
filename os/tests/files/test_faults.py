"""Сбои: смена и пропажа носителя, ошибки чтения и записи, выключение питания, перезапуск служб."""
import unittest

from bench import ABI, CREATE, E, F, READ, WRITE, Disk, FilesTest, OsError, advance, host, images
from images import File, make
from test_read import KINDS, noise


class MediaTest(FilesTest):
    def test_other_card(self):
        for kind in ("fat16", "exfat"):
            with self.subTest(kind):
                first, second = make(kind, {"a": noise(9000), "одинаковый": noise(9000, 1)}, label="ONE"), make(kind, {"b": b"2", "одинаковый": noise(9000, 2)}, label="TWO")
                disk = self.insert(first)
                reader, _ = self.app.open_file("/evo/одинаковый")
                writer, _ = self.app.open_file("/evo/new", READ | WRITE | CREATE)
                self.app.write(writer, 0, noise(700))
                disk.swap(second)
                self.refuse("NO_MEDIA", self.app.read, reader, 5000, 100)               # ни байта с чужой карты
                self.refuse("NO_MEDIA", self.app.write, writer, 700, b"x")
                self.assertEqual(self.app.get("/evo/одинаковый"), noise(9000, 2))
                self.refuse("NO_MEDIA", self.app.read, reader, 0, 100)
                self.refuse("NO_MEDIA", self.app.close_file, reader)
                self.refuse("NO_MEDIA", self.app.close_file, writer)
                self.refuse("BAD_HANDLE", self.app.close_file, writer)
                self.assertEqual(sorted(self.app.list("/evo")), ["b", "одинаковый"])
                self.assertEqual(self.app.volumes()["evo"]["label"], "TWO")
                advance(3000)
                self.app.list("/evo")
                self.assertEqual(disk.image(), second)                                  # на новую карту ничего не легло
                self.detach("evo")

    def test_new_card_is_found_by_first_call(self):
        for call in (lambda a: a.get("/evo/b"), lambda a: a.stat("/evo/b"), lambda a: a.space("/evo"), lambda a: a.list("/evo")):
            for rest in (0, 2500):
                disk = self.insert(make("fat16", {"a": b"1"}))
                self.app.list("/evo")
                advance(rest)
                disk.swap(make("fat16", {"b": b"2"}))
                if rest or call is not None:
                    try:
                        call(self.app)
                    except OsError:                                                     # FatFs ответила из памяти: файла b на прежней карте нет
                        self.assertEqual(rest, 0)
                        advance(2500)
                        call(self.app)
                self.detach("evo")

    def test_removed(self):
        disk = self.insert(make("fat16", {"a": noise(9000)}))
        number, _ = self.app.open_file("/evo/a")
        disk.set(present=0)
        self.refuse("NO_MEDIA", self.app.read, number, 0, 9000)
        self.assertEqual(self.app.volumes()["evo"]["state"], F["VOLUME_EMPTY"])
        self.assertNotIn("evo", self.app.list("/"))
        self.refuse("NO_MEDIA", self.app.list, "/evo")
        self.refuse("NO_MEDIA", self.app.put, "/evo/b", b"1")
        self.app.check("/evo")
        disk.set(present=1)                                                             # вставили ту же карту
        self.assertEqual(self.app.get("/evo/a"), noise(9000))
        self.refuse("NO_MEDIA", self.app.read, number, 0, 9000)
        self.assertEqual(self.app.volumes()["evo"]["state"], F["VOLUME_READY"])

    def test_vanished_in_the_middle(self):  # носитель пропадает на каждом шагу по очереди: ни одного зависания и порчи
        image = make("fat16", {"a": noise(30000), "d": {"e": noise(5000)}}, scatter=1)
        for kind_of_work in range(4):
            for step in range(1, 26, 2):
                disk = self.insert(image)
                disk.set(vanish_after=step)
                try:
                    if kind_of_work == 0:
                        self.app.get("/evo/a", 5000)
                    elif kind_of_work == 1:
                        self.app.put("/evo/new", noise(20000), 3000)
                    elif kind_of_work == 2:
                        self.app.rename("/evo/d/e", "/evo/a")
                    else:
                        self.app.walk("/evo")
                except OsError as error:
                    self.assertEqual(host.ERRORS[error.status], "OS_E_NO_MEDIA")
                disk.set(present=1, vanish_after=0)
                got = self.app.walk("/evo")
                whole = list(got.values())
                self.assertTrue(noise(30000) in whole or got["/evo/a"] == noise(5000))  # цел, хотя бы и под временным именем, — или замена удалась
                self.assertTrue(noise(5000) in whole)
                self.shared(images.check(disk.image()))
                self.detach("evo")

    def shared(self, report) -> None:
        """Двое на одних кластерах — только один и тот же файл под двумя именами: старым и новым."""
        for error in report.errors:
            if "у двоих" in error:
                one, two = (report.tree[p] for p in error.partition(": ")[2].split(" и "))
                self.assertEqual((one.clusters, one.data), (two.clusters, two.data), error)

    def test_disk_detached(self):
        self.insert(make("fat16", {"a": noise(9000)}))
        number, _ = self.app.open_file("/evo/a")
        self.detach("evo")
        self.refuse("NO_MEDIA", self.app.read, number, 0, 10)
        self.refuse("NO_MEDIA", self.app.close_file, number)
        self.refuse("NOT_FOUND", self.app.list, "/evo")
        self.insert(make("fat16", {"b": b"2"}))
        self.refuse("NO_MEDIA", self.app.read, number, 0, 10)                           # старый номер к новому диску не подходит
        self.assertEqual(self.app.walk("/evo"), {"/evo/b": b"2"})

    def test_disk_module_died(self):
        self.insert(make("fat16", {"a": noise(9000)}))
        number, _ = self.app.open_file("/evo/a")
        self.source.stop()
        self.source = None
        self.refuse("NO_MEDIA", self.app.read, number, 0, 10)
        for _ in range(200):
            if "evo" not in self.app.volumes():
                break
        self.assertEqual(list(self.app.volumes()), ["sys"])
        self.insert(make("fat16", {"b": b"2"}))                                         # модуль запущен снова
        self.assertEqual(self.app.walk("/evo"), {"/evo/b": b"2"})

    def test_write_protect_changes(self):
        removable, closed = ABI["BLOCK_FLAG_REMOVABLE"], ABI["BLOCK_FLAG_READ_ONLY"]
        disk = self.insert(make("fat16", {"a": b"1"}), flags=removable | closed)
        self.refuse("READ_ONLY", self.app.put, "/evo/b", b"2")
        self.refuse("READ_ONLY", self.app.remove, "/evo/a")
        self.refuse("READ_ONLY", self.app.folder, "/evo/d")
        self.refuse("READ_ONLY", self.app.rename, "/evo/a", "/evo/b")
        self.assertEqual(self.app.volumes()["evo"]["flags"], F["VOLUME_READ_ONLY"] | F["VOLUME_REMOVABLE"])
        self.assertEqual(disk.counts()["writes"], 0)
        disk.set(flags=removable)                                                       # пользователь разрешил запись
        self.app.check("/evo")
        self.app.put("/evo/b", b"2")
        self.assertEqual(self.app.volumes()["evo"]["flags"], F["VOLUME_REMOVABLE"])
        disk.set(flags=removable | closed)
        self.app.check("/evo")
        self.refuse("READ_ONLY", self.app.put, "/evo/c", b"3")
        self.assertEqual(self.sound(disk.image()).files(), {"/a": b"1", "/b": b"2"})


class ErrorsTest(FilesTest):
    def test_one_read_error(self):  # сбой был и прошёл: файл работает дальше
        for kind in KINDS:
            for scatter in (None, 1):
                with self.subTest(kind=kind, scatter=scatter):
                    disk = self.insert(make(kind, {"a": noise(60000)}, scatter=scatter))
                    number, _ = self.app.open_file("/evo/a")
                    self.app.read(number, 0, 700)
                    disk.set(fail_reads=2)                                              # два: кусок таблицы, который не прочёлся, служба читает ещё раз
                    self.refuse("IO", self.app.read, number, 30000, 1000)
                    disk.set(fail_reads=0)
                    self.assertEqual(self.app.read(number, 30000, 1000), noise(60000)[30000:31000])
                    self.assertEqual(self.app.read(number, 0, 60000), noise(60000))
                    self.app.close_file(number)
                    self.detach("evo")

    def test_bad_block(self):
        image = make("fat16", {"a": noise(60000), "b": noise(5000, 2)})
        place = image.find(noise(60000)[30208:30720]) // 512
        self.assertGreater(place, 0)
        disk = self.insert(image)
        disk.set(bad_block=place)
        self.refuse("IO", self.app.get, "/evo/a")
        number, _ = self.app.open_file("/evo/a")
        self.assertEqual(self.app.read(number, 0, 25000), noise(60000)[:25000])
        self.assertEqual(self.app.read(number, 40000, 1000), noise(60000)[40000:41000])
        self.assertEqual(self.app.get("/evo/b"), noise(5000, 2))

    def test_torn_exfat_entry(self):  # одна испорченная запись не прячет остальные файлы папки
        names = [f"Файл с длинным именем номер {n}" for n in range(12)]
        good = make("exfat", {name: name.encode() for name in names})
        place = good.find("номер 5".encode("utf-16-le")) // 32 * 32
        at = place
        while good[at] != 0x85:
            at -= 32
        for torn, byte in ((at + 2, 0x55), (at + 32, 0x40), (at + 32, 0x85), (at + 64, 0x41), (at + 1, 0), (at + 1, 18), (at + 1, 1), (at + 96, 0x85)):
            with self.subTest(torn=torn - at, byte=byte):
                image = bytearray(good)
                image[torn] = byte
                disk = self.insert(bytes(image))
                self.assertEqual(list(self.app.list("/evo")), [n for n in names if n != names[5]])
                self.assertEqual(self.app.get(f"/evo/{names[11]}"), names[11].encode())
                self.app.put("/evo/новый", b"new")
                self.app.remove(f"/evo/{names[6]}")
                self.app.flush("/evo")
                self.assertEqual(images.check(disk.image()).files()["/новый"], b"new")
                self.detach("evo")

    def test_write_error(self):
        for kind in KINDS:
            with self.subTest(kind):
                disk = self.insert(make(kind, {"a": noise(9000), "b": noise(3000, 2)}))
                reader, _ = self.app.open_file("/evo/b")
                number, _ = self.app.open_file("/evo/a", READ | WRITE)
                disk.set(fail_writes=1)
                self.refuse("IO", self.app.write, number, 0, noise(40000, 3))
                self.refuse("IO", self.app.read, number, 0, 10)                         # том открывается заново, прежние файлы — нет
                self.refuse("IO", self.app.close_file, number)
                self.refuse("IO", self.app.close_file, reader)
                self.assertEqual(self.app.get("/evo/b"), noise(3000, 2))
                self.app.put("/evo/c", noise(5000, 4))
                self.app.flush("/evo")
                report = images.check(disk.image())
                self.assertEqual(report.errors, [])
                self.assertEqual((report.files()["/b"], report.files()["/c"]), (noise(3000, 2), noise(5000, 4)))
                self.detach("evo")

    def test_every_write_fails_in_turn(self):  # какая бы запись ни сорвалась — чужие файлы целы, а программа узнала
        for kind in KINDS:
            tree = {"чужой": noise(20000), "старый": noise(9000, 1), "папка": {"x": noise(2000, 2)}}
            image, step, silent = make(kind, tree), 0, 0
            while True:
                disk = self.insert(image)
                disk.set(fail_write_after=step + 1)
                failed = []
                for action in (lambda: self.app.put("/evo/new", noise(5000, 5), 1500), lambda: self.app.rename("/evo/new", "/evo/старый"), lambda: self.app.folder("/evo/папка/y"),
                               lambda: self.app.remove("/evo/папка/x"), lambda: self.app.flush("/evo")):
                    try:
                        action()
                    except OsError as error:
                        failed.append(host.ERRORS[error.status])
                hit = disk.state()[0].fail_write_after == 0
                report = images.check(disk.image())
                # Если запись прервалась между основной FAT и её копией, таблицы могут различаться.
                allowed = {"таблицы FAT разные"} if hit else set()
                if failed and kind == "exfat":          # набор записей о файле лёг на диск наполовину; его пропускают
                    allowed |= {e for e in report.errors if "рваный" in e or "набора записей не сходится" in e or "запись 0xc" in e}
                if failed:
                    MediaTest.shared(self, report)
                    allowed |= {e for e in report.errors if "у двоих" in e}
                self.assertLessEqual(set(report.errors), allowed, (kind, step))
                self.assertEqual(report.files()["/чужой"], noise(20000), (kind, step))
                if not failed:
                    self.assertEqual(report.files(), {"/чужой": noise(20000), "/старый": noise(5000, 5)}, (kind, step))
                    silent += hit
                self.detach("evo")
                if not hit:
                    break
                step += 1
            self.assertGreater(step, 10)
            self.assertLess(silent, step // 2, kind)                                    # об остальных сбоях программа узнаёт


class PowerTest(FilesTest):
    def test_saved_by_itself(self):
        import time
        for kind in KINDS:
            with self.subTest(kind):
                disk = self.insert(make(kind))
                number, _ = self.app.open_file("/evo/f", READ | WRITE | CREATE)
                self.app.write(number, 0, noise(5000))
                advance(2100)
                for _ in range(100):                                                    # поток диска просыпается сам, его никто не зовёт
                    if images.check(disk.image()).files() == {"/f": noise(5000)}:
                        break
                    advance(100)                                                        # ПК занят: поток мог взглянуть на часы уже после скачка
                    time.sleep(0.01)
                self.assertEqual(self.sound(disk.image()).files(), {"/f": noise(5000)})
                self.app.write(number, 5000, b"more")                                   # и дальше работает
                self.app.close_file(number)
                self.assertEqual(self.sound(disk.image()).files(), {"/f": noise(5000) + b"more"})
                self.detach("evo")

    def test_sync(self):
        disk = self.insert(make("fat32"))
        number, _ = self.app.open_file("/evo/f", WRITE | CREATE)
        self.app.write(number, 0, noise(700))
        before = disk.counts()["syncs"]
        self.app.do("SYNC", number)
        self.assertGreater(disk.counts()["syncs"], before)
        self.assertEqual(self.sound(disk.image()).files(), {"/f": noise(700)})

    def test_power_off_at_any_moment(self):
        """Питание выключают после каждой записи на диск. Закрытое раньше должно остаться целым."""
        for kind in KINDS:
            with self.subTest(kind):
                tree = {"чужой": noise(20000), "старый": noise(9000, 1), "папка": {"x": noise(2000, 2)}}
                image = make(kind, tree, scatter=2)
                disk = self.insert(image)
                disk.set(logging=1)
                marks = []                                                              # сколько записей было, когда действие закончилось
                app = self.app
                wanted = {"/чужой": noise(20000)}
                app.put("/evo/Новый файл", noise(7000, 5), 1500)
                marks.append((len(disk.log()), {**wanted, "/Новый файл": noise(7000, 5), "/старый": noise(9000, 1), "/папка/x": noise(2000, 2)}))
                app.rename("/evo/Новый файл", "/evo/старый")
                marks.append((len(disk.log()), {**wanted, "/старый": noise(7000, 5), "/папка/x": noise(2000, 2)}))
                app.remove("/evo/папка/x")
                app.folder("/evo/папка/y")
                app.put("/evo/папка/y/z", noise(100, 6))
                marks.append((len(disk.log()), {**wanted, "/старый": noise(7000, 5), "/папка/y/z": noise(100, 6)}))
                state = bytearray(image)
                for index, (block, data) in enumerate(disk.log(), 1):
                    state[block * 512:block * 512 + len(data)] = data
                    report = images.check(bytes(state))
                    MediaTest.shared(self, report)
                    files = report.files()
                    self.assertEqual(files.get("/чужой"), noise(20000), index)
                    # Замена файла: в любой миг цел либо прежний, либо новый — пусть и под временным именем.
                    whole = list(files.values())
                    self.assertTrue(noise(9000, 1) in whole or noise(7000, 5) in whole, index)
                    for mark, content in marks:
                        if index == mark:
                            self.assertEqual((report.errors, files), ([], content))
                self.detach("evo")


class RestartTest(FilesTest):
    def test_service_restarted(self):
        disk = self.insert(make("fat16", {"a": b"1"}))
        self.app.put("/sys/s", b"s")
        number, _ = self.app.open_file("/evo/a")
        self.files.stop(restart=True)
        self.source.stop()
        self.source = None
        self.start()
        self.refuse("RESTARTED", self.app.read, number, 0, 1)
        self.refuse("NO_MEDIA", self.app.read, number, 0, 1)
        self.refuse("NO_MEDIA", self.app.close_file, number)
        self.assertEqual(self.app.get("/sys/s"), b"s")
        self.disks.clear()
        self.attach("evo", disk)
        self.wait_ready("evo")
        self.assertEqual(self.app.get("/evo/a"), b"1")

    def test_no_leaks(self):
        """Сто кругов работы и подключений: память возвращается вся."""
        def round_() -> None:
            for kind in ("fat16", "exfat"):
                disk = self.insert(make(kind, {"a": noise(9000), "d": {"b": b"2"}}, blocks=6000, cluster=1))
                number, _ = self.app.open_file("/evo/a")
                self.app.read(number, 5000, 100)                                        # с картой кусков
                self.app.where(number)
                self.app.path("LIST", "/evo", 0, room=40)                               # папка прочитана не до конца
                self.app.put("/evo/x", noise(3000))
                self.app.rename("/evo/x", "/evo/a2")
                self.refuse("NOT_FOUND", self.app.get, "/evo/нет")
                app = self.program()
                app.open_file("/evo/d/b", WRITE)
                app.stop()
                disk.swap(make(kind, {"c": b"3"}, blocks=6000, cluster=1))
                advance(3000)
                self.app.get("/evo/c")
                self.refuse("NO_MEDIA", self.app.close_file, number)
                self.detach("evo")
            self.app.put("/sys/f", noise(3000))
            self.app.get("/sys/f")
            self.app.volumes()

        def measure() -> tuple:
            import time
            for _ in range(200):                                                        # потоки отключённых дисков доделывают своё
                self.app.volumes()
                if host.host().host_threads(self.files.pointer) == 2:
                    break
                time.sleep(0.005)
            self.app.volumes()
            return self.files.memory(), host.host().host_handles(self.files.pointer), host.host().host_tokens(self.files.pointer)

        round_()
        first = measure()
        for _ in range(12):
            round_()
        self.assertEqual(measure(), first)


if __name__ == "__main__":
    unittest.main()
