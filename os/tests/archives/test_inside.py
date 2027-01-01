"""Архив как папка: настоящие files, archives и formats с модулями ZIP, TAR с GZ, LHA, RAR и 7z, а диск — настоящий FAT.

Программа о распаковке не знает: она открывает, читает и перечисляет обычные пути. Что вышло, сверяем с исходными файлами.
"""
import calendar
import gzip
import io
import sys
import tarfile
import threading
import time
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "files"), str(HERE), str(HERE.parent / "host")]

import formatbench                                                                      # noqa: E402
import host                                                                             # noqa: E402
import images                                                                           # noqa: E402
import lzh                                                                              # noqa: E402
import rars                                                                             # noqa: E402
import sevens                                                                           # noqa: E402
from bench import CREATE, F, READ, WRITE, App, FilesTest                                # noqa: E402
from host import ABI, Client, Module, OsError                                           # noqa: E402
from packs import FILES, LINES, NOISE, zipped                                           # noqa: E402

PACKERS = ("zip", "tar", "lha", "rar", "sevenz")
FILE, FOLDER = F["IS_FILE"] | F["READ_ONLY"], F["IS_FOLDER"] | F["READ_ONLY"]
BIG = NOISE * 40                                                                        # 6 МБ: в памяти целиком такой не держат


class InsideTest(FilesTest):
    def setUp(self) -> None:
        super().setUp()
        self.runner = formatbench.Runner(*PACKERS)
        self.formats, self.archives = Module("formats"), Module("archives")

    def tearDown(self) -> None:
        for process in self.processes:
            process.stop()
        for one in (self.archives, self.formats):
            self.assertEqual(one.faults(), 0, host.journal())
            one.stop()
        self.assertEqual(self.runner.stop(), 0, host.journal())
        super().tearDown()

    def card(self, tree: dict, kind: str = "fat32", name: str = "evo", **more):
        """Диск с этими файлами и модулями форматов."""
        found = self.insert(images.make(kind, tree | formatbench.tree(*PACKERS), **more), name)
        for _ in range(500):                                                            # служба archives называет себя сама, в свой срок
            try:
                self.app.list(f"/{name}/{next(path for path in tree if '.' in path)}")
                break
            except OsError:
                time.sleep(0.01)
        return found

    def files_of(self, path: str) -> dict:
        """Всё дерево архива: путь внутри → байты, папка → None."""
        return {name[len(path) + 1:]: data for name, data in self.app.walk(path).items()}

    def with_folders(self, files: dict) -> dict:
        folders = {"/".join(name.split("/")[:depth]): None for name in files for depth in range(1, name.count("/") + 1)}
        return folders | files

    def gone(self, action, *args) -> None:
        """Архив отпускают через секунду после последнего чтения."""
        for _ in range(400):
            try:
                return action(*args)
            except OsError as why:
                self.assertEqual(host.ERRORS[why.status], "OS_E_BUSY")
                host.advance(100)
                time.sleep(0.01)
        self.fail("архив так и не отпустили")

    # ---- Папка как папка ----

    def test_folder(self) -> None:
        for kind in ("fat16", "exfat"):
            with self.subTest(kind):
                self.card({"a.zip": zipped(), "GAMES": {"b.zip": zipped({"x": b"1"})}}, kind)
                app, when = self.app, calendar.timegm((2026, 12, 30, 22, 10, 4))
                what, size, _ = app.stat("/evo/a.zip")
                self.assertEqual((what & F["KIND"], size), (F["IS_FILE"], len(zipped())))   # сам архив — по-прежнему файл
                self.assertEqual(app.list("/evo/a.zip"), {"readme.txt": (F["IS_FILE"], 23, when), "Музыка": (F["IS_FOLDER"], 0, 0), "noise.bin": (F["IS_FILE"], len(NOISE), when), "a": (F["IS_FOLDER"], 0, 0)})
                self.assertEqual(self.files_of("/evo/a.zip"), self.with_folders(FILES))
                self.assertEqual(app.stat("/evo/a.zip/readme.txt"), (FILE, 23, when))
                self.assertEqual(app.stat("/evo/a.zip/Музыка"), (FOLDER, 0, 0))
                self.assertEqual(app.get("/evo/A.ZIP/МУЗЫКА/группа КРОВИ.TXT"), LINES)  # большие и малые буквы — как на самом диске
                self.assertEqual(app.get("/evo/a.zip/a/../a//b/./c.bin"), FILES["a/b/c.bin"])
                self.assertEqual(app.get("/evo/GAMES/b.zip/x"), b"1")
                for path in ("/evo/a.zip/нет", "/evo/a.zip/a/нет/x", "/evo/a.zip/readme.txt/x"):
                    for action in (app.stat, app.get, app.list, app.real):
                        self.refuse("NOT_FOUND", action, path)
                self.refuse("BAD_VALUE", app.open_file, "/evo/a.zip/a")                 # папка — не файл
                self.refuse("BAD_VALUE", app.list, "/evo/a.zip/readme.txt")
                self.refuse("NOT_FOUND", app.stat, "/evo/a.zip/readme.txt", F["OUTSIDE"])
                self.refuse("NOT_FOUND", app.open_file, "/evo/a.zip/readme.txt", READ | F["OUTSIDE"])
                self.assertEqual(app.open_file("/evo/a.zip", READ | F["OUTSIDE"])[1], len(zipped()))
                self.detach("evo")

    def test_formats(self) -> None:
        text = LINES[:30_000]
        self.card({"a.rar": rars.sample("rar5solid"), "b.rar": rars.sample("rar3text"), "c.lzh": lzh.archive(lzh.entry(b"dir\\one.txt", text, "lh5", 1), lzh.entry(b"two.txt", text, "lh1", 0))})
        for name in ("a.rar", "b.rar"):
            self.assertEqual(self.files_of(f"/evo/{name}"), self.with_folders(rars.FILES), name)
        self.assertEqual(self.files_of("/evo/c.lzh"), {"dir": None, "dir/one.txt": text, "two.txt": text})

    def test_tar_and_gz(self) -> None:
        """TAR, сжатый TAR и просто сжатый файл открываются папками. Ссылку внутри видно, а прочитать нельзя — и об этом говорят."""
        text, box = LINES[:30_000], io.BytesIO()
        with tarfile.open(fileobj=box, mode="w") as pack:
            for name, data in (("dir/one.txt", text), ("два.txt", b"2")):
                info = tarfile.TarInfo(name)
                info.size = len(data)
                pack.addfile(info, io.BytesIO(data))
            link = tarfile.TarInfo("link")
            (link.type, link.linkname) = (tarfile.SYMTYPE, "два.txt")
            pack.addfile(link)
        self.card({"a.tar": box.getvalue(), "b.tgz": gzip.compress(box.getvalue()), "c.txt.gz": gzip.compress(text)})
        for name in ("a.tar", "b.tgz"):
            for path, data in (("dir/one.txt", text), ("два.txt", b"2")):
                self.assertEqual(self.app.get(f"/evo/{name}/{path}"), data, name)
            self.assertIn("link", self.app.list(f"/evo/{name}"))
            with self.assertRaises(OsError):
                self.app.get(f"/evo/{name}/link")
        self.assertEqual(self.app.get("/evo/c.txt.gz/c.txt"), text)

    def test_7z(self) -> None:
        """7z целиком и по частям: всё сжато одним куском, и файл из середины достаётся через предыдущие."""
        files = {"Книга/глава 1.txt": LINES, "Книга/рисунок.bin": NOISE, "пусто.txt": b"", "last.txt": b"end"}
        self.card({"a.7z": sevens.sevened(files | {"Папка": sevens.FOLDER}), "b.7z": sevens.sevened(files, "joined", 1)})
        for name in ("a.7z", "b.7z"):
            for path in reversed(files):
                self.assertEqual(self.app.get(f"/evo/{name}/{path}"), files[path], (name, path))
        self.assertEqual(self.files_of("/evo/a.7z"), files | {"Книга": None, "Папка": None})

    def test_links_lead_inside(self) -> None:
        self.card({"a.zip": zipped(), "GAMES": {}})
        self.app.link("/evo/short", "/evo/a.zip/a")
        self.app.link("/evo/GAMES/pack", "../a.zip")
        self.assertEqual(self.app.get("/evo/short/b/c.bin"), FILES["a/b/c.bin"])
        self.assertEqual(sorted(self.app.list("/evo/GAMES/pack")), sorted(["readme.txt", "Музыка", "noise.bin", "a"]))
        self.assertEqual(self.app.real("/evo/short/b"), "/evo/a.zip/a/b")

    def test_own_folder(self) -> None:
        """Архив внутри приложения: /app. Прав для него не нужно, как и для самой /app."""
        self.card({"GAMES": {"Hello.app": {"program.elf": b"ELF", "levels.zip": zipped({"one/1.map": b"map"})}}, "a.zip": zipped()})
        app = App("", name="hello")
        self.processes.append(app)
        app.placed("/evo/GAMES/Hello.app", "", "/evo/GAMES/data/hello")
        self.assertEqual(app.get("/app/levels.zip/one/1.map"), b"map")
        self.assertEqual(list(app.list("/app/levels.zip")), ["one"])
        self.assertEqual(app.real("/app/levels.zip/one"), "/app/levels.zip/one")
        for action in (app.stat, app.get, app.list):
            self.refuse("DENIED", action, "/evo/a.zip/readme.txt")                      # чужой архив — чужой диск

    def test_nothing_changes(self) -> None:
        disk = self.card({"a.zip": zipped(), "plain.txt": b"x"})
        app = self.app
        app.get("/evo/a.zip/readme.txt")
        before = disk.image()
        for action in (lambda: app.put("/evo/a.zip/new.txt", b"1"), lambda: app.put("/evo/a.zip/readme.txt", b"1"), lambda: app.open_file("/evo/a.zip/readme.txt", WRITE), lambda: app.remove("/evo/a.zip/readme.txt"),
                       lambda: app.folder("/evo/a.zip/new"), lambda: app.rename("/evo/a.zip/readme.txt", "/evo/r.txt"), lambda: app.rename("/evo/plain.txt", "/evo/a.zip/plain.txt"),
                       lambda: app.link("/evo/a.zip/link", "/evo/plain.txt"), lambda: app.path("SET", "/evo/a.zip/readme.txt", F["SET_TIME"], 5), lambda: app.open_file("/evo/plain.txt/new", WRITE | CREATE)):
            self.refuse("READ_ONLY", action)
        number, _ = app.open_file("/evo/a.zip/readme.txt")
        self.refuse("BAD_HANDLE", app.write, number, 0, b"1")
        self.refuse("NO_OPERATION", app.where, number)
        app.close_file(number)
        app.flush("/evo")
        self.assertEqual(disk.image(), before)

    # ---- Не архив, испорчен, закрыт ----

    def test_not_an_archive(self) -> None:
        self.card({"a.zip": zipped(), "words.txt": b"just words", "false.zip": b"PK\3\4" + bytes(500), "empty.zip": b""})
        for name in ("words.txt", "false.zip", "empty.zip"):
            self.refuse("BAD_VALUE", self.app.list, f"/evo/{name}")                     # так же отвечает и диск, где архивов не знают
            self.refuse("NOT_FOUND", self.app.stat, f"/evo/{name}/x")
            self.refuse("NOT_FOUND", self.app.open_file, f"/evo/{name}/x")
        self.assertEqual(self.app.get("/evo/words.txt"), b"just words")

    def test_damaged_file(self) -> None:
        """Испорченный файл не выдаёт себя за целый: последние его байты без ошибки не прочесть."""
        for method, big in ((0, False), (8, False), (0, True)):
            files = {"bad": BIG if big else NOISE, "good.txt": LINES}
            data = bytearray(zipped(files, method))
            data[len(NOISE) // 2] ^= 1
            self.card({"a.zip": bytes(data)}, name="evo")
            self.refuse("BAD_VALUE", self.app.get, "/evo/a.zip/bad")
            self.assertEqual(self.app.get("/evo/a.zip/good.txt"), LINES)
            number, size = self.app.open_file("/evo/a.zip/bad")
            self.refuse("BAD_VALUE", self.app.read, number, size - 5, 5)
            self.app.close_file(number)
            self.detach("evo")

    def test_locked(self) -> None:
        self.card({"names.rar": rars.sample("rar5hidden"), "files.rar": rars.sample("rar5locked"), "part.rar": rars.sample("rar5part")}, name="evo")
        self.refuse("DENIED", self.app.list, "/evo/names.rar")
        self.refuse("DENIED", self.app.stat, "/evo/names.rar/x")
        self.assertIn("prog.exe", self.app.list("/evo/files.rar"))
        self.refuse("DENIED", self.app.open_file, "/evo/files.rar/prog.exe")
        self.refuse("NO_OPERATION", self.app.open_file, "/evo/part.rar/a/b/copy.txt")

    def test_names_repeat(self) -> None:
        import warnings
        with warnings.catch_warnings():
            warnings.simplefilter("ignore")
            import io
            import zipfile
            box = io.BytesIO()
            with zipfile.ZipFile(box, "w") as pack:
                for number, name in enumerate(("a.txt", "a.txt", "A.TXT", "a.txt", "dir", "dir/in", ".cfg", ".cfg", "dir/", "x/y")):
                    pack.writestr(name, b"" if name.endswith("/") else str(number).encode())
        self.card({"a.zip": box.getvalue()})
        self.assertEqual(self.files_of("/evo/a.zip"), {"a.txt": b"0", "a (2).txt": b"1", "A (3).TXT": b"2", "a (4).txt": b"3", "dir (2)": b"4", "dir": None, "dir/in": b"5", ".cfg": b"6", ".cfg (2)": b"7", "x": None, "x/y": b"9"})

    def test_many_names(self) -> None:
        names = {f"папка {n % 7}/файл номер {n}.txt": str(n).encode() for n in range(6000)}
        self.card({"a.zip": zipped(names, 0)})
        seen = {}
        for n in range(7):
            part = self.app.list(f"/evo/a.zip/папка {n}", room=700)
            self.assertEqual(list(part), [name.split("/")[1] for name in names if name.startswith(f"папка {n}/")])   # порядок — как в архиве
            seen |= part
        self.assertEqual(len(seen), 6000)
        for n in (0, 5999, 3333):
            self.assertEqual(self.app.get(f"/evo/a.zip/папка {n % 7}/файл номер {n}.txt"), str(n).encode())

    def test_many_small_files(self) -> None:
        """Из архива копируют сотни мелких файлов подряд: прочитанные места не занимают."""
        names = {f"d{n % 5}/f{n}": bytes([n & 255]) * (n * 7 % 3000) for n in range(700)}
        self.card({"a.zip": zipped(names)})
        self.assertEqual(self.files_of("/evo/a.zip"), self.with_folders(names))
        self.assertEqual(self.runner.started, ["zip"])

    # ---- Чтение ----

    def test_any_place(self) -> None:
        """По файлу ходят как угодно: и по маленькому, который остался в памяти, и по большому, от которого держат окно."""
        self.card({"a.zip": zipped({"small": LINES, "big": BIG}, 0)})
        for name, whole in (("small", LINES), ("big", BIG)):
            number, size = self.app.open_file(f"/evo/a.zip/{name}")
            self.assertEqual(size, len(whole))
            for at, room in ((0, 4096), (size - 128, 128), (0, 10), (100_000, 70_000), (170_000, 100), (169_000, 900), (size - 10, 100), (size, 10), (1 << 33, 10), (5, 5)):
                self.assertEqual(self.app.read(number, at, room), whole[at:at + room], (name, at))
            self.app.close_file(number)

    def test_together(self) -> None:
        """Пять программ, шесть архивов сразу, и у каждой свои места в файлах."""
        trees = {f"{n}.zip": zipped({"n": NOISE[n:], "t": LINES[n:]}) for n in range(6)}
        self.card(trees | {"big.zip": zipped({"one": BIG, "two": BIG[1:]}, 0)})
        apps = [self.program() for _ in range(5)]
        for app in apps:
            app.timeout = 60000

        def work(n: int) -> None:
            for step in range(4):
                k = (n + step) % 6
                self.assertEqual(apps[n].get(f"/evo/{k}.zip/n", 20_000), NOISE[k:])
                self.assertEqual(apps[n].get(f"/evo/{k}.zip/t"), LINES[k:])
            if n < 2:
                self.assertEqual(apps[n].get("/evo/big.zip/" + ("one", "two")[n]), BIG[n:])

        with ThreadPoolExecutor(5) as pool:
            for done in [pool.submit(work, n) for n in range(5)]:
                done.result(80)

    def test_archive_is_let_go(self) -> None:
        """Из архива прочитали — и через секунду его можно стереть, переименовать, заменить другим."""
        self.card({"a.zip": zipped(), "b.zip": zipped({"other.txt": b"second"})})
        app = self.app
        self.assertEqual(app.get("/evo/a.zip/readme.txt"), FILES["readme.txt"])
        number, size = app.open_file("/evo/a.zip/readme.txt")                           # маленький файл лежит в памяти и архива не держит
        self.assertEqual(app.read(number, 0, size), FILES["readme.txt"])
        self.gone(app.rename, "/evo/b.zip", "/evo/a.zip")
        self.assertEqual(list(app.list("/evo/a.zip")), ["other.txt"])                   # архив уже другой
        self.assertEqual(app.get("/evo/a.zip/other.txt"), b"second")
        self.refuse("NO_MEDIA", app.read, number, 0, size)                              # а прежний файл пропал вместе с прежним архивом
        app.close_file(number)
        self.gone(app.remove, "/evo/a.zip")
        self.refuse("NOT_FOUND", app.list, "/evo/a.zip")

    def test_big_file_is_read_slowly(self) -> None:
        """Песню читают понемногу: пока файл открыт, архив не закрывают и с начала не распаковывают."""
        self.card({"a.zip": zipped({"big": BIG}, 0)})
        number, _ = self.app.open_file("/evo/a.zip/big")
        for at in range(0, 600_000, 30_000):
            self.assertEqual(self.app.read(number, at, 30_000), BIG[at:at + 30_000])
            host.advance(3000)
            time.sleep(0.005)
        self.assertEqual(self.runner.started, ["zip"])
        self.refuse("BUSY", self.app.remove, "/evo/a.zip")
        self.app.close_file(number)
        self.gone(self.app.remove, "/evo/a.zip")

    def test_program_leaves(self) -> None:
        self.card({"a.zip": zipped({"big": BIG}, 0)})
        other = App(name="other")
        number, _ = other.open_file("/evo/a.zip/big")
        other.read(number, 0, 100)
        waits = threading.Thread(target=lambda: self.assertRaises(OsError, other.read, number, len(BIG) - 9, 9))
        waits.start()
        other.stop()
        waits.join(20)
        self.assertFalse(waits.is_alive())
        self.gone(self.app.remove, "/evo/a.zip")

    def test_disk_leaves(self) -> None:
        self.card({"a.zip": zipped({"big": BIG, "small": b"1"}, 0)})
        number, _ = self.app.open_file("/evo/a.zip/big")
        self.app.read(number, 0, 100)
        self.detach("evo")
        with self.assertRaises(OsError):
            self.app.read(number, 3_000_000, 100)
        self.app.close_file(number)
        self.refuse("NOT_FOUND", self.app.stat, "/evo/a.zip/small")
        self.card({"a.zip": zipped({"small": b"2"})})
        self.assertEqual(self.app.get("/evo/a.zip/small"), b"2")

    def test_disk_comes_back(self) -> None:
        """Evo сбросили, а архив ещё не закрыт: диск вернулся тем же, но прежнее открытие уже мёртвое."""
        tree = {"a.zip": zipped({"big": BIG, "small": b"1", "other": NOISE}, 0)}
        self.card(tree)
        self.assertEqual(self.app.get("/evo/a.zip/small"), b"1")
        self.detach("evo")
        self.card(tree)
        self.assertEqual(self.app.get("/evo/a.zip/other"), NOISE)

    def test_service_leaves(self) -> None:
        """Нет службы archives — архив снова просто файл; вернулась — и папка вернулась."""
        self.card({"a.zip": zipped()})
        number, _ = self.app.open_file("/evo/a.zip/noise.bin")
        self.archives.stop()
        self.refuse("NO_MEDIA", self.app.read, number, 100_000, 100)
        self.refuse("NO_MEDIA", self.app.close_file, number)                            # как и у вынутого диска
        self.refuse("NOT_FOUND", self.app.stat, "/evo/a.zip/readme.txt")
        self.refuse("BAD_VALUE", self.app.list, "/evo/a.zip")
        self.archives = Module("archives")
        for _ in range(500):
            try:
                self.assertEqual(self.app.get("/evo/a.zip/readme.txt"), FILES["readme.txt"])
                return
            except OsError:
                time.sleep(0.01)
        self.fail("архив не вернулся")

    def test_only_one_such_service(self) -> None:
        self.card({"a.zip": zipped()})
        other = Client("other", host.SERVICE, "disk.source")
        self.addCleanup(other.stop)
        self.refuse("EXISTS", other.call, other.open("files"), F["INSIDE"], give=other.port())
        poor = Client("poor", host.SERVICE, "files")
        self.addCleanup(poor.stop)
        self.refuse("DENIED", poor.call, poor.open("files"), F["INSIDE"], give=poor.port())

    def test_archive_in_archive(self) -> None:
        """Архив в архиве — просто файл: его сначала достают. Главное, что никто никого не ждёт вечно."""
        self.card({"a.zip": zipped({"in.zip": zipped()})})
        self.assertEqual(self.app.get("/evo/a.zip/in.zip"), zipped())
        self.refuse("NOT_FOUND", self.app.get, "/evo/a.zip/in.zip/readme.txt")
        self.refuse("BAD_VALUE", self.app.list, "/evo/a.zip/in.zip")
        reader = Client("reader", host.PROGRAM, "files")
        self.addCleanup(reader.stop)
        self.refuse("NOT_FOUND", reader.call, reader.open("archive"), ABI["ARCHIVE_OPEN"], data=b"/evo/a.zip/in.zip", timeout=20000)
        about = reader.call(reader.open("formats"), ABI["FORMATS_OF_FILE"], data=b"/evo/a.zip/in.zip", room=500, timeout=20000)[1]
        self.assertEqual(int.from_bytes(about[4:8], "little"), ABI["FORMATS_ARCHIVE"])   # а узнать, что это архив, можно


if __name__ == "__main__":
    unittest.main()
