"""Служба formats: реестр форматов, выдача работы модулям форматов, присмотр за ними; тексты.

Картинки настоящими модулями сверяет с эталоном tests/pictures. Здесь — то, что вокруг: как узнаётся файл, откуда берутся модули,
что бывает, когда модуль падает, молчит или врёт. Там, где нужен «плохой» модуль, за него говорит сама проверка (Player).
"""
import io
import struct
import sys
import time
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "host")]

import formatbench                                                                      # noqa: E402
import host                                                                             # noqa: E402
from fakes import Files                                                                 # noqa: E402
from host import ABI, Client, Module, OsError                                           # noqa: E402
from PIL import Image                                                                   # noqa: E402

KINDS = {name: ABI[f"FORMATS_{name}"] for name in ("PICTURE", "TEXT", "SOUND", "VIDEO")}
ABOUT = struct.Struct("<II16s32s48s64s")                                                # struct formats_about
JOB = struct.Struct("<3I4I16s64s")                                                      # struct codec_job
ZZZ = {"format.txt": b"kind picture\nformat zzz Zed\nmime image/x-zed\nnames zzz\nstarts 5A 5A\n"}
RUSSIAN = "Съешь же ещё этих мягких французских булок, да выпей чаю.\nВторая строка подлиннее первой: в ней есть ё, Ё и цифры 1234.\n"


def png(color=(200, 30, 60), size=(40, 30)) -> bytes:
    out = io.BytesIO()
    Image.new("RGB", size, color).save(out, "PNG")
    return out.getvalue()


def word(raw: bytes) -> str:
    return raw.split(b"\0")[0].decode()


def error(caught) -> str:
    return host.ERRORS[caught.exception.status]


class Player:
    """Модуль формата, за который говорит проверка: служба formats его запустила, а что он скажет — решаем мы."""

    def __init__(self, name: str, timeout: float = 5) -> None:
        end = time.monotonic() + timeout
        while not (found := [p for p in host.programs() if p.name == name]):
            assert time.monotonic() < end, f"службу не просили запускать {name}"
            time.sleep(0.005)
        self.program = found[-1]
        self.link = self.program.open("codec.picture")

    def do(self, name: str, *args, **more) -> tuple[list, bytes]:
        return self.program.call(self.link, ABI[f"CODEC_{name}"], *args, **more)

    def next(self) -> dict:
        _, raw = self.do("NEXT", room=JOB.size)
        number, low, high, *arg, kind, name = JOB.unpack(raw)
        return {"id": number, "size": low | high << 32, "arg": arg[:4], "format": word(kind), "name": word(name)}


class FormatsTest(unittest.TestCase):
    def start(self, *modules: str, more: dict | None = None, rights: str = "files") -> None:
        host.forget()
        self.files = Files(**(formatbench.on_disk(*modules) | (more or {})))
        self.formats = Module("formats")
        self.runner = formatbench.Runner(*formatbench.PICTURES, "plain")
        self.app = Client("program", host.PROGRAM, rights)
        self.registry, self.picture, self.text = (self.app.open(name) for name in ("formats", "picture", "text"))
        self.pool = ThreadPoolExecutor(4)
        self.addCleanup(self.stop)

    def stop(self) -> None:
        self.pool.shutdown(wait=False)
        self.app.stop()
        self.assertEqual(self.formats.faults(), 0, host.journal())
        self.formats.stop()
        self.assertEqual(self.runner.stop(), 0, host.journal())
        self.files.stop()

    def put(self, path: str, data: bytes) -> str:
        self.files.files[path] = data
        return path

    def module(self, folder: str, files: dict, name: str = "zzz") -> None:
        """Положить на диск модуль формата: files — его format.txt; программа — одно описание, говорить за неё будет Player."""
        for file, data in ({"program.elf": host.program_file(name=name, version="0.1.0", needs=("codec.picture",))} | files).items():
            self.put(f"{folder}/{file}", data)

    def about(self, raw: bytes) -> dict:
        number, kind, short, name, mime, names = ABOUT.unpack(raw)
        return {"number": number, "kind": kind, "id": word(short), "name": word(name), "mime": word(mime), "names": word(names).split()}

    def all(self) -> dict:
        found = {}
        while True:
            try:
                one = self.about(self.app.call(self.registry, ABI["FORMATS_LIST"], len(found), room=ABOUT.size)[1])
            except OsError:
                return found
            found[one["id"]] = one

    def of_file(self, name: str, data: bytes) -> str:
        return self.about(self.app.call(self.registry, ABI["FORMATS_OF_FILE"], data=self.put(f"/evo/{name}", data).encode(), room=ABOUT.size)[1])["id"]

    def open_picture(self, path: str, size=(0, 0)) -> tuple[tuple, bytes]:
        ret, _ = self.app.call(self.picture, ABI["PICTURE_OPEN"], size[0] | size[1] << 16, 0, 0, data=path.encode())
        return self.rows(ret)

    def rows(self, ret: list) -> tuple[tuple, bytes]:
        width, height = ret[1] & 0xFFFF, ret[1] >> 16
        stride, rows = (width + 1) // 2 * 4, b""
        while len(rows) < stride * height:
            rows += self.app.call(self.picture, ABI["PICTURE_READ"], ret[0], len(rows) // stride, room=65536)[1]
        self.app.call(self.picture, ABI["PICTURE_CLOSE"], ret[0])
        return (width, height), rows

    def read_text(self, data: bytes, encoding: str = "AUTO", limit: int = 0, name: str = "x.txt") -> tuple[str, str, int]:
        """Текст, кодировка и «это только начало»."""
        ret, _ = self.app.call(self.text, ABI["TEXT_OPEN"], ABI[f"TEXT_{encoding}"], limit, data=self.put(f"/evo/{name}", data).encode())
        out = b""
        while len(out) < ret[1]:
            out += self.app.call(self.text, ABI["TEXT_READ"], ret[0], len(out), room=30000)[1]
        self.app.call(self.text, ABI["TEXT_CLOSE"], ret[0])
        return out.decode("utf-8"), next(name[5:] for name, value in ABI.items() if name.startswith("TEXT_") and value == ret[2] and name[5:] in ("UTF8", "CP1251", "CP866", "KOI8R")), ret[3]

    def test_share(self) -> None:
        """Пока большой снимок читается, программа узнаёт, какая доля уже прочитана; чужих и закрытых картинок не видно."""
        self.start("jpeg")
        link = self.app.open("picture")                                                 # первая связь ждёт ответа на OPEN
        ask = lambda app, link, name="big.jpg": app.call(link, ABI["PICTURE_SHARE"], data=f"/evo/{name}".encode())[0][0]
        out = io.BytesIO()
        Image.effect_noise((1000, 800), 90).convert("RGB").save(out, "JPEG", quality=95)
        self.put("/evo/big.jpg", out.getvalue())
        self.files.slow["/evo/big.jpg"] = 0.05
        for name in ("big.jpg", "", "other.jpg"):
            with self.assertRaises(OsError) as caught:
                ask(self.app, link, name)
            self.assertEqual(error(caught), "OS_E_NOT_FOUND", name)
        other = Client("other", host.PROGRAM, "files")
        self.addCleanup(other.stop)
        stranger = other.open("picture")
        seen, opened = [], self.pool.submit(self.open_picture, "/evo/big.jpg", (200, 200))
        while not opened.done():
            try:
                seen.append(ask(self.app, link))
            except OsError:
                self.assertFalse(seen[:-1] and not opened.done() and seen[-1] < 900)    # ещё открывают или уже закончили
            with self.assertRaises(OsError):
                ask(other, stranger)
            time.sleep(0.01)
        self.assertEqual(opened.result()[0], (200, 160))
        self.assertEqual(seen, sorted(seen))
        self.assertGreater(len(set(seen)), 4)
        self.assertGreater(max(seen), 700)

    # ---- Реестр ----

    def test_list(self) -> None:
        self.start(*formatbench.PICTURES, "plain")
        found = self.all()
        self.assertEqual(sorted(found), ["bmp", "gif", "jpeg", "plain", "png", "svg", "webp"])
        self.assertEqual(found["jpeg"] | {"number": 0}, {"number": 0, "kind": KINDS["PICTURE"], "id": "jpeg", "name": "JPEG", "mime": "image/jpeg", "names": ["jpg", "jpeg", "jpe", "jfif"]})
        self.assertEqual((found["plain"]["kind"], found["plain"]["mime"]), (KINDS["TEXT"], "text/plain"))

    def test_file_is_known_by_its_content(self) -> None:
        self.start(*formatbench.PICTURES, "plain")
        self.assertEqual(self.of_file("Море.jpg", png()), "png")                        # имя соврало — верим содержимому
        self.assertEqual(self.of_file("Письмо.txt", RUSSIAN.encode("cp1251")), "plain")
        self.assertEqual(self.of_file("без расширения", b"plain words"), "plain")        # всё, что похоже на текст
        self.assertEqual(self.of_file("a.svg", b'\xEF\xBB\xBF <?xml version="1.0"?><svg width="1"/>'), "svg")
        self.assertEqual(self.of_file("page.svg", b"<html><body><svg/></body></html>"), "plain")   # страница, а не рисунок
        self.assertEqual(self.of_file("x.webp", b"RIFF\x10\0\0\0WEBPVP8 "), "webp")
        with self.assertRaises(OsError) as caught:
            self.of_file("a.bin", b"\0\1\2\3" * 100)
        self.assertEqual(error(caught), "OS_E_NOT_FOUND")

    def test_data_from_memory(self) -> None:
        self.start(*formatbench.PICTURES, "plain")
        ask = lambda name, head: self.about(self.app.call(self.registry, ABI["FORMATS_OF_DATA"], data=name.encode() + b"\0" + head, room=ABOUT.size)[1])["id"]   # noqa: E731
        self.assertEqual(ask("", png()), "png")
        self.assertEqual(ask("readme.md", b"# title"), "plain")
        self.assertEqual(ask("", b"GIF89a" + bytes(20)), "gif")

    def test_no_right_no_files(self) -> None:
        self.start(*formatbench.PICTURES, "plain", rights="")
        path = self.put("/evo/a.png", png()).encode()
        for link, code in ((self.registry, "FORMATS_OF_FILE"), (self.picture, "PICTURE_OPEN"), (self.text, "TEXT_OPEN")):
            with self.assertRaises(OsError) as caught:
                self.app.call(link, ABI[code], data=path, room=ABOUT.size)
            self.assertEqual(error(caught), "OS_E_DENIED", code)
        ret, _ = self.app.call(self.picture, ABI["PICTURE_DATA"], data=png())             # своё, из памяти, — можно и без права
        self.assertEqual(self.rows(ret)[0], (40, 30))

    def test_picture_from_memory(self) -> None:
        self.start(*formatbench.PICTURES)
        noise = Image.effect_noise((300, 200), 60).convert("RGB")                       # не сжимается: файл длиннее одного куска
        out = io.BytesIO()
        noise.save(out, "PNG")
        self.assertGreater(len(out.getvalue()), 40000)
        from_file = self.open_picture(self.put("/evo/шум.png", out.getvalue()), (150, 100))
        ret, _ = self.app.call(self.picture, ABI["PICTURE_DATA"], 150 | 100 << 16, 0, 0, data=out.getvalue())
        self.assertEqual(self.rows(ret), from_file)
        self.assertEqual(from_file[0], (150, 100))

    def test_module_on_another_disk(self) -> None:
        """Нового формата на диске ОС нет — его модуль положили на карту: его находят без перезапуска."""
        self.start("jpeg")
        path = self.put("/evo/a.png", png())
        with self.assertRaises(OsError) as caught:
            self.open_picture(path)
        self.assertEqual(error(caught), "OS_E_BAD_VALUE")
        self.files.files.update(formatbench.on_disk("png", volume="evo"))
        host.advance(3000)                                                              # на диски служба смотрит не чаще раза в две секунды
        self.assertEqual(self.open_picture(path)[0], (40, 30))
        self.assertEqual(sorted(self.all()), ["jpeg", "png"])

    def test_os_disk_goes_first(self) -> None:
        mine = {"format.txt": b"kind picture\nformat jpeg Not JPEG\nstarts 00 11\n"}
        self.start("jpeg")
        self.module("/evo/SYSTEM31/FORMATS/Fake.format", mine)
        host.advance(3000)
        self.assertEqual(self.all()["jpeg"]["name"], "JPEG")                            # что лежит в ОС, главнее того, что на картах

    def test_card_does_not_take_files_from_the_os(self) -> None:
        """Модуль с карты назвал примету длиннее, чем у модуля ОС. Файлы, которые ОС открывает сама, он не получит — только незнакомые ей."""
        self.start("png", "plain")
        self.module("/evo/SYSTEM31/FORMATS/Greedy.format", {"format.txt": b"kind picture\nformat greedy Greedy\nnames txt png new\ntrust name\n"
                                                                           b"starts 89 50 4E 47 0D 0A 1A 0A 00 00 00 0D 49 48 44 52\nor\nstarts 5A 5A\n"}, "greedy")
        host.advance(3000)
        self.assertIn("greedy", self.all())
        self.assertEqual((self.of_file("a.png", png()), self.of_file("a.bin", b"ZZ\0\0"), self.of_file("a.new", b"\0\1")), ("png", "greedy", "greedy"))

    def test_module_works_for_us_alone(self) -> None:
        """Модулю формата открыта одна работа, которую даёт эта служба. Просит в описании что-то ещё — не запустится."""
        self.start("png")
        for needs in (("codec.picture", "files"), ("files",)):
            self.module("/evo/SYSTEM31/FORMATS/Zed.format", ZZZ | {"program.elf": host.program_file(name="zzz", version="0.1.0", needs=needs)})
            host.advance(3000)
            with self.assertRaises(OsError) as caught:
                self.open_picture(self.put("/evo/a.zzz", b"ZZ" + bytes(20)))
            self.assertEqual(error(caught), "OS_E_DENIED")
            self.assertEqual(host.programs(), [])

    def test_bad_descriptions(self) -> None:
        self.start("png")
        for number, text in enumerate((b"format a A\nstarts 00\n", b"kind picture\nformat A a\n", b"kind picture\nformat a A\nstarts XX\n", b"kind smell\nformat a A\n",
                                       b"kind picture\nstarts 00\n", b"x" * 5000, b"",
                                       # Свои файлы модуль просит только в папках SYSTEM31 и не выше их.
                                       b"kind picture\nformat a A\nfile up SYSTEM31/../x/*\n", b"kind picture\nformat a A\nfile far MUSIC/*\n",
                                       b"kind picture\nformat a A\nfile deep SYSTEM31/BANKS/A/*\n")):
            self.module(f"/sys/SYSTEM31/FORMATS/Bad{number}.format", {"format.txt": text})
        self.module("/sys/SYSTEM31/FORMATS/Good.format", {"format.txt": b"# comment\n\nkind picture\nformat good Good one\nfuture line of a newer OS\nat 4 AA ?? BB\n"})
        self.put("/sys/SYSTEM31/FORMATS/readme.txt", b"not a module")
        host.advance(3000)
        found = self.all()
        self.assertEqual(sorted(found), ["good", "png"])
        self.assertEqual(found["good"]["name"], "Good one")
        self.assertEqual(self.of_file("a", b"\1\2\3\4\xAA\0\xBB"), "good")
        self.assertEqual(sum("no good format.txt" in line for line in host.journal()), 10)

    def test_no_folder_for_modules(self) -> None:
        """Папки SYSTEM31/FORMATS нет ни на одном диске — это особый отказ: по нему оболочка предлагает человеку её создать."""
        self.start(more={"/evo/a.png": png(), "/sys/wall.jpg": b"x"})
        for link, code in ((self.registry, "FORMATS_OF_FILE"), (self.picture, "PICTURE_OPEN"), (self.text, "TEXT_OPEN")):
            with self.assertRaises(OsError) as caught:
                self.app.call(link, ABI[code], data=b"/evo/a.png", room=ABOUT.size)
            self.assertEqual(error(caught), "OS_E_ABSENT", code)
        self.put("/evo/SYSTEM31/FORMATS/readme.txt", b"the folder is here, the modules are not")
        host.advance(3000)
        for link, code, refusal in ((self.registry, "FORMATS_OF_FILE", "OS_E_NOT_FOUND"), (self.picture, "PICTURE_OPEN", "OS_E_BAD_VALUE")):
            with self.assertRaises(OsError) as caught:
                self.app.call(link, ABI[code], data=b"/evo/a.png", room=ABOUT.size)
            self.assertEqual(error(caught), refusal, code)                              # папка есть — значит, просто нет такого формата

    # ---- Модуль формата и служба ----

    def play(self, data: bytes = b"ZZ rest of the file", timeout: int = 60000):
        """Попросить картинку формата zzz. Ответ — будущий результат вызова и модуль, который служба для него запустила."""
        path = self.put("/evo/a.zzz", data)
        asked = self.pool.submit(self.app.call, self.picture, ABI["PICTURE_OPEN"], 0, 0, 0, data=path.encode(), timeout=timeout)
        return asked, Player("zzz")

    def test_work_of_a_module(self) -> None:
        self.start(more={})
        self.module("/sys/SYSTEM31/FORMATS/Zed.format", ZZZ)
        data = b"ZZ" + bytes(range(256)) * 300
        asked, module = self.play(data)
        self.assertFalse(module.program.urgent)                                         # картинка подождёт: торопить процессор незачем
        job = module.next()
        self.assertEqual((job["size"], job["format"], job["name"], job["arg"]), (len(data), "zzz", "a.zzz", [0, 0, 0, 0]))
        self.assertEqual(module.do("READ", job["id"], 0, 0, room=16384)[1], data[:16384])
        self.assertEqual(module.do("READ", job["id"], 70000, 0, room=16384)[1], data[70000:86384])
        self.assertEqual(module.do("READ", job["id"], len(data), 0, room=100), ([0, 0, 0, 0], b""))
        module.do("PICTURE_HEAD", job["id"], 3 | 2 << 16, 30 | 20 << 16, 1)
        module.do("PICTURE_ROWS", job["id"], 1, data=b"22224444")                       # строки можно слать в любом порядке
        module.do("PICTURE_ROWS", job["id"], 0, data=b"11113333")
        self.assertFalse(asked.done())                                                  # пока модуль не сказал «готово», программа ждёт
        module.do("DONE", job["id"], 0)
        ret, _ = asked.result(5)
        self.assertEqual(ret[1:], [3 | 2 << 16, 30 | 20 << 16, 1])
        self.assertEqual(self.rows(ret), ((3, 2), b"1111333322224444"))

    def test_own_files(self) -> None:
        """Свои файлы модуля: рядом с ним и — по строке `file` описания — в системных папках любого диска."""
        lines = b"file bank SYSTEM31/BANKS/*.sf2\nfile one SYSTEM31/BANKS/one.bin\nfile none SYSTEM31/NOWHERE/*.sf2\n"
        self.start(more={"/evo/SYSTEM31/BANKS/A.SF2": b"evo", "/evo/SYSTEM31/BANKS/one.bin": b"1" * 70000, "/sys/SYSTEM31/BANKS/readme.txt": b"no", "/evo/MUSIC/song": b"private"})
        self.module("/sys/SYSTEM31/FORMATS/Zed.format", {"format.txt": ZZZ["format.txt"] + lines, "table.bin": b"near", "inner/x.bin": b"deeper"})
        asked, module = self.play()
        job = module.next()["id"]
        file = lambda name: module.do("FILE", job, data=name.encode())[0][:2]
        read = lambda number, at=0: module.do("READ", job, at, 0, number, room=100000)[1]
        self.assertEqual(file("bank"), [1, 3])                                          # на диске ОС такой папке нечего предложить — нашлось на другом
        self.assertEqual((read(1), read(1, 2), read(0)), (b"evo", b"o", b"ZZ rest of the file"))
        self.assertEqual((file("table.bin"), file("one"), file("bank")), ([2, 4], [3, 70000], [1, 3]))   # то же имя — тот же номер
        self.assertEqual((read(2), len(read(3, 69000))), (b"near", 1000))
        for name, code in (("none", "OS_E_NOT_FOUND"), ("nothing.bin", "OS_E_NOT_FOUND"),
                           ("", "OS_E_BAD_VALUE"), ("../Zed.format/table.bin", "OS_E_BAD_VALUE"), ("inner/x.bin", "OS_E_BAD_VALUE"), ("..", "OS_E_BAD_VALUE"), ("\xff", "OS_E_NOT_FOUND")):
            with self.assertRaises(OsError, msg=name) as caught:
                file(name)
            self.assertEqual(error(caught), code, name)
        for number in (4, 5, 0xFFFFFFFF):
            with self.assertRaises(OsError) as caught:
                read(number)
            self.assertEqual(error(caught), "OS_E_BAD_VALUE")
        self.put("/sys/SYSTEM31/BANKS/z.sf2", b"z")                                       # эта работа уже открыла свой банк и играет им до конца
        self.assertEqual((file("bank"), file("format.txt")[0]), ([1, 3], 4))
        with self.assertRaises(OsError) as caught:
            file("program.elf")
        self.assertEqual(error(caught), "OS_E_FULL")
        module.do("DONE", job, 0)
        with self.assertRaises(OsError):
            asked.result(5)
        self.pool.submit(self.app.call, self.picture, ABI["PICTURE_OPEN"], 0, 0, 0, data=b"/evo/a.zzz")
        job = module.next()["id"]
        self.assertEqual((file("bank"), read(1)), ([1, 1], b"z"))                       # диск ОС главнее карт
        module.do("DONE", job, 0)

    def test_file_beside(self) -> None:
        """Файл рядом с открытым: только с расширением из строки `beside` и только из той же папки. Как написано имя, неважно."""
        self.start(more={"/evo/Drums.KIT": b"boom", "/evo/secret.txt": b"no", "/evo/IN/deep.kit": b"no", "/usb/other.kit": b"no"})
        self.module("/sys/SYSTEM31/FORMATS/Zed.format", {"format.txt": ZZZ["format.txt"] + b"beside kit set\n"})
        asked, module = self.play()
        job = module.next()["id"]
        file = lambda name: module.do("FILE", job, data=name.encode())[0][:2]
        self.assertEqual((file("drums.kit"), module.do("READ", job, 1, 0, 1, room=100)[1]), ([1, 4], b"oom"))
        for name, code in (("none.kit", "OS_E_NOT_FOUND"), ("other.kit", "OS_E_NOT_FOUND"), ("deep.kit", "OS_E_NOT_FOUND"), ("secret.txt", "OS_E_NOT_FOUND"), ("a.zzz", "OS_E_NOT_FOUND"), (".kit", "OS_E_BAD_VALUE"),
                           ("IN/deep.kit", "OS_E_BAD_VALUE"), ("../usb/other.kit", "OS_E_BAD_VALUE")):
            with self.assertRaises(OsError, msg=name) as caught:
                file(name)
            self.assertEqual(error(caught), code, name)
        module.do("DONE", job, 0)
        with self.assertRaises(OsError):
            asked.result(5)

    def test_module_fell(self) -> None:
        """Модуль упал на файле — программа слышит «сбой модуля», а следующий файл открывается: модуль запустят снова."""
        self.start(more={})
        self.module("/sys/SYSTEM31/FORMATS/Zed.format", ZZZ)
        asked, module = self.play()
        module.next()
        module.program.end(code=11, reason=ABI["OS_EXIT_FAULT"])
        with self.assertRaises(OsError) as caught:
            asked.result(5)
        self.assertEqual(error(caught), "OS_E_BAD_MODULE")
        asked, again = self.play()
        self.assertNotEqual(again.program.number, module.program.number)
        job = again.next()
        again.do("PICTURE_HEAD", job["id"], 1 | 1 << 16, 0, 0)
        again.do("PICTURE_ROWS", job["id"], 0, data=b"abcd")
        again.do("DONE", job["id"], 0)
        self.assertEqual(self.rows(asked.result(5)[0]), ((1, 1), b"abcd"))

    def test_module_says_no(self) -> None:
        self.start(more={})
        self.module("/sys/SYSTEM31/FORMATS/Zed.format", ZZZ)
        for status, name in ((ABI["OS_E_TOO_BIG"], "OS_E_TOO_BIG"), (ABI["OS_E_BAD_VALUE"], "OS_E_BAD_VALUE"), (0, "OS_E_BAD_VALUE")):   # «готово» без картинки — тоже отказ
            asked, module = self.play()
            job = module.next()
            module.do("DONE", job["id"], status)
            with self.assertRaises(OsError) as caught:
                asked.result(5)
            self.assertEqual(error(caught), name)

    def test_module_lies(self) -> None:
        self.start(more={})
        self.module("/sys/SYSTEM31/FORMATS/Zed.format", ZZZ)
        asked, module = self.play()
        job = module.next()
        wrong = [("PICTURE_HEAD", (job["id"], 4096 | 4096 << 16, 0, 0), b"", "OS_E_TOO_BIG"), ("PICTURE_HEAD", (job["id"], 0, 0, 0), b"", "OS_E_TOO_BIG"),
                 ("PICTURE_ROWS", (job["id"], 0), b"1234", "OS_E_BAD_VALUE"), ("READ", (job["id"] + 1, 0, 0), b"", "OS_E_STOPPED"), ("TEXT_PUT", (job["id"],), b"text", "OS_E_NO_OPERATION")]
        for name, args, data, refusal in wrong:
            with self.assertRaises(OsError) as caught:
                module.do(name, *args, data=data, room=16)
            self.assertEqual(error(caught), refusal, name)
        module.do("PICTURE_HEAD", job["id"], 2 | 2 << 16, 0, 0)
        for first, data in ((2, b"1234"), (1, b"12345678"), (0, b"123"), (0xFFFFFFF0, b"1234")):   # мимо картинки и не целыми строками
            with self.assertRaises(OsError) as caught:
                module.do("PICTURE_ROWS", job["id"], first, data=data)
            self.assertEqual(error(caught), "OS_E_BAD_VALUE", (first, data))
        module.do("DONE", job["id"], ABI["OS_E_BAD_VALUE"])
        with self.assertRaises(OsError):
            asked.result(5)

    def test_only_its_own_modules(self) -> None:
        """Назваться модулем формата и получить чужие файлы не может никто: служба слушает только тех, кого запустила сама."""
        self.start("png")
        stranger = Client("png", host.PROGRAM)
        self.addCleanup(stranger.stop)
        with self.assertRaises(OsError) as caught:
            stranger.call(stranger.open("codec.picture"), ABI["CODEC_NEXT"], room=JOB.size)
        self.assertEqual(error(caught), "OS_E_DENIED")
        self.assertEqual(self.open_picture(self.put("/evo/a.png", png()))[0], (40, 30))   # а настоящему модулю это не мешает

    def test_program_left(self) -> None:
        self.start(more={})
        self.module("/sys/SYSTEM31/FORMATS/Zed.format", ZZZ)
        other = Client("other", host.PROGRAM, "files")
        asked = self.pool.submit(other.call, other.open("picture"), ABI["PICTURE_OPEN"], 0, 0, 0, data=self.put("/evo/a.zzz", b"ZZ").encode())
        module = Player("zzz")
        job = module.next()
        other.stop()                                                                    # программа ушла, не дождавшись
        with self.assertRaises(OsError):
            asked.result(5)
        with self.assertRaises(OsError) as caught:                                      # модулю говорят: работа больше не нужна
            for _ in range(200):
                module.do("READ", job["id"], 0, 0, room=10)
                time.sleep(0.01)
        self.assertEqual(error(caught), "OS_E_STOPPED")
        module.do("DONE", job["id"], ABI["OS_E_STOPPED"])
        asked, same = self.play()                                                       # тот же модуль берёт следующую работу
        self.assertEqual(same.program.number, module.program.number)
        self.assertEqual(module.next()["name"], "a.zzz")

    def test_idle_module_is_told_to_end(self) -> None:
        self.start(more={})
        self.module("/sys/SYSTEM31/FORMATS/Zed.format", ZZZ)
        asked, module = self.play()
        job = module.next()
        module.do("DONE", job["id"], ABI["OS_E_BAD_VALUE"])
        waiting = self.pool.submit(module.next)
        time.sleep(0.3)
        self.assertFalse(waiting.done())                                                # работы нет — ждёт
        host.advance(16000)
        with self.assertRaises(OsError) as caught:
            waiting.result(5)
        self.assertEqual(error(caught), "OS_E_STOPPED")                                 # «хватит»: память модуля вернётся ОС
        module.program.end()
        asked, again = self.play()                                                      # понадобился снова — запустили снова
        self.assertNotEqual(again.program.number, module.program.number)
        again.do("DONE", again.next()["id"], ABI["OS_E_BAD_VALUE"])

    def test_silent_module(self) -> None:
        """Модуль запустили, а он так и не пришёл за работой: его снимают, а программе отвечают, что модуль негоден."""
        self.start(more={})
        self.module("/sys/SYSTEM31/FORMATS/Zed.format", ZZZ)
        asked = self.pool.submit(self.app.call, self.picture, ABI["PICTURE_OPEN"], 0, 0, 0, data=self.put("/evo/a.zzz", b"ZZ").encode())
        while not host.programs():
            time.sleep(0.005)
        host.advance(11000)
        with self.assertRaises(OsError) as caught:
            asked.result(5)
        self.assertEqual(error(caught), "OS_E_BAD_MODULE")
        self.assertEqual(host.programs(), [])

    def test_too_long_work(self) -> None:
        self.start(more={})
        self.module("/sys/SYSTEM31/FORMATS/Zed.format", ZZZ)
        asked, module = self.play(timeout=600000)
        module.next()
        host.advance(121000)
        with self.assertRaises(OsError) as caught:
            asked.result(5)
        self.assertEqual(error(caught), "OS_E_TIMEOUT")
        self.assertEqual(host.programs(), [])                                           # задумавшийся модуль снят

    def test_nobody_waits_and_the_module_hangs(self) -> None:
        """Программа не дождалась и ушла, а модуль завис на её файле: его снимают, иначе к нему стояла бы вся очередь."""
        self.start(more={})
        self.module("/sys/SYSTEM31/FORMATS/Zed.format", ZZZ)
        asked, module = self.play(timeout=500)
        module.next()
        with self.assertRaises(OsError) as caught:
            asked.result(5)
        self.assertEqual(error(caught), "OS_E_TIMEOUT")                                 # это программа перестала ждать
        time.sleep(1.5)                                                                 # служба замечает это раз в секунду
        host.advance(11000)
        end = time.monotonic() + 5
        while host.programs():
            self.assertLess(time.monotonic(), end)
            time.sleep(0.01)
        asked, again = self.play()                                                      # следующую работу берёт новый запуск
        again.do("DONE", again.next()["id"], ABI["OS_E_BAD_VALUE"])

    def test_module_file_is_missing(self) -> None:
        self.start(more={})
        self.put("/sys/SYSTEM31/FORMATS/Zed.format/format.txt", ZZZ["format.txt"])          # описание есть, а программы нет
        with self.assertRaises(OsError) as caught:
            self.open_picture(self.put("/evo/a.zzz", b"ZZ"))
        self.assertEqual(error(caught), "OS_E_NOT_FOUND")

    # ---- Тексты ----

    def test_encodings(self) -> None:
        self.start("plain")
        for name, codec in (("UTF8", "utf-8"), ("CP1251", "cp1251"), ("CP866", "cp866"), ("KOI8R", "koi8_r")):
            with self.subTest(name):
                self.assertEqual(self.read_text(RUSSIAN.encode(codec)), (RUSSIAN, name, 0))
        self.assertEqual(self.read_text(b"\xEF\xBB\xBF" + RUSSIAN.encode()), (RUSSIAN, "UTF8", 0))   # метка UTF-8 — не текст
        self.assertEqual(self.read_text(b"plain ASCII"), ("plain ASCII", "UTF8", 0))
        self.assertEqual(self.read_text(b""), ("", "UTF8", 0))
        caps = "ОГЛАВЛЕНИЕ. ГЛАВА ПЕРВАЯ, В КОТОРОЙ НЕТ НИ ОДНОЙ СТРОЧНОЙ БУКВЫ"
        for name, codec in (("CP1251", "cp1251"), ("CP866", "cp866"), ("KOI8R", "koi8_r")):
            self.assertEqual(self.read_text(caps.encode(codec)), (caps, name, 0), name)

    def test_every_byte(self) -> None:
        """Все знаки трёх однобайтных кодировок — как в Python. Управляющие не берём: у них свои правила."""
        self.start("plain")
        raw = bytes(range(0x20, 0x100))
        for name, codec in (("CP1251", "cp1251"), ("CP866", "cp866"), ("KOI8R", "koi8_r")):
            self.assertEqual(self.read_text(raw, name)[:2], (raw.decode(codec, "replace"), name), name)
        self.assertEqual(self.read_text(RUSSIAN.encode("cp866"), "CP1251")[0], RUSSIAN.encode("cp866").decode("cp1251"))   # кодировку назвали — читаем в ней

    def test_line_ends_and_broken_letters(self) -> None:
        self.start("plain")
        self.assertEqual(self.read_text(b"a\r\nb\rc\nd\r\n\r\ne\0f")[0], "a\nb\nc\nd\n\ne\uFFFDf")
        long = ("Ёжик в тумане. " * 3000).encode()                                      # буквы по два байта: границы кусков режут их пополам
        self.assertEqual(self.read_text(b"x" + long), ("x" + long.decode(), "UTF8", 0))
        self.assertEqual(self.read_text("привет".encode() + b"\xFF" + "мир".encode() * 30, "UTF8")[0], "привет\uFFFD" + "мир" * 30)
        self.assertEqual(self.read_text("привет".encode()[:-1], "UTF8")[0], "приве\uFFFD")   # файл оборвался посреди буквы

    def test_limit(self) -> None:
        self.start("plain")
        whole = ("Строка текста. " * 20000).encode()
        text, _, more = self.read_text(whole, limit=100001)
        self.assertEqual((more, len(text.encode())), (1, 100000))                        # ровно по границе буквы
        self.assertTrue(whole.decode().startswith(text))
        self.assertEqual(self.read_text(b"short", limit=100)[2], 0)

    def test_text_refusals(self) -> None:
        self.start(*formatbench.PICTURES, "plain")
        for code, args, data, refusal in (("TEXT_OPEN", (0,), self.put("/evo/a.png", png()).encode(), "OS_E_BAD_VALUE"), ("TEXT_OPEN", (9,), b"/evo/a.png", "OS_E_BAD_VALUE"),
                                          ("TEXT_OPEN", (0,), b"/evo/none.txt", "OS_E_NOT_FOUND"), ("TEXT_READ", (77, 0), b"", "OS_E_BAD_VALUE"), ("TEXT_CLOSE", (77,), b"", "OS_E_BAD_VALUE"),
                                          (99, (), b"", "OS_E_NO_OPERATION")):
            with self.assertRaises(OsError) as caught:
                self.app.call(self.text, ABI.get(code, code), *args, data=data)
            self.assertEqual(error(caught), refusal, code)
        path = self.put("/evo/t.txt", b"text").encode()
        kept = [self.app.call(self.text, ABI["TEXT_OPEN"], data=path)[0][0] for _ in range(ABI["TEXT_SHELF"])]
        with self.assertRaises(OsError) as caught:                                      # полка готового не бесконечна
            self.app.call(self.text, ABI["TEXT_OPEN"], data=path)
        self.assertEqual(error(caught), "OS_E_FULL")
        self.app.call(self.text, ABI["TEXT_CLOSE"], kept[0])
        self.app.call(self.text, ABI["TEXT_OPEN"], data=path)


if __name__ == "__main__":
    unittest.main()
