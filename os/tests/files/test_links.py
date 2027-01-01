"""Символические ссылки: файл XSym, как у macOS, и всё, что с ним делает служба."""
import hashlib
import time
import unittest

from bench import ABI, CREATE, E, EMPTY, F, NEW, READ, WRITE, App, FilesTest, advance, host, images
from images import File

ITSELF, LINK, FILE, FOLDER = F["ITSELF"], F["IS_LINK"], F["IS_FILE"], F["IS_FOLDER"]
KINDS = ("fat12", "fat16", "fat32", "exfat")


def xsym(target: str) -> bytes:
    """Таким этот файл делает macOS (msdosfs, exfat, smbfs)."""
    text = target.encode()
    head = b"XSym\n%04d\n%s\n" % (len(text), hashlib.md5(text).hexdigest().encode())
    return (head + text + (b"\n" if len(text) < 1024 else b"")).ljust(1067, b" ")


class LinksTest(FilesTest):
    tree = {"GAMES": {"Elite": {"elite.txt": File(b"to the stars")}, "a.txt": File(b"aaa")}, "docs": {}, "note.txt": File(b"note")}

    def two(self) -> None:
        self.evo = self.insert(images.make("fat32", self.tree))
        self.usb = self.insert(images.make("exfat", {"saves": {"one": File(b"1")}}), "usb")

    def test_file_on_every_system(self):
        """Файл ссылки байт в байт такой, как у macOS; прочитанная её ссылка работает."""
        for kind in KINDS:
            with self.subTest(kind):
                disk = self.insert(images.make(kind, {**self.tree, "mac": File(xsym("GAMES/Elite")), "long": File(xsym("./" * 509 + "docs"))}))
                self.app.link("/evo/docs/Элита", "../GAMES/Elite/elite.txt")
                self.assertEqual(self.app.get("/evo/docs/Элита"), b"to the stars")
                self.assertEqual(self.app.get("/evo/mac/elite.txt"), b"to the stars")
                self.assertEqual(self.app.list("/evo/long"), {"Элита": (LINK, 1067, self.app.list("/evo/docs")["Элита"][2])})
                number, size = self.app.open_file("/evo/docs/Элита", READ | ITSELF)
                self.assertEqual((size, self.app.read(number, 0, 2000)), (1067, xsym("../GAMES/Elite/elite.txt")))
                self.app.close_file(number)
                self.app.flush("/evo")
                self.sound(disk.image())
                self.detach("evo")

    def test_system_disk(self):
        self.app.put("/sys/file", b"in flash")
        self.app.link("/sys/link", "file")
        self.assertEqual(self.app.get("/sys/link"), b"in flash")
        self.assertEqual({name: kind for name, (kind, _, _) in self.app.list("/sys").items()}, {"file": FILE, "link": LINK})

    def test_what_is_seen(self):
        self.two()
        self.app.link("/evo/to-file", "note.txt")
        self.app.link("/evo/to-folder", "/evo/GAMES")
        self.app.link("/evo/broken", "nowhere")
        kinds = {name: kind for name, (kind, _, _) in self.app.list("/evo").items()}
        self.assertEqual(kinds, {"GAMES": FOLDER, "docs": FOLDER, "note.txt": FILE, "to-file": LINK, "to-folder": LINK, "broken": LINK})
        self.assertEqual(self.app.stat("/evo/to-file")[:2], (FILE, 4))
        self.assertEqual(self.app.stat("/evo/to-folder")[0], FOLDER)
        self.assertEqual(self.app.stat("/evo/to-file", ITSELF)[:2], (LINK, 1067))
        self.assertEqual(self.app.stat("/evo/note.txt", ITSELF)[:2], (FILE, 4))
        self.assertEqual(sorted(self.app.list("/evo/to-folder")), ["Elite", "a.txt"])
        self.assertEqual(self.app.real("/evo/to-folder/Elite"), "/evo/GAMES/Elite")
        self.assertEqual(self.app.real("/evo/docs"), "/evo/docs")
        self.assertEqual(self.app.real("/evo"), "/evo")
        self.assertEqual(self.app.real("/"), "/")
        self.assertEqual(self.app.real("/evo/to-file", ITSELF), "note.txt")
        self.assertEqual(self.app.real("/evo/broken", ITSELF), "nowhere")
        for step in (self.app.stat, self.app.open_file, self.app.list, self.app.real, lambda p: self.app.path("SET", p, F["SET_TIME"], 1)):
            self.refuse("NOT_FOUND", step, "/evo/broken")
            self.refuse("NOT_FOUND", step, "/evo/broken/x")
        self.refuse("BAD_VALUE", self.app.real, "/evo/note.txt", ITSELF)
        self.refuse("BAD_VALUE", self.app.list, "/evo/to-file")
        self.refuse("BAD_VALUE", self.app.open_file, "/evo/to-folder")
        self.refuse("TOO_BIG", lambda: self.app.path("REAL", "/evo/to-folder", room=5))

    def test_chains_and_circles(self):
        self.two()
        self.app.link("/evo/l0", "note.txt")
        for i in range(1, 17):
            self.app.link(f"/evo/l{i}", f"l{i - 1}")
        self.assertEqual(self.app.get("/evo/l15"), b"note")                             # шестнадцать ссылок подряд
        self.refuse("NOT_FOUND", self.app.get, "/evo/l16")
        self.app.link("/evo/me", "me")
        self.app.link("/evo/a", "b/x")
        self.app.link("/evo/b", "a")
        self.app.link("/evo/deeper", "deeper/deeper")
        self.app.link("/evo/longer", "longer/" + "x" * 900)
        for path in ("/evo/me", "/evo/a", "/evo/b/1", "/evo/deeper", "/evo/longer"):
            for step in (self.app.stat, self.app.open_file, self.app.list, self.app.real, self.app.space, lambda p: self.app.open_file(p, WRITE | CREATE)):
                self.refuse("NOT_FOUND", step, path)
        for path in ("/evo/me", "/evo/a", "/evo/b", "/evo/deeper"):
            self.app.remove(path)

    def test_other_disk(self):
        self.two()
        self.app.link("/evo/saves", "/usb/saves")
        self.app.link("/usb/games", "/evo/GAMES")
        self.assertEqual(self.app.walk("/evo/saves"), {"/evo/saves/one": b"1"})
        self.app.put("/evo/saves/two", b"22")
        self.app.folder("/evo/saves/deep")
        self.assertEqual(sorted(self.app.list("/usb/saves")), ["deep", "one", "two"])
        self.assertEqual(self.app.get("/usb/games/Elite/elite.txt"), b"to the stars")
        self.assertEqual(self.app.space("/evo/saves"), self.app.space("/usb"))
        # Переименование: пути начинаются на разных дисках, а ведут на один — и наоборот
        self.app.rename("/evo/saves/two", "/usb/moved")
        self.app.rename("/usb/moved", "/evo/saves/back")
        self.assertEqual(self.app.get("/usb/saves/back"), b"22")
        self.refuse("BAD_VALUE", self.app.rename, "/evo/saves/back", "/evo/back")
        self.refuse("BAD_VALUE", self.app.rename, "/evo/note.txt", "/evo/saves/note")
        self.refuse("BAD_VALUE", self.app.rename, "/evo/note.txt", "/usb/note")
        self.refuse("NOT_FOUND", self.app.rename, "/evo/saves/none", "/usb/none")
        self.detach("usb")
        self.refuse("NOT_FOUND", self.app.list, "/evo/saves")
        self.assertEqual(self.app.stat("/evo/saves", ITSELF)[0], LINK)

    def test_link_itself(self):
        """Удаляют и переименовывают ссылку, а не то, на что она указывает."""
        self.two()
        self.app.link("/evo/one", "note.txt")
        self.app.link("/evo/play", "GAMES")
        self.app.rename("/evo/one", "/evo/two")
        self.assertEqual(self.app.get("/evo/two"), b"note")
        self.app.rename("/evo/play", "/evo/docs/play")
        self.refuse("NOT_FOUND", self.app.list, "/evo/docs/play")                       # путь был от прежней папки
        self.app.put("/evo/fresh", b"fresh")
        self.app.rename("/evo/fresh", "/evo/two")                                       # новое имя — ссылка: заменяется она сама
        self.assertEqual((self.app.get("/evo/two"), self.app.get("/evo/note.txt")), (b"fresh", b"note"))
        self.app.link("/evo/again", "GAMES")
        self.app.remove("/evo/again")
        self.app.remove("/evo/docs/play")
        self.assertEqual(sorted(self.app.list("/evo/GAMES")), ["Elite", "a.txt"])
        self.app.link("/evo/again", "GAMES")
        self.app.rename("/evo/again/a.txt", "/evo/again/b.txt")                          # а посреди пути ссылка — уже дорога
        self.app.remove("/evo/again/b.txt")
        self.assertEqual(list(self.app.list("/evo/GAMES")), ["Elite"])

    def test_writing_through(self):
        self.two()
        self.app.link("/evo/one", "note.txt")
        self.app.put("/evo/one", b"rewritten")                                          # EMPTY: опустеть должна цель, а не ссылка
        self.assertEqual(self.app.get("/evo/note.txt"), b"rewritten")
        self.assertEqual(self.app.stat("/evo/one", ITSELF)[0], LINK)
        self.app.link("/evo/later", "docs/later.txt")
        self.app.put("/evo/later", b"created")                                          # цели не было — появилась она
        self.assertEqual(self.app.get("/evo/docs/later.txt"), b"created")
        self.refuse("EXISTS", self.app.open_file, "/evo/one", WRITE | NEW)
        self.refuse("EXISTS", self.app.link, "/evo/one", "x")
        self.refuse("EXISTS", self.app.link, "/evo/docs", "x")
        self.refuse("EXISTS", self.app.folder, "/evo/one")
        self.refuse("EXISTS", self.app.link, "/evo", "x")
        self.refuse("NOT_FOUND", self.app.link, "/evo/none/one", "x")
        self.app.path("SET", "/evo/one", F["SET_TIME"], 1000000000)
        self.assertEqual(self.app.stat("/evo/note.txt")[2], 1000000000)
        self.app.path("SET", "/evo/one", F["SET_TIME"] | ITSELF, 1100000000)
        self.assertEqual((self.app.stat("/evo/note.txt")[2], self.app.stat("/evo/one", ITSELF)[2]), (1000000000, 1100000000))
        # Готовый файл ссылки можно и записать самим: так её копируют
        number, _ = self.app.open_file("/evo/copy", WRITE | CREATE | EMPTY | ITSELF)
        self.app.write(number, 0, xsym("GAMES/a.txt"))
        self.app.close_file(number)
        self.assertEqual(self.app.get("/evo/copy"), b"aaa")
        number, _ = self.app.open_file("/evo/copy", WRITE | EMPTY | ITSELF)
        self.app.write(number, 0, xsym("note.txt"))
        self.app.close_file(number)
        self.assertEqual((self.app.get("/evo/copy"), self.app.get("/evo/GAMES/a.txt")), (b"rewritten", b"aaa"))
        self.app.flush("/evo")
        self.sound(self.evo.image())

    def test_unreadable_link(self):
        """Файл ссылки сейчас не читается. Писать «в неё» нельзя: пропала бы она сама. Ответ — ошибка, и потом всё на месте."""
        image = images.make("fat16", {**self.tree, "one": File(xsym("note.txt"))})
        disk = self.insert(image)
        disk.set(bad_block=image.find(xsym("note.txt")) // 512)
        self.refuse("IO", self.app.put, "/evo/one", b"rewritten")
        self.refuse("IO", self.app.get, "/evo/one")
        self.refuse("IO", self.app.real, "/evo/one", ITSELF)
        disk.set(bad_block=-1)
        self.assertEqual(self.app.stat("/evo/one", ITSELF)[0], LINK)
        self.app.put("/evo/one", b"rewritten")
        self.assertEqual(self.app.get("/evo/note.txt"), b"rewritten")

    def test_damaged_system_disk_is_kept(self):
        """Первый блок диска ОС стёрт, а во втором что-то есть: это не новый диск, и заново его не размечают."""
        self.files.stop(restart=True)
        size = self.system_blocks * 4096

        def ready() -> int:
            self.start()
            self.app = self.program()
            return self.wait_ready("sys")["state"]

        for at in (4096, 4096 + 2048, 2048):
            with self.subTest(at):
                image = bytearray(b"\xFF" * size)
                image[at:at + 16] = b"something of mine"[:16]
                self.system.load(bytes(image))
                self.assertEqual(ready(), F["VOLUME_STRANGE"])
                self.assertEqual(self.system.image(), bytes(image))
                self.files.stop(restart=True)
        self.system.load(b"\xFF" * size)
        self.assertEqual(ready(), F["VOLUME_READY"])                                    # а новый — размечают
        self.app.put("/sys/a", b"1")

    def test_bad_requests(self):
        self.two()
        for data in (b"/evo/x", b"/evo/x\0", b"/evo/x\0a\0b", b"/evo/x\0a\\b", b"/evo/x\0\xFF", b"/evo/x\0" + b"y" * 1025, b"/\0y", b"x\0y"):
            self.refuse("BAD_VALUE", lambda d=data: self.app.do("LINK", data=d))
        self.app.link("/evo/x", "y" * 1024)
        self.assertEqual(self.app.real("/evo/x", ITSELF), "y" * 1024)
        self.refuse("BAD_VALUE", self.app.open_file, "/evo/note.txt", ITSELF)
        self.refuse("BAD_VALUE", self.app.open_file, "/evo/note.txt", READ | 128)
        self.refuse("BAD_VALUE", lambda: self.app.path("SET", "/evo/note.txt", ITSELF))

    def test_only_real_links(self):
        """Обычный файл в 1067 байтов, испорченная или чужая запись — просто файлы."""
        good = xsym("note.txt")
        strange = {"plain": bytes(1067), "sum": good.replace(b"note.txt", b"mote.txt"), "size": good.replace(b"0008", b"0009"), "digits": good.replace(b"0008", b"00x8"), "zero": b"XSym\n0000\n" + hashlib.md5(b"").hexdigest().encode() + b"\n" + b" " * 1024,
                   "short": good[:-1], "long": good + b" ", "nul": xsym("no\0te")}
        self.insert(images.make("fat32", {"note.txt": File(b"note"), **{name: File(data) for name, data in strange.items()}}))
        for name, data in strange.items():
            self.assertEqual(self.app.get(f"/evo/{name}"), data, name)
            self.assertEqual(self.app.stat(f"/evo/{name}", ITSELF)[0], FILE, name)
        self.assertNotIn(LINK, {kind for kind, _, _ in self.app.list("/evo").values()})

    # ---- Права ----

    def test_link_gives_no_rights(self):
        self.two()
        self.app.put("/sys/other", b"")
        weak, reader, writer = (self.program(rights) for rights in ("", "files", "files.write"))
        for app, name in ((weak, "weak"), (reader, "reader"), (writer, "writer")):
            app.placed("/evo/GAMES/X.app", data=f"/evo/data/{name}")
        weak.link("/data/out", "/evo/note.txt")                                         # создать можно, а пройти — нет
        weak.link("/data/up", "../../note.txt")                                         # «..» считается по видимому пути: /data/../../ — это корень
        weak.link("/data/all", "/")
        for path in ("/data/out", "/data/all/evo/note.txt"):
            for step in (weak.stat, weak.open_file, weak.real, lambda p: weak.open_file(p, WRITE | CREATE)):
                self.refuse("DENIED", step, path)
        self.refuse("NOT_FOUND", weak.stat, "/data/up")
        self.refuse("DENIED", weak.rename, "/data/out", "/data/all/evo/x")
        reader.link("/data/out", "/evo/note.txt")
        self.assertEqual(reader.get("/data/out"), b"note")
        self.refuse("DENIED", reader.open_file, "/data/out", WRITE)
        self.refuse("DENIED", reader.link, "/evo/x", "y")
        for target in ("/sys/new", "/sys/settings.txt", "/sys/settings.new"):
            writer.link("/evo/trap", target)
            self.refuse("DENIED", writer.open_file, "/evo/trap", WRITE | CREATE | EMPTY)
            if "settings" in target:
                self.refuse("DENIED", self.app.open_file, "/evo/trap")
            writer.remove("/evo/trap")
        self.assertEqual(list(self.app.list("/sys")), ["other"])

    def test_own_folder_moved(self):
        """Хозяин диска перенёс данные приложения на другой диск и оставил ссылку. Приложению без прав это незаметно."""
        self.two()
        for path in ("/evo/data", "/usb/saves/data", "/usb/saves/data/hello"):
            self.app.folder(path)
        self.app.link("/evo/data/hello", "/usb/saves/data/hello")
        app = self.program("").placed("/evo/GAMES/Hello.app", data="/evo/data/hello")
        self.assertEqual(app.list("/data"), {})
        app.put("/data/level", b"9")
        app.folder("/data/deep")
        app.rename("/data/level", "/data/deep/level")
        self.assertEqual(self.app.get("/usb/saves/data/hello/deep/level"), b"9")
        self.assertEqual(app.real("/data/deep/level"), "/data/deep/level")
        self.refuse("DENIED", app.stat, "/usb/saves/data/hello/deep/level")
        self.app.remove("/evo/data/hello")
        self.app.remove("/evo/data")                                                    # уехала вся папка записей, со всеми играми
        self.app.link("/evo/data", "/usb/saves/data")
        self.assertEqual(app.get("/data/deep/level"), b"9")
        self.app.remove("/evo/data")
        self.app.folder("/evo/data")
        for folder in ("/sys/data", "/sys/data/Other"):
            self.app.folder(folder)
        self.app.put("/sys/data/Other/secret", b"s")
        for target in ("/sys", "/sys/data/Other"):                                      # а на диск ОС так не попасть, и к чужим записям тоже
            self.app.link("/evo/data/hello", target)
            self.refuse("DENIED", app.put, "/data/x", b"1")
            self.refuse("DENIED", app.list, "/data")
            self.app.remove("/evo/data/hello")
        self.assertEqual((sorted(self.app.list("/sys")), list(self.app.list("/sys/data/Other"))), (["data"], ["secret"]))

    def test_own_folder_is_not_a_door(self):
        """Ссылку рядом с программой мог положить её автор: через неё ни целый диск, ни чужая папка не открываются."""
        self.two()
        for path in ("/evo/data", "/evo/hello", "/usb/hello", "/usb/data"):
            self.app.folder(path)
        self.app.put("/evo/hello/secret", b"s")
        app = self.program("").placed("/evo/GAMES/Hello.app", data="/evo/data/hello")
        for target in ("/evo", "/usb", "/", "/evo/hello", "/usb/hello", "..", "../..", "../hello", "/usb/data"):
            self.app.link("/evo/data/hello", target)
            for step in (lambda: app.list("/data"), lambda: app.get("/data/secret"), lambda: app.put("/data/x", b"1"), lambda: app.folder("/data/new"), lambda: app.space("/data")):
                with self.assertRaises(host.OsError, msg=target):
                    step()
            self.app.remove("/evo/data/hello")
        self.assertEqual((list(self.app.list("/evo/hello")), list(self.app.list("/usb/hello")), list(self.app.list("/usb/data"))), (["secret"], [], []))

    def test_inside_the_app(self):
        self.insert(images.make("fat32", {"Hello.app": {"program.elf": File(b"E"), "res": {"en.txt": File(b"hello"), "now.txt": File(xsym("en.txt")), "top": File(xsym("/app/program.elf")), "out": File(xsym("../../secret"))}}, "secret": File(b"s")}))
        app = self.program("").placed("/evo/Hello.app", data="/evo/data/hello")
        self.assertEqual((app.get("/app/res/now.txt"), app.get("/app/res/top")), (b"hello", b"E"))
        self.assertEqual(app.real("/app/res/now.txt"), "/app/res/en.txt")
        self.refuse("NOT_FOUND", app.stat, "/app/res/out")

    # ---- Копия приложения в кэше ----

    def test_copy(self):
        """Приложение читает из копии; копия или диск с ней пропали — из самого приложения."""
        bundle = {"program.elf": File(b"E"), "res": {"a": File(b"original a"), "b": File(b"original b"), "la": File(xsym("a"))}}
        copy = {"program.elf": File(b"E"), "res": {"a": File(b"copied a"), "la": File(xsym("a"))}}
        self.insert(images.make("fat32", {"Hello.app": bundle}))
        usb = self.insert(images.make("fat32", {"SYSTEM31": {"CACHE": {"hello": copy}}}), "usb")
        app = self.program("").placed("/evo/Hello.app", "/usb/SYSTEM31/CACHE/hello", "/evo/data/hello")
        self.assertEqual((app.get("/app/res/a"), app.get("/app/res/la"), app.get("/app/res/b")), (b"copied a", b"copied a", b"original b"))
        self.refuse("NOT_FOUND", app.stat, "/app/res/c")
        self.refuse("READ_ONLY", app.put, "/app/res/a", b"x")
        app.put("/data/x", b"1")
        self.assertEqual(self.app.get("/evo/data/hello/x"), b"1")
        self.app.remove("/usb/SYSTEM31/CACHE/hello/res/a")
        self.assertEqual((app.get("/app/res/a"), app.get("/app/res/la")), (b"original a", b"original a"))
        number, _ = app.open_file("/app/program.elf")
        usb.set(present=0)
        self.app.check("/usb")                                                         # без этого кусочек файла ещё нашёлся бы в памяти службы
        self.refuse("NO_MEDIA", app.read, number, 0, 10)                                 # открытое не спасти: как у любого вынутого диска
        self.refuse("NO_MEDIA", app.close_file, number)
        self.assertEqual((app.get("/app/res/la"), sorted(app.list("/app/res"))), (b"original a", ["a", "b", "la"]))
        self.detach("usb")
        self.assertEqual(app.get("/app/res/a"), b"original a")

    def test_slow_disk_is_told(self):
        self.insert(images.make("fat32", {}), flags=ABI["BLOCK_FLAG_REMOVABLE"] | ABI["BLOCK_FLAG_SLOW"])
        self.insert(images.make("fat32", {}), "usb")
        volumes = self.app.volumes()
        self.assertEqual([bool(volumes[name]["flags"] & F["VOLUME_SLOW"]) for name in ("evo", "usb", "sys")], [True, False, False])

    # ---- Прочность ----

    def test_nothing_is_lost(self):
        """Сотни проходов по ссылкам, удачных и нет, памяти не забирают."""
        self.two()
        self.app.link("/evo/saves", "/usb/saves")
        self.app.link("/evo/me", "me")
        self.app.link("/evo/one", "note.txt")

        def work() -> None:
            for _ in range(40):
                self.app.get("/evo/saves/one")
                self.app.get("/evo/one")
                self.app.list("/evo/saves")
                self.refuse("NOT_FOUND", self.app.get, "/evo/me")
                self.refuse("NOT_FOUND", self.app.get, "/evo/saves/none")
                self.refuse("BAD_VALUE", self.app.rename, "/evo/one", "/evo/saves/one")
                self.app.rename("/evo/saves/one", "/usb/x")
                self.app.rename("/usb/x", "/evo/saves/one")
        work()
        blocks = self.files.memory()[1]
        work()
        # Служба отвечает раньше, чем убирает за собой: в тот же миг у неё ещё могут лежать куски последнего дела.
        end = time.time() + 5
        while self.files.memory()[1] > blocks + 2 and time.time() < end:
            time.sleep(0.01)
        self.assertLessEqual(self.files.memory()[1], blocks + 2)

    def test_no_place_for_a_link(self):
        """Диск полон: недописанной ссылки не остаётся."""
        disk = self.insert(images.make("fat12", {}))
        number, _ = self.app.open_file("/evo/big", WRITE | CREATE)
        with self.assertRaises(host.OsError):
            self.app.resize(number, self.app.space("/evo")[1] * 1024 - 512)
            self.app.write(number, 0, b"x")
            while True:                                                                 # добрать остаток мелочью
                name = f"/evo/{len(self.app.list('/evo'))}"
                self.app.put(name, b"1")
        self.app.close_file(number)
        before = sorted(self.app.list("/evo"))
        self.refuse("NO_SPACE", self.app.link, "/evo/link", "big")
        self.assertEqual(sorted(self.app.list("/evo")), before)
        self.app.flush("/evo")
        self.sound(disk.image())

    def test_client_leaves_on_the_way(self):
        """Клиент ушёл, пока его вызов переходил с диска на диск: файл не остаётся открытым."""
        self.insert(images.make("fat32", {"saves": File(xsym("/usb/saves"))}))
        usb = self.insert(images.make("exfat", {"saves": {"one": File(b"1")}}), "usb", later=True)
        usb.set(delay_ms=30)                                                            # диск ещё не читали: первое обращение долгое
        app = self.program("files")
        with self.assertRaises(host.OsError) as caught:
            app.path("OPEN", "/evo/saves/one", READ, timeout=20)
        self.assertEqual(caught.exception.status, E["TIMEOUT"])
        app.stop()
        usb.set(delay_ms=0)
        for _ in range(100):
            advance(100)
            try:
                self.app.put("/usb/saves/one", b"new")                                  # открытый кем-то файл ответил бы «занят»
                return
            except host.OsError as error:
                self.assertEqual(error.status, E["BUSY"])
        self.fail("файл остался открытым")


if __name__ == "__main__":
    unittest.main()
