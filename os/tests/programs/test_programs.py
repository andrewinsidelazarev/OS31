"""Служба programs: приложения с дисков. Под ней — настоящая служба files, а запущенную программу изображает проверка."""
import ctypes as ct
import hashlib
import io
import random
import struct
import sys
import threading
import time
import unittest
import zipfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "files"), str(HERE.parent / "host")]

from bench import ABI, CREATE, E, F, WRITE, App, FilesTest, Module, OsError, advance, host, images, text_time   # noqa: E402
from fakes import Clock, Settings                                                                 # noqa: E402
import winnet                                                                           # noqa: E402
from images import File                                                                 # noqa: E402

P = {name[9:]: value for name, value in ABI.items() if name.startswith("PROGRAMS_")}
NOW = text_time((2026, 12, 23, 12, 0, 0))
SLOW = ABI["BLOCK_FLAG_REMOVABLE"] | ABI["BLOCK_FLAG_SLOW"]
CACHE = "/usb/SYSTEM31/CACHE"


def program_file(name: str = "hello", needs=("files",), **more) -> bytes:
    return host.program_file(name, needs=needs, **more)


def text(raw: bytes) -> str:
    return raw.split(b"\0")[0].decode()


class Shell(host.Client):
    """Тот, кто запускает приложения."""

    def __init__(self, rights: str = "programs programs.allow", name: str = "shell") -> None:
        super().__init__(name, host.PROGRAM, rights)
        self.link = self.open("programs")

    def look(self, path: str, how: str = "LOOK") -> dict:
        data = self.call(self.link, P[how], data=path.encode(), room=1000)[1]
        mark, version, size, memory, answer, name, rights, about, theme = struct.unpack("<32sIIII24s256s128s16s", data)
        return dict(mark=mark, version=version, size=size, memory=memory, answer=answer, name=text(name), rights=text(rights), about=text(about), theme=text(theme))

    def passport(self, path: str, room: int = 12288) -> dict:
        lines = self.call(self.link, P["PASSPORT"], data=path.encode(), room=room)[1].decode().splitlines()
        return dict(line.split(" ", 1) for line in lines)

    def allow(self, path: str, mark: bytes) -> None:
        self.call(self.link, P["ALLOW"], data=mark + path.encode())

    def start(self, path: str, arguments: bytes | None = None, room: int = 32) -> int:
        return self.call(self.link, P["START"], data=path.encode() + (b"" if arguments is None else b"\0" + arguments), room=room)[0][0]

    def running(self) -> list[dict]:
        out, after = [], 0
        while True:
            try:
                data = self.call(self.link, P["LIST"], after, room=2000)[1]
            except OsError as error:
                assert error.status == E["NOT_FOUND"], error
                return out
            number, version, kbytes, threads, seconds, cached, name, app = struct.unpack("<6I24s1024s", data)
            out.append(dict(number=number, version=version, cached=cached, name=text(name), app=text(app)))
            after = number

    def wait(self, number: int, **more) -> tuple:
        return tuple(self.call(self.link, P["WAIT"], number, **more)[0])

    def kill(self, number: int, **more) -> None:
        self.call(self.link, P["STOP"], number, **more)

    def allowed(self) -> list[tuple]:
        out = []
        while True:
            try:
                data = self.call(self.link, P["ALLOWED"], len(out), room=1000)[1]
            except OsError as error:
                assert error.status == E["NOT_FOUND"], error
                return out
            mark, name, rights = struct.unpack("<32s24s256s", data)
            out.append((mark, text(name), text(rights)))

    def forget(self, mark: bytes) -> None:
        self.call(self.link, P["FORGET"], data=mark)

    def origin(self, path: str) -> dict:
        lines = self.call(self.link, P["ORIGIN"], data=path.encode(), room=2048)[1].decode().splitlines()
        return dict(line.split(" ", 1) for line in lines)

    def check(self, path: str) -> tuple:
        """Сверить с тем, что выложил автор: ответ и что служба об этом рассказала."""
        ret, out = self.call(self.link, P["CHECK"], data=path.encode(), room=2048, timeout=20000)[:2]
        return ret[0], dict(line.split(" ", 1) for line in out.decode().splitlines())


class Running(App):
    """Запущенное приложение: может звать службу files, как любая программа."""

    def __init__(self, program: host.Program) -> None:                                  # noqa: super — процесс уже есть
        self.__dict__.update(program.__dict__)
        self.end, self.image = program.end, program.image
        self.files = self.open("files")


class ProgramsTest(FilesTest):
    def start(self) -> None:
        self.clock = Clock(NOW)
        super().start()
        self.server = Module("programs")

    def setUp(self) -> None:
        super().setUp()
        self.shell = self.new_shell()

    def tearDown(self) -> None:
        for program in host.programs():
            program.end()
        faults = self.server.faults()
        self.server.stop()
        try:
            super().tearDown()
            self.assertEqual(faults, 0)
        finally:
            self.clock.stop()

    def new_shell(self, *args) -> Shell:
        shell = Shell(*args)
        self.processes.append(shell)
        return shell

    def until(self, ready, seconds: float = 20, step: int = 0):
        end = time.time() + seconds
        while not (found := ready()):
            if time.time() > end:
                raise AssertionError("не дождались: " + "; ".join(host.journal()[-20:]))
            if step:
                advance(step)
            time.sleep(0.005)
        return found

    def denied(self, why: str, word: str, path: str) -> None:
        """Отказ в запуске: ret0 и слово к ошибке."""
        self.assertEqual(self.answer(path), ("DENIED", P[why], word))

    def answer(self, path: str) -> tuple:                                               # отказ целиком: ошибка, ret0 и слово
        source, target = ct.create_string_buffer(path.encode()), ct.create_string_buffer(32)
        call = host.Call(code=P["START"], timeout_ms=60000, in_=ct.cast(source, ct.c_void_p), in_size=len(path.encode()), out=ct.cast(target, ct.c_void_p), out_size=32)
        status = host.host().host_call(self.shell.pointer, self.shell.link, ct.byref(call))
        return host.ERRORS[status][5:], call.ret[0], text(target.raw)

    def last(self) -> Running:
        return Running(host.programs()[-1])

    def later(self) -> None:
        """Прошло десять секунд. Прошлому ответу clock служба files верит столько же, поэтому двигаем и её часы."""
        self.clock.now += 10
        advance(11_000)

    def restart_service(self) -> None:
        self.server.stop(restart=True)
        self.server = Module("programs")


class LaunchTest(ProgramsTest):
    def test_move_data_on_start(self):
        path = "/evo/SYSTEM31/APPS/Hello.app"
        old = "/evo/SYSTEM31/APPS/data/Hello"
        tree = {"Hello.app": {"program.elf": File(program_file(rights=("files",)))},
                "data": {"Hello": {"deep": {"save": File(b"old")}}, "Other": {"keep": File(b"mine")}}}
        self.insert(images.make("fat32", {"SYSTEM31": {"APPS": tree}}))
        about = self.shell.look(path)
        self.denied("ASKS", "", path)
        self.assertEqual(self.app.get(old + "/deep/save"), b"old")
        self.shell.allow(path, about["mark"])
        first = self.shell.start(path)
        self.assertEqual(self.last().data, path + "/data")
        self.assertEqual(self.last().get("/data/deep/save"), b"old")
        self.refuse("NOT_FOUND", self.app.stat, old)
        self.assertEqual(self.app.get("/evo/SYSTEM31/APPS/data/Other/keep"), b"mine")
        self.shell.kill(first)
        self.app.put(path + "/program.elf", program_file(version="1.2.4"))
        self.app.rename(path, "/evo/SYSTEM31/APPS/Moved.app")
        self.shell.start("/evo/SYSTEM31/APPS/Moved.app")
        self.assertEqual(self.last().get("/data/deep/save"), b"old")

    def test_new_data_takes_priority(self):
        self.insert(images.make("exfat", {"Hello.app": {"program.elf": File(program_file()), "data": {"save": File(b"new")}},
                                          "data": {"Hello": {"save": File(b"old")}}}))
        self.shell.start("/evo/Hello.app")
        self.assertEqual(self.last().get("/data/save"), b"new")
        self.assertEqual(self.app.get("/evo/data/Hello/save"), b"old")

    def test_data_link_stays_in_place(self):
        self.insert(images.make("fat32", {"Hello.app": {"program.elf": File(program_file())}, "data": {},
                                         "saved": {"data": {"Hello": {"save": File(b"linked")}}}}))
        self.app.link("/evo/data/Hello", "/evo/saved/data/Hello")
        self.shell.start("/evo/Hello.app")
        self.assertEqual(self.last().get("/data/save"), b"linked")
        self.assertEqual(self.app.real("/evo/data/Hello", F["ITSELF"]), "/evo/saved/data/Hello")

    def test_simultaneous_video(self) -> None:
        self.insert(images.make("fat32", {"Video.app": {"program.elf": File(program_file("video"))}}))
        ready = threading.Barrier(2)
        results = []

        def launch(client):
            ready.wait(timeout=10)
            try:
                results.append((0, client.start("/evo/Video.app")))
            except OsError as error:
                results.append((error.status, None))

        workers = [threading.Thread(target=launch, args=(self.new_shell(),)) for _ in range(2)]
        for worker in workers:
            worker.start()
        for worker in workers:
            worker.join(20)
        running = self.shell.running()
        self.assertEqual(len(running), 1)
        self.assertCountEqual(results, [(0, running[0]["number"]), (E["EXISTS"], None)])

    def test_one_video(self) -> None:
        image = program_file("video")
        self.insert(images.make("fat32", {name: {"program.elf": File(image)} for name in ("Video.app", "Copy.app")}))
        path, copy = "/evo/Video.app", "/evo/Copy.app"
        first = self.shell.start(path, b"/evo/a.avi")
        self.assertEqual(self.answer(copy), ("EXISTS", first, ""))
        self.assertEqual(self.answer(path), ("EXISTS", first, ""))
        self.restart_service()
        self.shell = self.new_shell()
        self.assertEqual(self.answer(path), ("EXISTS", first, ""))
        self.assertEqual([p["number"] for p in self.shell.running()], [first])
        self.shell.kill(first)
        self.assertNotEqual(self.shell.start(copy), first)

    def test_life(self) -> None:
        """Запустить, увидеть в списке, дождаться конца."""
        self.insert(images.make("fat32", {"GAMES": {"Hello.app": {"program.elf": File(program_file(version="1.2.3")), "res": {"a.txt": File(b"aaa")}}}, "secret": File(b"s")}))
        number = self.shell.start("/evo/GAMES/Hello.app", "привет 1 2".encode())
        app = self.last()
        self.assertEqual((app.number, app.name, app.arguments, app.rights, app.image()), (number, "hello", "привет 1 2", "", program_file()))
        self.assertEqual((app.bundle, app.copy, app.data), ("/evo/GAMES/Hello.app", "", "/evo/GAMES/Hello.app/data"))
        self.assertEqual(self.shell.running(), [dict(number=number, version=0x10203, cached=0, name="hello", app="/evo/GAMES/Hello.app")])
        # Своё ему открыто, чужое — нет, записи остаются внутри пакета.
        self.assertEqual(app.get("/app/res/a.txt"), b"aaa")
        app.put("/data/level", b"5")
        self.assertEqual(self.app.get("/evo/GAMES/Hello.app/data/level"), b"5")
        self.refuse("NOT_FOUND", self.app.stat, "/evo/GAMES/data")
        self.refuse("DENIED", app.get, "/evo/secret")
        with self.assertRaises(OsError) as caught:
            self.shell.wait(number, timeout=30)
        self.assertEqual(caught.exception.status, E["TIMEOUT"])
        ended = []
        waiter = threading.Thread(target=lambda: ended.append(self.new_shell().wait(number)))
        waiter.start()
        time.sleep(0.1)
        app.end(-7)
        waiter.join(20)
        self.assertEqual(ended, [(ABI["OS_EXIT_NORMAL"], (-7) & 0xFFFFFFFF, 0, 0)])
        self.assertEqual(self.shell.wait(number)[:2], (ABI["OS_EXIT_NORMAL"], (-7) & 0xFFFFFFFF))       # спросили позже — помнит
        self.assertEqual(self.shell.running(), [])
        self.refuse("NOT_FOUND", self.shell.wait, number + 1)
        self.refuse("NOT_FOUND", self.shell.wait, 0)

    def test_path(self) -> None:
        """Приложение — папка .app. Имя можно писать как угодно, идти к нему — и по ссылке."""
        elf = File(program_file())
        self.insert(images.make("fat32", {"Hello.app": {"program.elf": elf}, "GAMES": {}, "folder": {"program.elf": elf}, "Empty.app": {}, "Odd.app": {"program.elf": {}}, "file.app": elf, ".app": {"program.elf": elf}, "bare.elf": elf}))
        self.app.link("/evo/GAMES/Ярлык", "../Hello.app")
        self.app.link("/evo/dir", "/evo/GAMES")
        for path, bundle in (("/evo/Hello.app", "/evo/Hello.app"), ("/evo//./Hello.app/", "/evo/Hello.app"), ("/evo/HELLO.APP", "/evo/HELLO.APP"), ("/evo/GAMES/Ярлык", "/evo/Hello.app"), ("/evo/dir/Ярлык", "/evo/Hello.app")):
            self.shell.start(path)
            self.assertEqual(self.last().bundle, bundle)
            self.assertEqual(self.last().data.lower(), "/evo/hello.app/data")
        for path in ("/evo/folder", "/evo/Empty.app", "/evo/Odd.app", "/evo/file.app", "/evo/.app", "/evo/bare.elf", "/evo", "/"):
            for step in (self.shell.start, self.shell.look):
                self.refuse("BAD_MODULE", step, path)
        for path, why in (("/evo/None.app", "NOT_FOUND"), ("/none/Hello.app", "NOT_FOUND"), ("", "BAD_VALUE"), ("Hello.app", "BAD_VALUE"), ("/evo/" + "x" * 2000, "BAD_VALUE"), ("/app/Hello.app", "NOT_FOUND")):
            self.refuse(why, self.shell.start, path)
        self.refuse("BAD_VALUE", lambda: self.shell.call(self.shell.link, P["START"], data=b"\xFF\xFE"))
        self.refuse("TOO_BIG", self.shell.start, "/evo/Hello.app", b"x" * 4097)
        self.refuse("TOO_BIG", self.shell.start, "/evo/Hello.app", b"x" * 9000)
        self.shell.start("/evo/Hello.app", b"x" * 4096)
        self.assertEqual(self.last().arguments, "x" * 4096)

    def test_two_at_once(self) -> None:
        self.insert(images.make("fat16", {"A.app": {"program.elf": File(program_file("a"))}, "B.app": {"program.elf": File(program_file("b"))}}))
        numbers = [self.shell.start(path) for path in ("/evo/A.app", "/evo/B.app", "/evo/A.app", "/evo/B.app")]
        ends = []
        waiter = threading.Thread(target=lambda: ends.append(self.new_shell().wait(numbers[0])[0]))
        waiter.start()
        time.sleep(0.1)
        self.shell.kill(numbers.pop())                                                  # кончилось другое — ждущий ждёт дальше
        time.sleep(0.1)
        self.assertEqual(ends, [])
        self.assertEqual([one["number"] for one in self.shell.running()], numbers)
        self.assertEqual([one["name"] for one in self.shell.running()], ["a", "b", "a"])
        self.shell.kill(numbers[0])
        self.assertEqual([one["number"] for one in self.shell.running()], numbers[1:])
        self.assertEqual(self.shell.wait(numbers[0])[0], ABI["OS_EXIT_KILLED"])
        waiter.join(20)
        self.assertEqual(ends, [ABI["OS_EXIT_KILLED"]])
        self.shell.kill(numbers[0])                                                     # уже снято — и хорошо
        self.refuse("NOT_FOUND", self.shell.kill, 77777)

    def test_bad_programs(self) -> None:
        """Всё, что ядро не примет или о чём пользователю сказали бы не то, что есть."""
        good = program_file()
        twice = good.replace(b"\0.osmodule\0.shstrtab\0", b"\0.osmodule\0.osmodule\0")  # второе имя раздела — такое же
        files = {
            "garbage": (b"MZ" + bytes(1000), "BAD_MODULE"), "empty": (b"", "BAD_MODULE"), "cut": (good[:-30], "BAD_MODULE"), "twice": (twice, "BAD_MODULE"),
            "newer": (program_file(abi=ABI["OS_ABI_VERSION"] + 1, more="something new\n"), "NEWER"), "names": (program_file(more="name other\n"), "BAD_MODULE"),
            "abouts": (program_file(more="about one\nabout two\n"), "BAD_MODULE"), "words": (program_file(more="right\n"), "BAD_MODULE"), "letters": (program_file(more="right \x01\n"), "BAD_MODULE"),
            "version": (program_file(version="1.2"), "BAD_MODULE"), "long": (program_file("x" * 24), "BAD_MODULE"), "text": (program_file(more="# " + "x" * 5000 + "\n"), "BAD_MODULE"),
        }
        self.insert(images.make("fat32", {f"{name}.app": {"program.elf": File(data)} for name, (data, _) in files.items()}))
        for name, (_, why) in files.items():
            with self.subTest(name):
                self.refuse(why, self.shell.look, f"/evo/{name}.app")
                self.refuse(why, self.shell.look, f"/evo/{name}.app", "ABOUT")
                self.refuse(why, self.shell.start, f"/evo/{name}.app")
        self.app.folder("/evo/big.app")
        number, _ = self.app.open_file("/evo/big.app/program.elf", WRITE | CREATE)
        self.app.resize(number, P["FILE_LIMIT"] + 1)
        self.app.close_file(number)
        self.refuse("TOO_BIG", self.shell.start, "/evo/big.app")
        self.assertEqual(host.programs(), [])

    def test_kernel_refuses(self) -> None:
        self.insert(images.make("fat16", {"Net.app": {"program.elf": File(program_file(needs=("net",)))}, "A.app": {"program.elf": File(program_file())}}))
        self.assertEqual(self.answer("/evo/Net.app"), ("ABSENT", 0, "net 1.0"))         # пользователь узнает, чего не хватает
        for why in ("EXISTS", "NO_MEMORY"):
            host.host().host_spawn_answer(E[why])
            self.assertEqual(self.answer("/evo/A.app"), (why, 0, ""))
        host.host().host_spawn_answer(0)
        self.shell.start("/evo/A.app")
        self.assertEqual(len(self.shell.running()), 1)

    def test_random_files(self) -> None:
        """Испорченный ELF служба не валит."""
        self.clock.run()
        self.insert(images.make("fat16", {"A.app": {"program.elf": File(b"")}}))
        dice, good = random.Random(5), program_file(rights=("files", "net"), more="about text\nmemory 2M\n")
        for _ in range(250):
            data = bytearray(good)
            for _ in range(dice.choice((1, 1, 2, 5, 40))):
                data[dice.randrange(len(data))] = dice.randrange(256)
            self.app.put("/evo/A.app/program.elf", bytes(data[:dice.choice((len(data), len(data), dice.randrange(len(data))))]))
            seen = []
            for how in ("LOOK", "ABOUT"):
                try:
                    seen.append(self.shell.look("/evo/A.app", how) | {"mark": 0, "answer": 0})
                except OsError as error:
                    self.assertIn(error.status, (E["BAD_MODULE"], E["NEWER"]))
                    seen.append(error.status)
            self.assertEqual(*seen)                                                     # быстрый взгляд видит то же, что и полный
        self.app.put("/evo/A.app/program.elf", good)
        self.assertEqual(self.shell.look("/evo/A.app")["rights"], "files net")

    def test_passport(self) -> None:
        """Паспорт: имена, теги, адреса. Лежит он в своём разделе файла, и что бы в нём ни было, запуску программы это не мешает."""
        full = "title Терминал\ntitle.en Terminal\ntags терминал, консоль\ntags.en terminal, console\ngenre system\nlicense MIT\ndownload https://example.org/t.zip\ndate 2026-12-30\nbuild 1A2B3C4D\n"
        wrong = "check evil.example\nname other\nversion 9.9.9\ntheme games\nabout чужое\nПлохой ключ\nname\ntitle Имя\u202e\x07 тут\n\nfuture yes\n"
        files = {"Полный": program_file("term", more="theme tools\nabout Команды\n", passport=full), "Врёт": program_file("liar", passport=wrong), "Нет": program_file("plain"),
                 "Буквы": program_file("broken", passport=b"title \xFF\xFE\n"), "Пусто": program_file("empty", passport=""), "Велик": program_file("big", passport="title " + "x" * 9000)}
        self.insert(images.make("fat32", {f"{name}.app": {"program.elf": File(data)} for name, data in files.items()}))
        about = self.shell.passport("/evo/Полный.app")
        self.assertEqual(about, dict(name="term", version="1.2.3", theme="tools", about="Команды", title="Терминал", tags="терминал, консоль", genre="system", license="MIT",
                                     download="https://example.org/t.zip", date="2026-12-30", build="1A2B3C4D", check="example.org") | {"title.en": "Terminal", "tags.en": "terminal, console"})
        liar = self.shell.passport("/evo/Врёт.app")                                      # что сказано в описании, паспорт не меняет
        self.assertNotIn("check", liar)                                                  # с чем сверять, решает служба, а не программа
        self.assertEqual((liar["name"], liar["version"], liar["theme"], liar["about"], liar["title"], liar["future"]), ("liar", "1.2.3", "", "", "Имя   тут", "yes"))
        for name, own in (("Нет", "plain"), ("Буквы", "broken"), ("Пусто", "empty"), ("Велик", "big")):
            self.assertEqual(self.shell.passport(f"/evo/{name}.app"), dict(name=own, version="1.2.3", theme="", about=""))
        for name in files:
            self.assertTrue(self.shell.look(f"/evo/{name}.app")["name"])
        self.refuse("NOT_FOUND", self.shell.passport, "/evo/Ничего.app")
        self.refuse("TOO_BIG", self.shell.passport, "/evo/Полный.app", 20)

    def test_theme(self) -> None:
        """Тема — из списка ОС; описание можно узнать, не читая всей программы."""
        body = bytes(1 << 20)
        files = {"Игра": program_file("game", more="theme games\nabout Шахматы\n", rights=("net",), body=body), "Своя": program_file(more="theme mine\n"), "Без": program_file()}
        disk = self.insert(images.make("fat32", {f"{name}.app": {"program.elf": File(data)} for name, data in files.items()} | {"Пусто.app": {}, "Папка": {}}))
        self.assertEqual([self.shell.look(f"/evo/{name}.app")["theme"] for name in files], ["games", "", ""])
        self.shell.look("/evo/Без.app")                                                 # чтобы прочитанной в прошлый раз оказалась другая
        before = disk.counts()["read_blocks"]
        about = self.shell.look("/evo/Игра.app", "ABOUT")
        self.assertEqual(about, dict(mark=bytes(32), version=0x10203, size=len(files["Игра"]), memory=1024, answer=0, name="game", rights="net", about="Шахматы", theme="games"))
        self.assertLess(disk.counts()["read_blocks"] - before, 600)                     # а целиком — больше двух тысяч блоков
        for name in ("Пусто.app", "Папка"):
            self.refuse("BAD_MODULE", self.shell.look, f"/evo/{name}", "ABOUT")
        self.refuse("NOT_FOUND", self.shell.look, "/evo/Нет.app", "ABOUT")

    def test_disk_leaves(self) -> None:
        disk = self.insert(images.make("fat16", {"A.app": {"program.elf": File(program_file())}}))
        self.shell.start("/evo/A.app")
        disk.set(present=0)
        with self.assertRaises(OsError):
            self.shell.start("/evo/A.app")
        self.detach("evo")
        self.refuse("NOT_FOUND", self.shell.start, "/evo/A.app")
        self.assertEqual(len(self.shell.running()), 1)                                  # запущенное работает и без диска

    def test_files_restarts(self) -> None:
        """Служба files упала и поднялась: следующий запуск идёт как обычно."""
        image = images.make("fat16", {"A.app": {"program.elf": File(program_file())}})
        self.insert(image)
        self.shell.start("/evo/A.app")
        self.files.stop(restart=True)
        self.files = Module("files")
        self.app.stop()
        self.app = self.program()
        self.source.stop()
        self.source = None
        self.insert(image)
        self.shell.start("/evo/A.app")
        self.assertEqual(len(self.shell.running()), 2)


class RightsTest(ProgramsTest):
    def setUp(self) -> None:
        super().setUp()
        self.elf = program_file("tool", rights=("files", "net"), more="about Полезная\tвещь\u202Eх\nmemory 3M\n")
        self.evo = self.insert(images.make("fat32", {"Tool.app": {"program.elf": File(self.elf)}, "a": File(b"1")}))
        self.path = "/evo/Tool.app"

    def test_consent(self) -> None:
        about = self.shell.look(self.path)
        self.assertEqual(about, dict(mark=hashlib.sha256(self.elf).digest(), version=0x10203, size=len(self.elf), memory=3072, answer=P["ASKS"], name="tool", rights="files net", about="Полезная вещь х", theme=""))
        self.denied("ASKS", "", self.path)
        self.refuse("CHANGED", self.shell.allow, self.path, bytes(32))
        self.denied("ASKS", "", self.path)
        self.shell.allow(self.path, about["mark"])
        self.shell.allow(self.path, about["mark"])
        self.assertEqual(self.shell.look(self.path)["answer"], 0)
        self.shell.start(self.path)
        self.assertEqual((self.last().rights, self.last().get("/evo/a")), ("files net", b"1"))
        self.assertEqual(self.shell.allowed(), [(about["mark"], "tool", "files net")])
        self.restart_service()
        self.assertEqual(self.new_shell().look(self.path)["answer"], 0)                  # помнит и после сбоя
        shell = self.new_shell()
        shell.forget(about["mark"])
        self.refuse("NOT_FOUND", shell.forget, about["mark"])
        self.assertEqual((shell.look(self.path)["answer"], shell.allowed()), (P["ASKS"], []))
        self.assertEqual(len(shell.running()), 1)                                       # работающее это не снимает

    def test_format_right(self) -> None:
        """Форматировать может только встроенный CheckDisk. Даже копии с тем же описанием права не даём."""
        rights = ("files", "files.write", "disk.format")
        elf = program_file("checkdisk", rights=rights)
        self.app.put(self.path + "/program.elf", elf)
        self.assertEqual(self.shell.look(self.path)["answer"], P["NEVER"])
        self.denied("NEVER", "disk.format", self.path)
        own = "/sys/SYSTEM31/APPS/CheckDisk.app"
        for folder in ("/sys/SYSTEM31", "/sys/SYSTEM31/APPS", own):
            self.app.folder(folder)
        self.app.put(own + "/program.elf", program_file("other", rights=rights))
        self.denied("NEVER", "disk.format", own)
        self.app.put(own + "/program.elf", elf)
        self.assertEqual(self.shell.look(own)["answer"], 0)
        self.shell.start(own)
        self.assertEqual(self.last().rights, " ".join(rights))

    def test_own_applications(self) -> None:
        """Приложение самой ОС — из /sys/SYSTEM31/APPS — запускается без вопроса о правах: туда пишет только обновление ОС.
        Ссылка оттуда на чужую программу доверия не даёт."""
        disk = self.program()
        for folder in ("/sys/SYSTEM31", "/sys/SYSTEM31/APPS", "/sys/SYSTEM31/APPS/Tool.app"):
            disk.folder(folder)
        disk.put("/sys/SYSTEM31/APPS/Tool.app/program.elf", self.elf)
        own = "/sys/SYSTEM31/APPS/Tool.app"
        self.assertEqual(self.shell.look(own)["answer"], 0)
        self.shell.start(own)
        self.assertEqual(self.last().rights, "files net")
        self.assertEqual(self.last().data, "/sys/data/Tool")                            # не рядом: там обновление ОС убирает всё лишнее
        self.assertEqual(self.shell.allowed(), [])                                      # разрешений при этом никто не записывал
        self.refuse("EXISTS", self.shell.look, self.path)                                # программа с карты назвалась именем приложения ОС
        self.refuse("EXISTS", self.shell.start, self.path)
        self.app.put(self.path + "/program.elf", program_file("other", rights=("files", "net")))
        disk.link("/sys/SYSTEM31/APPS/Other.app", self.path)                              # ссылка на программу с карты
        self.assertEqual(self.shell.look("/sys/SYSTEM31/APPS/Other.app")["answer"], P["ASKS"])
        self.denied("ASKS", "", "/sys/SYSTEM31/APPS/Other.app")

    def test_changed_program(self) -> None:
        """Разрешение дано программе, а не пути: другая на том же месте спросит снова."""
        about = self.shell.look(self.path)
        other = program_file("tool", rights=("files", "net"), body=b"other")
        self.app.put(self.path + "/program.elf", other)
        self.refuse("CHANGED", self.shell.allow, self.path, about["mark"])              # подменили, пока пользователь думал
        self.app.put(self.path + "/program.elf", self.elf)
        self.shell.allow(self.path, about["mark"])
        self.app.put(self.path + "/program.elf", other)
        self.denied("ASKS", "", self.path)
        self.app.rename(self.path, "/evo/Moved.app")
        self.app.put("/evo/Moved.app/program.elf", self.elf)
        self.shell.start("/evo/Moved.app")                                              # а прежняя запустится и на новом месте

    def test_never(self) -> None:
        for right in ("spawn", "system.write", "system.update", "settings.write", "tls.trust", "disk", "disk.source", "input.source", "programs.allow", "evo", "wifi", "нечто"):
            self.app.put(self.path + "/program.elf", program_file("tool", rights=("files", right)))
            if right == "нечто":
                self.refuse("BAD_MODULE", self.shell.look, self.path)
                continue
            about = self.shell.look(self.path)
            self.assertEqual(about["answer"], P["NEVER"])
            self.refuse("DENIED", self.shell.allow, self.path, about["mark"])
            self.denied("NEVER", right, self.path)
        self.assertEqual((host.programs(), self.shell.allowed()), ([], []))

    def test_who_may_ask(self) -> None:
        mark = self.shell.look(self.path)["mark"]
        nobody, half = self.new_shell(""), self.new_shell("programs")
        for step in (lambda: nobody.look(self.path), lambda: nobody.start(self.path), lambda: nobody.call(nobody.link, P["LIST"], 0), lambda: nobody.kill(1), lambda: nobody.wait(1),
                     lambda: nobody.call(nobody.link, P["ALLOWED"], 0), lambda: half.allow(self.path, mark), lambda: half.forget(mark), lambda: half.check(self.path)):
            self.refuse("DENIED", step)
        self.assertEqual(half.look(self.path)["answer"], P["ASKS"])
        self.refuse("NO_OPERATION", lambda: self.shell.call(self.shell.link, 99))
        self.refuse("BAD_VALUE", lambda: self.shell.call(self.shell.link, P["ALLOW"], data=b"short"))

    def test_store(self) -> None:
        """Список разрешений: предел, испорченный файл, полный диск."""
        service = self.program("system.write", host.SERVICE)
        lines = [f"{hashlib.sha256(bytes([n])).hexdigest()} old{n} files\n" for n in range(200)]
        service.put("/sys/programs.txt", ("".join(lines) + "junk\n" + "z" * 64 + " bad files\n\n" + lines[0][:70]).encode())
        self.restart_service()
        shell = self.new_shell()
        self.assertEqual(len(shell.allowed()), 200)
        mark = shell.look(self.path)["mark"]
        shell.allow(self.path, mark)
        self.assertEqual([one[1] for one in shell.allowed()], [f"old{n}" for n in range(1, 200)] + ["tool"])
        self.assertEqual(len(service.get("/sys/programs.txt").splitlines()), 200)
        self.system.set(fail_writes=1)
        with self.assertRaises(OsError):
            shell.forget(mark)
        self.system.set(fail_writes=0)
        self.assertEqual(len(shell.allowed()), 200)                                     # не записали — значит, не забыли
        self.refuse("DENIED", self.program("files files.write").put, "/sys/programs.txt", b"")
        shell.forget(mark)
        known = shell.allowed()
        self.system.set(fail_writes=1000)
        with self.assertRaises(OsError):
            shell.allow(self.path, mark)
        self.system.set(fail_writes=0)
        self.assertEqual(shell.allowed(), known)                                        # не записали — значит, и не разрешили
        self.assertEqual(self.answer(self.path)[:2], ("DENIED", P["ASKS"]))

    def test_unread_list_is_not_empty(self) -> None:
        """Список разрешений не прочёлся: это отказ, а не «никому ничего не разрешали». Прочтётся потом — всё на месте."""
        mark = self.shell.look(self.path)["mark"]
        self.shell.allow(self.path, mark)
        before = self.program("", host.SERVICE).get("/sys/programs.txt")
        self.restart_service()
        shell = self.new_shell()
        self.system.set(fail_reads=1000)
        for step in (lambda: shell.call(shell.link, P["ALLOWED"], 0, room=1000), lambda: shell.allow(self.path, mark), lambda: shell.start(self.path)):
            self.refuse("IO", step)
        self.system.set(fail_reads=0)
        self.assertEqual((shell.allowed(), self.program("", host.SERVICE).get("/sys/programs.txt")), ([(mark, "tool", "files net")], before))
        shell.start(self.path)

    def test_no_second_reading(self) -> None:
        """Посмотрели, разрешили, запустили: с диска программа читается один раз. И не держится в памяти вечно."""
        body = bytes(300_000)
        self.app.put(self.path + "/program.elf", program_file("tool", rights=("files",), body=body))
        self.app.flush("/evo")
        self.later()                                                            # только что записанному служба не верит (test_swap_at_once)
        mark = self.shell.look(self.path)["mark"]
        reads = self.evo.counts()["reads"]
        self.shell.allow(self.path, mark)
        self.shell.look(self.path)
        self.assertLess(self.evo.counts()["reads"] - reads, 20)                         # папки, но не саму программу
        used = self.server.memory()[0]
        self.assertGreater(used, 300_000)
        self.until(lambda: self.server.memory()[0] < used - 290_000, step=5000)
        self.shell.start(self.path)

    def test_swap_at_once(self) -> None:
        """Программу подменили в ту же секунду другой, такого же размера: время файла прежнее, а запустится всё равно новая."""
        first, second = (program_file("tool", body=letter * 100) for letter in (b"a", b"b"))
        self.app.put(self.path + "/program.elf", first)
        self.assertEqual(self.shell.look(self.path)["mark"], hashlib.sha256(first).digest())
        self.app.put(self.path + "/program.elf", second)
        self.shell.start(self.path)
        self.assertEqual((len(first), self.last().image()), (len(second), second))


def papers(build: str = "11111111", link: str = "https://site.example/tool.elf", **more) -> str:
    """Паспорт программы: сборка и адрес, откуда её скачивают."""
    rows = dict(build=build, download=link, repository="https://site.example/src", author="Автор") | more
    return "".join(f"{key} {value}\n" for key, value in rows.items() if value)


class Site:
    """Сервер автора: что лежит по какому пути. Отвечает настоящим HTTP на этом же ПК."""

    def __init__(self) -> None:
        self.files, self.asked, site = {}, [], self

        class Answer(BaseHTTPRequestHandler):
            def do_GET(self) -> None:                                                   # noqa: N802
                site.asked.append(self.path)
                status, lines, body = site.files.get(self.path, (404, {}, b"no"))
                self.send_response(status)
                for name, value in ({"Content-Length": len(body)} | lines).items():
                    self.send_header(name, str(value))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *_) -> None:
                pass
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Answer)
        threading.Thread(target=self.server.serve_forever, kwargs={"poll_interval": 0.02}, daemon=True).start()

    def put(self, path: str, body: bytes, status: int = 200, **lines) -> None:
        self.files[path] = (status, lines, body)

    def stop(self) -> None:
        self.server.shutdown()
        self.server.server_close()


class OriginTest(ProgramsTest):
    """Откуда программа: память ОС об адресе и сверка с тем, что выложил автор."""

    def setUp(self) -> None:
        super().setUp()
        self.elf = program_file("tool", passport=papers())
        self.evo = self.insert(images.make("fat32", {"Tool.app": {"program.elf": File(self.elf)}}))
        self.path = "/evo/Tool.app"

    def put(self, data: bytes, path: str = "") -> None:
        self.app.put((path or self.path) + "/program.elf", data)

    def test_first_start(self) -> None:
        """До первого запуска ОС о программе не знает ничего; запустили — помнит, и после сбоя тоже. Программы до её записей не дотянутся."""
        self.refuse("NOT_FOUND", self.shell.origin, self.path)
        self.assertEqual(self.shell.look(self.path)["answer"], 0)
        self.refuse("NOT_FOUND", self.shell.origin, self.path)                            # посмотреть — ещё не запустить
        self.shell.start(self.path)
        known = dict(name="tool", version="1.2.3", build="11111111", download="https://site.example/tool.elf", repository="https://site.example/src", author="Автор")
        self.assertEqual(self.shell.origin(self.path), known)
        self.restart_service()
        shell = self.new_shell()
        self.assertEqual(shell.origin(self.path), known)
        self.refuse("DENIED", self.program("files files.write").put, "/sys/origins.txt", b"")
        self.refuse("DENIED", self.new_shell("").origin, self.path)

    def test_other_address(self) -> None:
        """То же имя, а адрес другой: решает человек. Согласился — ОС помнит новый."""
        self.shell.start(self.path)
        moved = program_file("tool", version="1.3.0", passport=papers("22222222", "https://evil.example/tool.elf"))
        self.put(moved)
        about = self.shell.look(self.path)
        self.assertEqual(about["answer"], P["MOVED"])
        self.denied("MOVED", "", self.path)
        self.assertEqual(self.shell.origin(self.path)["download"], "https://site.example/tool.elf")   # отказ ничего не переписал
        self.shell.allow(self.path, about["mark"])
        self.assertEqual(self.shell.look(self.path)["answer"], 0)
        self.shell.start(self.path)
        self.assertEqual(self.shell.origin(self.path)["download"], "https://evil.example/tool.elf")
        self.put(program_file("tool", version="1.4.0", passport=papers("33333333", "")))   # адрес пропал: сам он пропасть не может
        self.assertEqual(self.shell.look(self.path)["answer"], P["MOVED"])

    def test_new_version_has_new_address(self) -> None:
        """В адресе обычно стоит номер версии. Место прежнее — вопроса нет; чужая папка того же сервера — вопрос. Сверяем по точному адресу."""
        site = self.network()
        link = "https://git.example/{}/tool/releases/download/v{}/Tool.elf".format

        def put(build: int, address: str) -> int:
            self.elf = program_file("tool", version=f"1.{build}.0", passport=papers(f"{build:08}", address))
            self.put(self.elf)
            return self.shell.look(self.path)["answer"]
        for build in (1, 2):
            self.assertEqual(put(build, link("author", build)), 0)
            site.put(link("author", build).removeprefix("https://git.example"), self.elf)
            self.assertEqual(self.shell.check(self.path)[0], P["CHECK_SAME"])            # 1.2 ещё не запускали, но место её — прежнее
            self.shell.start(self.path)
        self.assertEqual(put(3, link("other", 3)), P["MOVED"])
        self.assertEqual(self.shell.check(self.path)[0], P["CHECK_OTHER"])                # сверили с тем, что помним: там 1.2
        self.assertEqual(put(3, "https://GIT.example/author/new/Tool.elf"), 0)
        self.shell.start(self.path)
        for build, address, answer in ((4, "https://disk.example/get?id=1", P["MOVED"]), (5, "https://disk.example/get?id=2", P["MOVED"])):
            self.assertEqual(put(build, address), answer)                                # в облаке папка у всех одна: важен весь адрес
            self.shell.allow(self.path, self.shell.look(self.path)["mark"])

    def test_altered_file(self) -> None:
        """Версия и сборка прежние, а файл другой — вопрос. Новая сборка с тем же адресом — обычное обновление, и программа без сборки тоже."""
        self.shell.start(self.path)
        self.put(program_file("tool", body=b"virus", passport=papers()))
        self.assertEqual(self.shell.look(self.path)["answer"], P["ALTERED"])
        self.denied("ALTERED", "", self.path)
        self.put(program_file("tool", body=b"new", passport=papers("22222222")))
        self.shell.start(self.path)
        self.assertEqual(self.shell.origin(self.path)["build"], "22222222")
        self.put(program_file("tool", body=b"virus", passport=papers("")))                # номер сборки был и пропал, а версия та же
        self.assertEqual(self.shell.look(self.path)["answer"], P["ALTERED"])
        self.app.folder("/evo/Plain.app")
        for body in (b"one", b"two"):
            self.put(program_file("plain", body=body), "/evo/Plain.app")
            self.shell.start("/evo/Plain.app")
        self.app.folder("/evo/Late.app")                                                 # адреса не было, в новой версии появился
        for link in ("", "https://site.example/late.elf"):
            self.put(program_file("late", passport=papers("4444444" + str(len(link) % 10), link)), "/evo/Late.app")
            self.shell.start("/evo/Late.app")

    def test_question_with_rights(self) -> None:
        """Один ответ человека решает и о правах, и об адресе. Программ самой ОС не спрашивают ни о чём."""
        first, second = (program_file("tool", rights=("files",), passport=papers(build, link)) for build, link in (("1" * 8, "https://a.example/t"), ("2" * 8, "https://b.example/t")))
        self.put(first)
        self.shell.allow(self.path, self.shell.look(self.path)["mark"])
        self.assertEqual(self.shell.origin(self.path)["download"], "https://a.example/t")
        self.put(second)
        about = self.shell.look(self.path)
        self.assertEqual((about["answer"], about["rights"]), (P["MOVED"], "files"))
        self.shell.allow(self.path, about["mark"])
        self.shell.start(self.path)
        disk = self.program()
        for folder in ("/sys/SYSTEM31", "/sys/SYSTEM31/APPS", "/sys/SYSTEM31/APPS/Tool.app"):
            disk.folder(folder)
        disk.put("/sys/SYSTEM31/APPS/Tool.app/program.elf", first)
        self.assertEqual(self.shell.look("/sys/SYSTEM31/APPS/Tool.app")["answer"], 0)

    def test_full_disk(self) -> None:
        """Записать не вышло: программа всё равно запускается, а прежняя запись цела."""
        self.shell.start(self.path)
        self.put(program_file("tool", version="1.3.0", passport=papers("22222222")))
        self.system.set(fail_writes=1000)
        self.shell.start(self.path)
        self.system.set(fail_writes=0)
        self.assertEqual(self.shell.origin(self.path)["build"], "11111111")
        self.restart_service()
        self.assertEqual(self.new_shell().origin(self.path)["build"], "11111111")

    def network(self) -> Site:
        site = Site()
        self.addCleanup(site.stop)
        for kind in (winnet.Net, winnet.Tls):
            service = kind()
            service.names = {name: site.server.server_port for name in ("site.example", "evil.example", "home.local", "git.example", "disk.example")}
            self.addCleanup(service.stop)
        return site

    def test_check(self) -> None:
        site = self.network()
        site.put("/tool.elf", self.elf)
        self.assertEqual(self.shell.check(self.path), (P["CHECK_SAME"], dict(host="site.example", version="1.2.3", build="11111111")))
        site.put("/tool.elf", program_file("tool", version="1.3.0", passport=papers("22222222")))
        self.assertEqual(self.shell.check(self.path), (P["CHECK_OTHER"], dict(host="site.example", version="1.3.0", build="22222222")))
        site.put("/tool.elf", program_file("tool", body=b"clean", passport=papers()))
        self.assertEqual(self.shell.check(self.path)[0], P["CHECK_DIFFERS"])
        for body, status in ((b"<html>", 200), (program_file("other", passport=papers()), 200), (b"no", 404)):
            site.put("/tool.elf", body, status)
            self.assertEqual(self.shell.check(self.path)[0], P["CHECK_NOTHING"])
        self.assertEqual(self.shell.check(self.path)[1]["status"], "404")

    def test_check_with_archive(self) -> None:
        """Приложение — папка, и выкладывают его архивом. Нужную программу находим среди остальных, сжатую и нет; картинки пропускаем."""
        site = self.network()

        def pack(tool: bytes, method: int = zipfile.ZIP_DEFLATED, name: str = "Tool.app/program.elf") -> bytes:
            out = io.BytesIO()
            with zipfile.ZipFile(out, "w", method) as archive:
                archive.writestr("README.txt", "Привет")
                archive.writestr("Tool.app/res/map.bin", random.randbytes(200_000))
                archive.writestr("Other.app/program.elf", program_file("other", passport=papers()))
                archive.writestr(name, tool)
            return out.getvalue()
        self.elf = program_file("tool", body=bytes(range(256)) * 1000, passport=papers())
        self.put(self.elf)
        for body in (pack(self.elf), pack(self.elf, zipfile.ZIP_STORED), pack(self.elf, name="program.elf")):
            site.put("/tool.elf", body)
            self.assertEqual(self.shell.check(self.path)[0], P["CHECK_SAME"])
        site.put("/tool.elf", pack(program_file("tool", body=b"clean", passport=papers())))
        self.assertEqual(self.shell.check(self.path)[0], P["CHECK_DIFFERS"])
        whole = pack(self.elf)
        for body in (pack(self.elf, name="Tool.app/old.elf"), whole[:len(whole) // 2], b"PK\x03\x04", b"PK\x03\x04" + bytes(400)):
            site.put("/tool.elf", body)
            self.assertEqual(self.shell.check(self.path)[0], P["CHECK_NOTHING"])

    def test_check_asks_the_old_address(self) -> None:
        """Заражённая копия принесла свой адрес. Сверяем с тем, который ОС запомнила раньше, и подмена видна."""
        site = self.network()
        virus = program_file("tool", body=b"virus", passport=papers(link="https://evil.example/virus.elf"))
        site.put("/tool.elf", self.elf)
        site.put("/virus.elf", virus)
        self.shell.start(self.path)
        self.put(virus)
        verdict, about = self.shell.check(self.path)
        self.assertEqual((verdict, about["host"], site.asked), (P["CHECK_DIFFERS"], "site.example", ["/tool.elf"]))

    def test_check_without_address(self) -> None:
        """Нет адреса или он без защиты — сверять не с чем, и в сеть ОС не ходит. Своя домашняя сеть годится."""
        site = self.network()
        for link in ("", "http://site.example/tool.elf", "ftp://site.example/tool.elf", "tool.elf"):
            self.put(program_file("tool", passport=papers(link=link)))
            self.assertEqual(self.shell.check(self.path), (P["CHECK_NO_LINK"], {}))
        self.assertEqual(site.asked, [])
        home = program_file("tool", passport=papers(link="http://home.local/tool.elf"))
        self.put(home)
        site.put("/tool.elf", home)
        self.assertEqual(self.shell.check(self.path)[0], P["CHECK_SAME"])
        site.put("/tool.elf", b"", 302, Location="http://site.example/away.elf")          # увели с домашнего сервера на незащищённый
        site.put("/away.elf", home)
        self.assertEqual(self.shell.check(self.path)[0], P["CHECK_NOTHING"])

    def test_check_does_not_hold_others(self) -> None:
        """Сеть молчит — остальные программы запускаются как обычно."""
        site = self.network()
        gate = threading.Event()
        self.addCleanup(gate.set)
        real = site.files
        site.files = type("Slow", (dict,), {"get": lambda _, path, other=None: (gate.wait(20), real.get(path, other))[1]})()
        real["/tool.elf"] = (200, {}, self.elf)
        done = []
        other = self.new_shell()
        waiter = threading.Thread(target=lambda: done.append(other.check(self.path)[0]))
        waiter.start()
        self.until(lambda: site.asked)
        self.shell.start(self.path)
        self.assertEqual(done, [])
        gate.set()
        waiter.join(20)
        self.assertEqual(done, [P["CHECK_SAME"]])


class HoldTest(ProgramsTest):
    """Сбой самой службы, нетерпеливые клиенты, пределы."""

    def setUp(self) -> None:
        super().setUp()
        self.insert(images.make("fat32", {"A.app": {"program.elf": File(program_file("a"))}}))

    def test_service_restarts(self) -> None:
        numbers = [self.shell.start("/evo/A.app") for _ in range(3)]
        self.restart_service()
        shell = self.new_shell()
        self.assertEqual([(one["number"], one["name"], one["app"]) for one in shell.running()], [(number, "a", "/evo/A.app") for number in numbers])
        host.programs()[0].end(5)
        self.assertEqual(shell.wait(numbers[0])[:2], (ABI["OS_EXIT_NORMAL"], 5))
        shell.kill(numbers[1])
        self.assertEqual([one["number"] for one in shell.running()], numbers[2:])
        numbers.append(shell.start("/evo/A.app"))
        self.assertEqual([one["number"] for one in shell.running()], numbers[2:])

    def test_memory_of_ends(self) -> None:
        numbers = []
        for code in range(20):
            numbers.append(self.shell.start("/evo/A.app"))
            host.programs()[-1].end(code)
            self.assertEqual(self.shell.wait(numbers[-1])[1], code)
        self.refuse("NOT_FOUND", self.shell.wait, numbers[3])
        self.assertEqual([self.shell.wait(number)[1] for number in numbers[4:]], list(range(4, 20)))

    def test_quick_program(self) -> None:
        """Программа кончается, едва начавшись: её всё равно не теряют."""
        stop, ends = False, []

        def killer() -> None:
            while not stop:
                for program in host.programs():
                    program.end(3)
        thread = threading.Thread(target=killer)
        thread.start()
        try:
            for _ in range(60):
                ends.append(self.shell.wait(self.shell.start("/evo/A.app"))[1])
        finally:
            stop = True
            thread.join()
        self.assertEqual((ends, self.shell.running()), ([3] * 60, []))

    def test_impatient(self) -> None:
        """Зовут и бросают: место занимают только те, кто ждёт на самом деле."""
        number = self.shell.start("/evo/A.app")
        for _ in range(150):
            with self.assertRaises(OsError) as caught:
                self.shell.wait(number, timeout=1)
            self.assertEqual(caught.exception.status, E["TIMEOUT"])
        crowd = [self.new_shell("programs", f"s{n}") for n in range(9)]
        ends, threads = [], []
        for shell in crowd:                                                             # девять терпеливых — из разных процессов
            threads.append(threading.Thread(target=lambda s=shell: ends.append(s.wait(number)[1])))
            threads[-1].start()
        time.sleep(0.2)
        self.last().end(9)
        for thread in threads:
            thread.join(20)
        self.assertEqual(ends, [9] * 9)

    def test_one_takes_all(self) -> None:
        """Одна программа ждёт восемью потоками; девятому — отказ, а соседу место есть."""
        number, seen = self.shell.start("/evo/A.app"), []

        def wait(shell: Shell) -> None:
            try:
                seen.append(shell.wait(number)[1])
            except OsError as error:
                seen.append(error.status)
        threads = [threading.Thread(target=wait, args=(self.shell,)) for _ in range(12)]
        for thread in threads:
            thread.start()
        self.until(lambda: len(seen) == 4)
        self.assertEqual(seen, [E["FULL"]] * 4)
        neighbour = threading.Thread(target=wait, args=(self.new_shell("programs", "other"),))
        neighbour.start()
        time.sleep(0.1)
        self.last().end(1)
        for thread in (*threads, neighbour):
            thread.join(20)
        self.assertEqual(sorted(seen), [E["FULL"]] * 4 + [1] * 9)

    def test_nothing_is_lost(self) -> None:
        def work() -> None:
            for _ in range(25):
                number = self.shell.start("/evo/A.app", b"x")
                self.shell.look("/evo/A.app")
                self.shell.running()
                self.shell.kill(number)
                self.refuse("BAD_MODULE", self.shell.start, "/evo")
        work()
        blocks = self.server.memory()[1]
        work()
        self.assertLessEqual(self.server.memory()[1], blocks + 3)


class CacheTest(ProgramsTest):
    """Системный кэш: нужен ли он и где — решает служба."""

    system_blocks = 1024                                                                # на /sys хватило бы места и кэшу

    def setUp(self) -> None:
        super().setUp()
        self.elf = program_file("game", body=random.Random(1).randbytes(200_000))
        self.tree = {"program.elf": File(self.elf), "res": {"map": File(random.Random(2).randbytes(150_000)), "deep": {"a.txt": File(b"aaa")}}, "empty": {}}
        self.evo = self.insert(images.make("fat32", {"Game.app": self.tree, "Small.app": {"program.elf": File(program_file("small", body=bytes(200_000)))}}), flags=SLOW)
        self.app.link("/evo/Game.app/res/link", "deep/a.txt")
        self.later()

    def usb(self, blocks: int = 0, **more):
        return self.insert(images.make("fat32", more, blocks=blocks), "usb")

    def copies(self) -> dict:
        try:
            return {name: self.app.list(f"{CACHE}/{name}") for name in self.app.list(CACHE)}
        except OsError:
            return {}

    def same(self, one: str, other: str) -> None:
        whole = [{path[len(top):]: what for path, what in self.app.walk(top).items()} for top in (one, other)]
        self.assertEqual(*whole)

    def ready(self) -> list[str]:
        return [name for name, inside in self.copies().items() if "index" in inside and "index.new" not in inside and inside["index"][1] > 40]

    def play(self, path: str = "/evo/Game.app") -> Running:
        """Запустить и сразу кончить; вернуть, каким приложение было."""
        number = self.shell.start(path)
        app = self.last()
        app.cached = self.shell.running()[-1]["cached"]
        app.end()
        self.shell.wait(number)
        return app

    def copied(self, count: int = 1) -> list[str]:
        return self.until(lambda: len(self.ready()) == count and self.ready(), step=20)

    def nothing(self) -> None:
        """Подождать и увидеть, что копии нет."""
        for _ in range(30):
            advance(200)
            time.sleep(0.01)
        self.assertEqual(self.ready(), [])

    def test_copy(self) -> None:
        self.usb()
        app = self.play()
        self.assertEqual((app.copy, app.cached), ("", 0))
        name, = self.copied()
        self.assertTrue(name.startswith("game-"))
        self.same(f"{CACHE}/{name}/app", "/evo/Game.app")
        for path in ("/program.elf", "/res/map"):                                       # и время файлов приложение видит одно и то же
            self.assertEqual(self.app.stat(f"{CACHE}/{name}/app{path}"), self.app.stat("/evo/Game.app" + path))
        self.assertEqual(self.app.real(f"{CACHE}/{name}/app/res/link", F["ITSELF"]), "deep/a.txt")
        number = self.shell.start("/evo/GAME.APP")                                      # тот же путь другими буквами
        app = self.last()
        self.assertEqual((app.copy, self.shell.running()[0]["cached"], app.data), (f"{CACHE}/{name}/app", 1, "/evo/GAME.APP/data"))
        reads = self.evo.counts()["reads"]
        self.assertEqual((app.get("/app/res/link"), len(app.get("/app/res/map")), app.image()), (b"aaa", 150_000, self.elf))
        self.assertEqual(self.evo.counts()["reads"], reads)                             # медленный диск не тронут
        self.app.path("REMOVE", f"{CACHE}/{name}/index")                                # кэш удалили посреди работы
        self.app.remove(f"{CACHE}/{name}/app/res/map")
        self.assertEqual(len(app.get("/app/res/map")), 150_000)
        self.shell.kill(number)

    def test_data_folder_stays_on_card(self) -> None:
        """Изменение данных пользователя не влияет на копию. Вложенная res/data остаётся ресурсом."""
        self.usb()
        self.app.folder("/evo/Game.app/DaTa")
        self.app.put("/evo/Game.app/DaTa/save", b"first")
        self.app.folder("/evo/Game.app/res/data")
        self.app.put("/evo/Game.app/res/data/map", b"level")
        self.later()
        self.play()
        name, = self.copied()
        copy = f"{CACHE}/{name}/app"
        self.assertNotIn("data", {entry.lower() for entry in self.app.list(copy)})
        self.assertEqual(self.app.get(f"{copy}/res/data/map"), b"level")
        number = self.shell.start("/evo/Game.app")
        app = self.last()
        self.assertEqual((app.copy, app.get("/data/save")), (copy, b"first"))
        app.put("/data/save", b"second")
        self.shell.kill(number)
        self.assertEqual(self.app.get("/evo/Game.app/data/save"), b"second")
        self.assertEqual(self.play().copy, copy)

    def test_data_file_is_resource(self) -> None:
        self.usb()
        self.app.put("/evo/Game.app/data", b"resource")
        self.later()
        self.play()
        name, = self.copied()
        self.assertEqual(self.app.get(f"{CACHE}/{name}/app/data"), b"resource")
        self.assertEqual(self.play().data, "/evo/data/Game")

    def test_not_needed(self) -> None:
        """Нет быстрого диска, диск не медленный, приложение маленькое, время файлов неизвестно — копии нет."""
        self.play()
        self.nothing()
        self.assertNotIn("SYSTEM31", self.app.list("/sys"))                               # flash платы — не место для кэша
        self.usb()
        self.play("/evo/Small.app")
        self.nothing()
        self.app.path("SET", "/evo/Game.app/res/map", F["SET_TIME"], 0)
        if self.app.stat("/evo/Game.app/res/map")[2] == 0:
            self.play()
            self.nothing()
        self.app.folder("/usb/Fast.app")
        self.app.put("/usb/Fast.app/program.elf", self.elf)
        self.app.put("/usb/Fast.app/data", bytes(200_000))
        self.later()
        self.play("/usb/Fast.app")
        self.nothing()

    def test_changed_app(self) -> None:
        """Приложение обновили — прежняя копия не годится, делается новая."""
        self.usb()
        self.play()
        name, = self.copied()
        self.app.put("/evo/Game.app/res/deep/new.txt", b"new")
        app = self.play()
        self.assertEqual(app.copy, "")
        for _ in range(20):                                                             # файл записан только что: копию делать рано
            advance(100)
            time.sleep(0.01)
        self.assertEqual((self.ready(), self.play().copy), ([name], ""))
        self.later()
        self.until(lambda: self.ready() and "new.txt" in self.app.list(f"{CACHE}/{name}/app/res/deep"), step=20)
        self.assertEqual(self.play().copy, f"{CACHE}/{name}/app")
        other = program_file("game", body=random.Random(3).randbytes(200_000), version="2.0.0")
        self.app.put("/evo/Game.app/program.elf", other)
        self.assertEqual((self.play().image(), self.app.stat("/evo/Game.app/program.elf")[1]), (other, len(other)))

    def test_changed_while_copying(self) -> None:
        """Приложение изменили, пока с него делалась копия: такая копия не останется."""
        usb = self.usb()
        for path, data in (("/res/map", bytes(150_000)), ("/program.elf", program_file("game", body=bytes(200_000)))):
            usb.set(delay_ms=20)
            self.play()
            self.until(lambda: any("app" in inside for inside in self.copies().values()), step=5)
            self.app.put("/evo/Game.app" + path, data)
            usb.set(delay_ms=0)
            for _ in range(40):
                advance(200)
                time.sleep(0.01)
            self.assertEqual(self.ready(), [])
            self.later()
        self.play()
        name, = self.copied()
        self.same(f"{CACHE}/{name}/app", "/evo/Game.app")

    def test_too_deep(self) -> None:
        """Слишком глубокие папки и слишком много файлов в копию не берутся, а приложение работает."""
        self.usb(blocks=300_000)                                                        # на тысячу файлов служба считает с запасом: 32 МБ
        self.app.folder("/evo/Deep.app")
        self.app.put("/evo/Deep.app/program.elf", self.elf)
        self.app.put("/evo/Deep.app/data", bytes(100_000))
        self.app.folder("/evo/Many.app")
        self.app.put("/evo/Many.app/program.elf", self.elf)
        self.app.put("/evo/Many.app/data", bytes(100_000))
        path = "/evo/Deep.app"
        for _ in range(8):
            path += "/d"
            self.app.folder(path)
        self.app.put(path + "/last", b"1")
        for n in range(999):
            self.app.link(f"/evo/Many.app/{n}", "data")
        self.later()
        self.play("/evo/Deep.app")
        self.play("/evo/Many.app")
        self.nothing()
        self.app.remove(path + "/last")
        self.app.remove("/evo/Many.app/998")
        self.play("/evo/Deep.app")
        self.copied(1)
        self.play("/evo/Many.app")
        self.copied(2)

    def test_damaged_copy(self) -> None:
        """Программу в копии испортили: запускается настоящая, а копия делается заново."""
        self.usb()
        self.play()
        name, = self.copied()
        path = f"{CACHE}/{name}/app/program.elf"
        spoiled = bytearray(self.elf)
        spoiled[1000] ^= 1
        self.app.put(path, bytes(spoiled))
        app = self.play()
        self.assertEqual((app.copy, app.image()), ("", self.elf))
        self.until(lambda: self.ready() and self.app.get(path) == self.elf, step=20)
        self.app.put(f"{CACHE}/{name}/index", b"VDAC4 OS application copy 1\njunk")
        self.assertEqual(self.play().copy, "")
        self.until(self.ready, step=20)                                                 # служба уже делает копию заново: не мешать ей на полпути
        self.app.remove(f"{CACHE}/{name}/index")
        self.assertEqual(self.play().copy, "")

    def test_forged_copy(self) -> None:
        """Кэш лежит на обычном диске, и туда может писать кто угодно. Копию с чужой описью ОС не запустит, как бы хорошо её ни подделали."""
        self.usb()
        self.play()
        name, = self.copied()
        top = f"{CACHE}/{name}"
        self.assertEqual(self.play().copy, f"{top}/app")
        virus = program_file("game", body=random.Random(9).randbytes(200_000))
        self.assertEqual(len(virus), len(self.elf))
        when = self.app.stat(f"{top}/app/program.elf")[2]
        self.app.put(f"{top}/app/program.elf", virus)
        self.app.path("SET", f"{top}/app/program.elf", F["SET_TIME"], when)
        index = self.app.get(f"{top}/index")
        mark, other = (hashlib.sha256(data).hexdigest().encode() for data in (self.elf, virus))
        self.assertIn(mark, index)
        self.app.put(f"{top}/index", index.replace(mark, other))
        app = self.play()
        self.assertEqual((app.copy, app.image()), ("", self.elf))
        self.until(lambda: self.ready() and self.app.get(f"{top}/app/program.elf") == self.elf, step=20)   # и копию служба сделает заново
        self.until(lambda: self.play().copy == f"{top}/app", step=20)
        self.restart_service()                                                          # свою копию служба узнаёт и после сбоя
        self.shell = self.new_shell()
        self.assertEqual(self.play().copy, f"{top}/app")

    def test_disk_with_copy_leaves(self) -> None:
        self.usb()
        self.play()
        self.copied()
        number = self.shell.start("/evo/Game.app")
        app = self.last()
        self.assertNotEqual(app.copy, "")
        self.detach("usb")
        self.assertEqual(app.get("/app/res/deep/a.txt"), b"aaa")
        self.shell.kill(number)
        self.assertEqual(self.play().copy, "")

    def test_room(self) -> None:
        """Мало места: уходит то, что дольше не запускали; работающее и чужое остаётся."""
        self.usb(blocks=70000)                                                          # 34 МБ: десятая часть — запас, четверть — предел для одного
        for n in range(4):
            self.app.folder(f"/evo/G{n}.app")
            self.app.put(f"/evo/G{n}.app/program.elf", program_file("game", body=random.Random(n).randbytes(300_000)))
            self.app.put(f"/evo/G{n}.app/data", bytes(6_500_000), step=1 << 20)
        self.later()
        self.app.folder("/usb/SYSTEM31")
        self.app.folder(CACHE)
        self.app.folder(f"{CACHE}/foreign")
        self.app.put(f"{CACHE}/foreign/index", b"mine")
        for n in range(4):
            self.clock.now += 5000
            self.play(f"/evo/G{n}.app")
            self.copied(n + 1)
        self.clock.now += 5000
        self.assertNotEqual(self.play("/evo/G0.app").copy, "")                          # нужна — значит, теперь самая свежая
        held = self.shell.start("/evo/G1.app")                                          # самая старая, но работает
        self.clock.now += 5000
        self.app.folder("/evo/G9.app")
        self.app.put("/evo/G9.app/program.elf", program_file("game", body=random.Random(9).randbytes(300_000)))
        self.app.put("/evo/G9.app/data", bytes(6_500_000), step=1 << 20)
        self.later()
        self.play("/evo/G9.app")
        self.until(lambda: any(name.startswith("g9-") for name in self.ready()), step=20)
        self.assertEqual(sorted(name[:2] for name in self.copies()), ["fo", "g0", "g1", "g3", "g9"])
        self.shell.kill(held)
        self.app.put("/usb/filler", bytes(1))
        number, _ = self.app.open_file("/usb/filler", WRITE)
        self.app.resize(number, (self.app.space("/usb")[1] - 200) * 1024)
        self.app.close_file(number)
        self.app.put("/evo/G9.app/data", bytes(6_400_000), step=1 << 20)
        self.later()
        self.play("/evo/G9.app")                                                        # места нет, даже если убрать всё своё
        for _ in range(30):
            advance(200)
            time.sleep(0.01)
        self.assertIn("foreign", self.copies())

    def test_clean(self) -> None:
        """Человек попросил освободить место: копии уходят, кроме той, с которой сейчас работают, и чужого."""
        self.usb()
        self.play()
        self.copied()
        self.app.folder("/evo/Other.app")
        self.app.put("/evo/Other.app/program.elf", program_file("other", body=random.Random(4).randbytes(200_000)))
        self.app.put("/evo/Other.app/data", bytes(200_000))
        self.later()
        self.play("/evo/Other.app")
        self.copied(2)
        self.app.folder(f"{CACHE}/foreign")
        self.app.put(f"{CACHE}/foreign/index", b"mine")
        clean = lambda: self.shell.call(self.shell.link, P["CLEAN"])[0][0]              # noqa: E731
        homes = lambda: self.shell.call(self.shell.link, P["CACHE"], 0, room=256)       # noqa: E731
        (kbytes, count, *_), path = homes()
        self.assertEqual((path.decode(), count), (CACHE, 2))                            # где кэш и сколько занимает: видно ещё до чистки
        self.assertIn(kbytes, range(390 + 340, 480 + 430))
        with self.assertRaises(OsError):
            self.shell.call(self.shell.link, P["CACHE"], 1, room=256)                   # больше быстрых дисков нет
        held = self.shell.start("/evo/Game.app")
        app = self.last()
        self.assertIn(clean(), range(390, 480))                                         # КБ: столько весит Other.app
        self.assertEqual(homes()[0][1], 1)
        self.assertEqual([name[:4] for name in self.ready()], ["game"])
        self.assertEqual(len(app.get("/app/res/map")), 150_000)
        self.shell.kill(held)
        self.assertIn(clean(), range(340, 430))
        self.assertEqual((sorted(self.copies()), clean()), (["foreign"], 0))
        with self.assertRaises(OsError) as error:
            Shell("files", "stranger").call(self.shell.link, P["CLEAN"])
        self.assertLess(error.exception.status, 0)

    def fast(self) -> dict:
        """Где может лежать кэш: диск — (КБ, копий, признаки, сколько осталось перенести)."""
        out = {}
        while True:
            try:
                ret, path = self.shell.call(self.shell.link, P["CACHE"], len(out), room=300)
            except OsError as error:
                self.assertEqual(error.status, E["NOT_FOUND"])
                return out
            _, disk, *folder = path.decode().split("/")
            self.assertEqual(folder, ["SYSTEM31", "CACHE"])
            out[disk] = tuple(ret)

    def on(self, disk: str) -> list[str]:
        """Готовые копии на этом диске."""
        try:
            inside = {name: self.app.list(f"/{disk}/SYSTEM31/CACHE/{name}") for name in self.app.list(f"/{disk}/SYSTEM31/CACHE")}
        except OsError:
            return []
        return sorted(name for name, files in inside.items() if "index" in files and "index.new" not in files and files["index"][1] > 40)

    def move(self, disk: str, take: bool) -> None:
        self.shell.call(self.shell.link, P["HOME"], int(take), data=disk.encode())

    def two(self):
        """Два быстрых диска, настройки и две копии: на первом по имени."""
        settings = Settings()
        self.addCleanup(settings.stop)
        self.usb()
        self.insert(images.make("fat32", {}), "card")
        self.app.folder("/evo/Other.app")
        self.app.put("/evo/Other.app/program.elf", program_file("other", body=random.Random(4).randbytes(200_000)))
        self.app.put("/evo/Other.app/data", bytes(200_000))
        self.later()
        for number, name in enumerate(("Game", "Other"), 1):
            self.assertEqual(self.play(f"/evo/{name}.app").copy, "")
            self.until(lambda count=number: len(self.on("card")) == count, step=20)
        self.assertEqual(self.on("usb"), [])                                            # кэш живёт на одном диске
        return settings

    def test_other_disk(self) -> None:
        """Человек выбрал для кэша другой диск: копии переезжают или делаются заново, а с прежнего уходят."""
        settings, home = self.two(), P["CACHE_HOME"]
        self.assertEqual([(disk, about[1:]) for disk, about in self.fast().items()], [("card", (2, home, 0)), ("usb", (0, 0, 0))])
        names, reads = self.on("card"), self.evo.counts()["reads"]
        self.move("usb", True)
        self.until(lambda: not settings.text("programs.cache.left"), step=20)
        self.assertEqual((self.on("card"), self.on("usb"), settings.text("programs.cache")), ([], names, "usb"))
        self.assertLess(self.evo.counts()["reads"] - reads, 20)                         # медленный диск ради этого не читали заново
        self.same(f"{CACHE}/{names[0]}/app", "/evo/Game.app")
        self.assertEqual({disk: about[1:] for disk, about in self.fast().items()}, {"card": (0, 0, 0), "usb": (2, home, 0)})
        self.assertEqual(self.play().copy, f"{CACHE}/{names[0]}/app")                   # перенесённая копия годится
        self.move("card", False)
        self.until(lambda: not settings.text("programs.cache.left"), step=20)
        self.assertEqual((self.on("card"), self.on("usb")), ([], []))
        self.assertEqual(self.play().copy, "")
        self.until(lambda: self.on("card") == names[:1], step=20)                       # и делается заново там, где велели
        for wrong in ("evo", "sys", "nowhere", ""):
            with self.assertRaises(OsError) as error:
                self.move(wrong, True)
            self.assertEqual(error.exception.status, E["NOT_FOUND"], wrong)
        self.assertEqual(settings.text("programs.cache"), "card")

    def test_other_disk_while_playing(self) -> None:
        """Приложение работает с копии: переезд его не трогает, а прежняя копия уйдёт, когда станет не нужна."""
        settings = self.two()
        names = self.on("card")
        held = self.shell.start("/evo/Game.app")
        app = self.last()
        self.assertEqual(app.copy, f"/card/SYSTEM31/CACHE/{names[0]}/app")
        self.move("usb", True)
        self.until(lambda: self.on("usb") == names and self.on("card") == names[:1], step=20)
        self.assertEqual((len(app.get("/app/res/map")), settings.text("programs.cache.left")), (150_000, "card"))
        self.shell.kill(held)
        self.app.put("/evo/Other.app/data", bytes(210_000))                             # следующее дело кэша уберёт и её
        self.later()
        self.play("/evo/Other.app")
        self.until(lambda: not settings.text("programs.cache.left"), step=20)
        self.assertEqual(self.on("card"), [])

    def test_chosen_disk_is_away(self) -> None:
        """Выбранный диск вынули: кэш ждёт его и на другой сам не переезжает."""
        settings, home, away = self.two(), P["CACHE_HOME"], P["CACHE_AWAY"]
        names = self.on("card")
        self.move("usb", True)
        self.until(lambda: not settings.text("programs.cache.left"), step=20)
        self.detach("usb")
        self.assertEqual({disk: about[1:] for disk, about in self.fast().items()}, {"card": (0, 0, 0), "usb": (0, home | away, 0)})
        self.assertEqual(self.play().copy, "")
        for _ in range(20):
            advance(200)
            time.sleep(0.01)
        self.assertEqual(self.on("card"), [])
        self.move("card", True)                                                         # тогда человек выбирает тот, что есть
        self.play()
        self.until(lambda: self.on("card") == names[:1], step=20)
        self.assertEqual(settings.text("programs.cache.left"), "usb")                   # вернётся — копии с него уйдут

    def test_changed_mind(self) -> None:
        """Диск сменили посреди копирования и тут же ещё раз: недоделанного не остаётся нигде, кэш — на последнем выбранном."""
        settings = self.two()
        self.app.put("/evo/Game.app/res/map", random.Random(5).randbytes(400_000))
        self.later()
        self.evo.set(delay_ms=3)
        self.play()
        self.until(lambda: len(self.app.list("/card/SYSTEM31/CACHE")) == 2 and len(self.on("card")) == 1, step=5)
        self.move("usb", True)
        self.move("card", True)
        self.move("usb", False)
        self.evo.set(delay_ms=0)
        self.until(lambda: not settings.text("programs.cache.left"), step=20)
        self.assertEqual((self.app.list("/card/SYSTEM31/CACHE"), settings.text("programs.cache"), self.fast()["usb"][3]), ({}, "usb", 0))
        self.play()
        self.until(lambda: len(self.on("usb")) == 1, step=20)

    def test_interrupted(self) -> None:
        """Копирование прервал сбой службы: недоделанное не годится и убирается."""
        usb = self.usb()
        usb.set(delay_ms=5)
        self.play()
        self.until(lambda: self.copies(), step=5)
        self.restart_service()
        usb.set(delay_ms=0)
        shell = self.shell = self.new_shell()
        self.assertEqual(self.ready(), [])
        self.assertEqual(self.play().copy, "")
        name, = self.copied()
        self.same(f"{CACHE}/{name}/app", "/evo/Game.app")
        self.assertEqual(shell.running(), [])
        self.app.flush("/usb")
        self.sound(usb.image())

    def test_restart_keeps_the_copy(self) -> None:
        """Служба перезапустилась, пока приложение читает из копии: копию не трогают."""
        self.usb()
        self.play()
        name, = self.copied()
        self.shell.start("/evo/Game.app")
        app = self.last()
        self.restart_service()
        self.shell = self.new_shell()
        self.assertEqual(self.shell.running()[0]["cached"], 1)
        self.app.put("/evo/Game.app/res/deep/new.txt", b"new")
        self.assertEqual(self.play().copy, "")
        for _ in range(30):
            advance(200)
            time.sleep(0.01)
        self.assertNotIn("new.txt", self.app.list(f"{CACHE}/{name}/app/res/deep"))
        self.assertEqual(len(app.get("/app/res/map")), 150_000)


if __name__ == "__main__":
    unittest.main()
