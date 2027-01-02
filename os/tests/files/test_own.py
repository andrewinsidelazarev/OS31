"""Свои папки приложения с диска: /app и /data. Где они на самом деле, говорит служба programs; здесь за неё — проверка."""
import unittest

from bench import ABI, CREATE, E, EMPTY, F, NEW, READ, WRITE, App, FilesTest, advance, host, images

KINDS = ("fat16", "fat32", "exfat")


class OwnFoldersTest(FilesTest):
    def setUp(self) -> None:
        super().setUp()
        self.tree = {"GAMES": {"Hello.app": {"program.elf": images.File(b"ELF"), "levels": {"1.map": images.File(b"map one")}}, "other.txt": images.File(b"x")}, "secret.txt": images.File(b"private")}

    def hello(self, bundle: str = "/evo/GAMES/Hello.app", rights: str = "", name: str = "hello", copy: str = "", data: str | None = None) -> App:
        app = App(rights, name=name)
        self.processes.append(app)
        app.placed(bundle, copy, f"{bundle.rpartition('/')[0]}/data/{name}" if data is None else data)
        return app

    def test_own_folders(self):
        for kind in KINDS:
            with self.subTest(kind):
                disk = self.insert(images.make(kind, self.tree))
                app = self.hello()
                self.assertEqual(sorted(app.list("/app")), ["levels", "program.elf"])
                self.assertEqual(app.get("/app/levels/1.map"), b"map one")
                self.assertEqual(app.get("/app/x/../levels//1.map"), b"map one")
                # Записей ещё нет, а папка уже выглядит папкой
                self.assertEqual(app.stat("/data")[0], F["IS_FOLDER"])
                self.assertEqual(app.list("/data"), {})
                self.assertGreater(app.space("/data")[1], 0)
                self.refuse("NOT_FOUND", app.stat, "/data/save.1")
                self.refuse("NOT_FOUND", app.open_file, "/data/save.1")
                self.assertNotIn("data", self.app.list("/evo/GAMES"))
                app.put("/data/save.1", b"level 7")
                self.assertEqual(app.get("/data/save.1"), b"level 7")
                self.assertEqual(self.app.get("/evo/GAMES/data/hello/save.1"), b"level 7")
                app.rename("/data/save.1", "/data/save.2")
                app.folder("/data/deep")
                app.put("/data/deep/a", b"1")
                self.assertEqual(sorted(app.list("/data")), ["deep", "save.2"])
                app.remove("/data/save.2")
                self.app.flush("/evo")
                self.detach("evo")
                self.sound(disk.image())

    def test_data_in_bundle(self):
        """Первая запись создаёт data внутри пакета. Путь /app остаётся доступен только для чтения."""
        for kind in KINDS:
            with self.subTest(kind):
                disk = self.insert(images.make(kind, self.tree))
                bundle = "/evo/GAMES/Hello.app"
                app = self.hello(data=bundle + "/data")
                self.assertEqual(app.list("/data"), {})
                self.assertNotIn("data", self.app.list(bundle))
                app.put("/data/level", b"7")
                app.folder("/data/slots")
                app.rename("/data/level", "/data/slots/first")
                self.assertEqual(app.get("/data/slots/first"), b"7")
                self.assertEqual(self.app.get(bundle + "/data/slots/first"), b"7")
                self.assertNotIn("data", self.app.list("/evo/GAMES"))
                self.refuse("READ_ONLY", app.put, "/app/data/slots/first", b"x")
                self.refuse("READ_ONLY", app.rename, "/data/slots/first", "/app/program.elf")
                self.assertEqual(app.get("/app/program.elf"), b"ELF")
                self.app.flush("/evo")
                self.detach("evo")
                self.sound(disk.image())

    def test_bundle_neighbours(self):
        """Пакеты с одинаковыми именами на двух картах сохраняют независимые записи."""
        for disk in ("evo", "tang"):
            self.insert(images.make("fat32", self.tree), name=disk)
        first = self.hello(data="/evo/GAMES/Hello.app/data")
        second = self.hello("/tang/GAMES/Hello.app", data="/tang/GAMES/Hello.app/data")
        first.folder("/data/slots")
        first.put("/data/a", b"1")
        second.put("/data/a", b"2")
        self.assertEqual((first.get("/data/a"), second.get("/data/a")), (b"1", b"2"))
        self.assertEqual(list(second.list("/data")), ["a"])
        self.refuse("DENIED", first.get, "/tang/GAMES/Hello.app/data/a")
        self.refuse("DENIED", second.put, "/data/../evo/GAMES/Hello.app/data/a", b"x")

    def test_missing_bundle(self):
        """Каталог GAMES остался, сам пакет перенесли или заменили карту."""
        disk = self.insert(images.make("fat32", self.tree))
        bundle = "/evo/GAMES/Hello.app"
        app = self.hello(rights="files.write", data=bundle + "/data")
        self.app.rename(bundle, "/evo/GAMES/Moved.app")
        self.refuse("NOT_FOUND", app.put, "/data/a", b"1")
        self.refuse("NOT_FOUND", app.folder, "/data/slots")
        self.refuse("NOT_FOUND", app.rename, "/evo/GAMES/other.txt", "/data/b")
        self.assertEqual(sorted(self.app.list("/evo/GAMES")), ["Moved.app", "other.txt"])
        self.app.flush("/evo")
        disk.swap(images.make("fat32", {"GAMES": {"Other.app": {}}}))
        advance(5000)
        self.app.check("/evo")
        self.refuse("NOT_FOUND", app.put, "/data/level", b"2")
        self.assertEqual(list(self.app.list("/evo/GAMES")), ["Other.app"])

    def test_data_link_to_another_bundle(self):
        """Ссылкой вместо data нельзя дать приложению доступ к записям соседнего пакета."""
        self.insert(images.make("fat32", self.tree))
        other = "/evo/GAMES/Other.app"
        self.app.folder(other)
        self.app.folder(other + "/data")
        self.app.put(other + "/data/level", b"9")
        self.app.link("/evo/GAMES/Hello.app/data", other + "/data")
        app = self.hello(data="/evo/GAMES/Hello.app/data")
        self.refuse("DENIED", app.list, "/data")
        self.refuse("DENIED", app.put, "/data/level", b"1")
        self.assertEqual(self.app.get(other + "/data/level"), b"9")

    def test_first_step_may_be_a_folder(self):
        self.insert(images.make("fat32", self.tree))
        app = self.hello()
        app.folder("/data/slots")
        self.assertEqual(list(self.app.list("/evo/GAMES/data/hello")), ["slots"])
        self.refuse("NOT_FOUND", app.folder, "/data/no/such")
        self.refuse("EXISTS", app.folder, "/data")

    def test_neighbours_do_not_meet(self):
        """Две программы в одной папке: записи у каждой свои."""
        self.insert(images.make("fat32", self.tree))
        first, second = self.hello(), self.hello("/evo/GAMES/Second.app", name="second")
        first.put("/data/a", b"1")
        second.put("/data/a", b"2")
        self.assertEqual((first.get("/data/a"), second.get("/data/a")), (b"1", b"2"))
        self.assertEqual(sorted(self.app.list("/evo/GAMES/data")), ["hello", "second"])

    def test_nothing_else_is_open(self):
        self.insert(images.make("fat32", self.tree))
        app = self.hello()
        for path in ("/evo/secret.txt", "/evo/GAMES/other.txt", "/evo", "/evo/GAMES/Hello.app/program.elf"):
            self.refuse("DENIED", app.stat, path)
        for path in ("/app/../evo/secret.txt", "/data/../../evo/secret.txt"):
            self.refuse("DENIED", app.stat, path)
        self.refuse("NOT_FOUND", app.stat, "/app/../secret.txt")                        # точки считаются по видимому пути: выше /app — корень
        for how in (WRITE, WRITE | CREATE, READ | WRITE, WRITE | CREATE | EMPTY, WRITE | NEW):
            self.refuse("READ_ONLY", app.open_file, "/app/program.elf", how)
        for step in (lambda: app.remove("/app/program.elf"), lambda: app.folder("/app/new"), lambda: app.rename("/app/program.elf", "/data/mine"), lambda: app.path("SET", "/app/program.elf", F["SET_TIME"], 1)):
            self.refuse("READ_ONLY", step)
        app.put("/data/a", b"1")
        self.refuse("READ_ONLY", app.rename, "/data/a", "/app/a")
        self.refuse("DENIED", app.rename, "/data/a", "/evo/a")
        for step in (lambda: app.remove("/data"), lambda: app.rename("/data", "/data/b"), lambda: app.rename("/data/a", "/data"), lambda: app.open_file("/data"), lambda: app.open_file("/app")):
            self.refuse("BAD_VALUE", step)
        self.refuse("BAD_VALUE", app.flush, "/data")
        self.refuse("BAD_VALUE", app.check, "/app")
        self.assertEqual(app.get("/data/a"), b"1")
        self.assertEqual(self.app.get("/evo/GAMES/Hello.app/program.elf"), b"ELF")

    def test_rights_add_up(self):
        """Право files.write открывает и диск; первая запись в /data может быть и переносом."""
        self.insert(images.make("fat32", self.tree))
        app = self.hello(rights="files.write")
        app.rename("/evo/secret.txt", "/data/taken.txt")
        self.assertEqual(app.get("/data/taken.txt"), b"private")
        app.rename("/data/taken.txt", "/evo/back.txt")
        self.assertEqual(app.get("/evo/back.txt"), b"private")
        reader = self.hello(rights="files", name="reader")
        self.assertEqual(reader.get("/evo/back.txt"), b"private")
        reader.put("/data/copy", b"c")
        self.refuse("DENIED", reader.put, "/evo/copy", b"c")

    def test_who_has_no_folders(self):
        self.insert(images.make("fat32", self.tree))
        for path in ("/app", "/data", "/app/x"):
            self.refuse("NOT_FOUND", self.app.stat, path)                               # модуль самой ОС
            for whole in ("/evo", "/", "/evo/x/.."):                                    # целый диск своей папкой не бывает
                self.refuse("DENIED", self.hello(whole, data=whole).stat, path)
            self.refuse("NOT_FOUND", self.hello("/gone/a/b.app").stat, path)            # диска нет
            self.refuse("DENIED", self.hello("relative/b.app", data="relative").stat, path)
        self.assertEqual(sorted(self.app.list("/")), ["evo", "sys"])

    def test_application_of_the_system(self):
        """Приложение самой ОС: на её диске ему открыты только его записи."""
        service = self.program(kind=host.SERVICE)
        service.folder("/sys/t.app")
        service.put("/sys/t.app/program.elf", b"t")
        app = self.hello("/sys/t.app", name="t", data="/sys/data/t")
        self.assertEqual(app.get("/app/program.elf"), b"t")
        self.assertEqual(app.list("/data"), {})
        app.put("/data/a.new", b"1")
        app.rename("/data/a.new", "/data/a")
        app.put("/data/a.new", b"22")
        app.rename("/data/a.new", "/data/a")                                            # новый файл встаёт на место прежнего
        self.assertEqual((list(app.list("/data")), app.get("/data/a"), service.get("/sys/data/t/a")), (["a"], b"22", b"22"))
        self.refuse("READ_ONLY", app.put, "/app/program.elf", b"x")
        for path in ("/sys/t.app/program.elf", "/sys/data/other", "/data/../sys/new"):
            self.refuse("DENIED", app.put, path, b"x")
        self.assertEqual(sorted(service.list("/sys")), ["data", "t.app"])

    def test_system_disk_for_strangers(self):
        """Чужой программе на диске ОС открыта только папка SYSTEM31: журналы и записи других приложений ей не прочесть даже с правами."""
        service = self.program(kind=host.SERVICE)
        for path in ("/sys/SYSTEM31", "/sys/SYSTEM31/FONTS", "/sys/data", "/sys/data/Music"):
            service.folder(path)
        for path in ("/sys/journal1.txt", "/sys/SYSTEM31/FONTS/a.ttf", "/sys/data/Music/queue.txt"):
            service.put(path, b"x")
        stranger = self.hello("/evo/GAMES/Hello.app", rights="files files.write", data="/evo/GAMES/data/hello")
        self.assertEqual((stranger.list("/sys/SYSTEM31"), stranger.get("/sys/SYSTEM31/FONTS/a.ttf")), (service.list("/sys/SYSTEM31"), b"x"))
        for path in ("/sys/journal1.txt", "/sys/data/Music/queue.txt", "/sys/SYSTEM31/../journal1.txt", "/sys/SYSTEM310", "/sys"):
            self.refuse("DENIED", stranger.stat, path)
            self.refuse("DENIED", stranger.open_file, path)
            self.refuse("DENIED", stranger.list, path)
        ours = self.hello("/sys/SYSTEM31/APPS/Music.app", rights="files", name="music", data="/sys/data/Music")
        self.assertEqual((ours.get("/sys/journal1.txt"), ours.get("/data/queue.txt")), (b"x", b"x"))

    def test_password_in_zifi_ini(self):
        """Пароль Wi-Fi лежит в zifi.ini обычным текстом. Хозяин и сама ОС его читают, программа с диска — нет, как она ни назови файл."""
        for kind in KINDS:
            with self.subTest(kind):
                self.insert(images.make(kind, self.tree | {"zifi": {"zifi.ini": images.File(b"password=x"), "OS.SPG": images.File(b"spg")}}))
                stranger = self.hello(rights="files files.write")
                for path in ("/evo/zifi/zifi.ini", "/evo/ZIFI/Zifi.INI", "/evo/zifi/zifi.ini.", "/evo/zifi/zifi.ini ", "/evo/zifi./zifi.ini", "/evo/zifi/../zifi//zifi.ini"):
                    with self.assertRaises(host.OsError, msg=path):
                        stranger.get(path)
                stranger.link("/evo/trap", "/evo/zifi/zifi.ini")
                for step in (lambda: stranger.get("/evo/trap"), lambda: stranger.rename("/evo/zifi/zifi.ini", "/evo/a"), lambda: stranger.rename("/evo/zifi", "/evo/b"),
                             lambda: stranger.remove("/evo/zifi/zifi.ini"), lambda: stranger.put("/evo/zifi/zifi.ini", b""), lambda: stranger.rename("/evo/secret.txt", "/evo/zifi/zifi.new")):
                    self.refuse("DENIED", step)
                self.assertEqual((stranger.get("/evo/zifi/OS.SPG"), stranger.stat("/evo/zifi/zifi.ini")[1]), (b"spg", 10))
                for ours in (self.app, self.hello("/sys/SYSTEM31/APPS/Viewer.app", rights="files", name="viewer", data="/sys/data/Viewer")):
                    self.assertEqual(ours.get("/evo/zifi/zifi.ini"), b"password=x")
                self.detach("evo")

    def test_read_only_disk(self):
        self.insert(images.make("fat32", self.tree), flags=ABI["BLOCK_FLAG_REMOVABLE"] | ABI["BLOCK_FLAG_READ_ONLY"])
        app = self.hello()
        self.assertEqual(app.get("/app/levels/1.map"), b"map one")
        self.assertEqual(app.list("/data"), {})
        self.refuse("READ_ONLY", app.put, "/data/a", b"1")

    def test_another_card(self):
        """Карту сменили: на новой нет папки программы, и заводить её там незачем."""
        disk = self.insert(images.make("fat32", self.tree))
        app = self.hello()
        app.put("/data/a", b"1")
        self.app.flush("/evo")
        disk.swap(images.make("fat32", {"foto.jpg": images.File(b"j")}))
        advance(5000)
        self.app.check("/evo")
        self.refuse("NOT_FOUND", app.put, "/data/b", b"2")
        self.refuse("NOT_FOUND", app.folder, "/data/b")
        self.assertEqual(list(self.app.list("/evo")), ["foto.jpg"])

    def test_disk_names_are_taken(self):
        for name in ("app", "data", "sys"):
            with self.assertRaises(host.OsError) as caught:
                self.attach(name, host.Disk(64))
            self.assertEqual(caught.exception.status, E["BAD_VALUE"])

    def test_long_paths(self):
        self.insert(images.make("fat32", self.tree))
        app = self.hello()
        self.refuse("BAD_VALUE", app.stat, "/data/" + "x" * 1010)
        self.refuse("NOT_FOUND", app.stat, "/data/" + "y" * 200 + "/" + "x" * 200)


if __name__ == "__main__":
    unittest.main()
