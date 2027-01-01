"""Архивы в «Файлах»: заходим в архив, как в папку, распаковываем его целиком и по частям, упаковываем файлы в ZIP. Все службы настоящие, модули форматов тоже."""
import calendar
import io
import sys
import time
import unittest
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / name) for name in ("host", "archives")]

import host                                                                             # noqa: E402
import rars                                                                             # noqa: E402
from disks import RealDisks                                                             # noqa: E402
from host import ABI                                                                    # noqa: E402
from packs import FILES, LINES, NOISE, zipped                                           # noqa: E402
from test_shell import Desk                                                             # noqa: E402

CTRL, SHIFT, ALT = ABI["INPUT_CTRL"], ABI["INPUT_SHIFT"], ABI["INPUT_ALT"]
PACK = {"readme.txt": b"hello", "ELITE/game.bin": NOISE[:70_000], "ELITE/docs/how.txt": LINES[:50_000], "ELITE/docs/empty": b""}


def spoiled(files: dict = PACK, place: int = 200) -> bytes:
    data = bytearray(zipped(files, 0))
    data[place] ^= 1
    return bytes(data)


class ArchiveCase(unittest.TestCase):
    def start(self, tree: dict, two: bool = False, path: str = "/evo", extra: dict | None = None) -> Desk:
        self.d = Desk(settings={"explorer_two": "yes" if two else "no"}, disks={"evo": tree} | (extra or {}), real=lambda **trees: RealDisks(None, **trees),
                      extra=("archives", "explorer"), pictures=("zip", "rar", "plain"))
        self.addCleanup(self.d.stop)
        self.d.see("Диск ОС")
        self.show(path)
        return self.d

    def show(self, path: str) -> None:
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        client.call(client.open("app.files"), ABI["APP_OPEN"], data=path.encode(), timeout=8000)

    def wait(self, what, timeout: float = 12) -> None:
        end = time.monotonic() + timeout
        while not what():
            self.assertLess(time.monotonic(), end, self.d.tang.lines())
            time.sleep(0.01)

    def names(self, path: str) -> list:
        return sorted(self.d.disks.app.list(path))

    def tree(self, path: str) -> dict:
        return {name[len(path) + 1:]: data for name, data in self.d.disks.app.walk(path).items()}

    def whole(self, files: dict) -> dict:
        return {"/".join(name.split("/")[:depth]): None for name in files for depth in range(1, name.count("/") + 1)} | files

    def ask(self, name: str, item: str) -> None:
        self.d.click(name, button=2)
        self.d.click(item)


class UnpackTest(ArchiveCase):
    # ---- Как папка ----

    def test_walk(self) -> None:
        d = self.start({"GAMES.ZIP": zipped(PACK), "a.txt": b"1"})
        d.see("GAMES.ZIP", "a.txt")
        d.keyboard.type("gam")
        d.keyboard.press("\r")
        d.see("ELITE", "readme.txt", "5 Б", "Карта Evo", "GAMES.ZIP", hidden=["a.txt", "F7"])   # новую папку в архиве не создать
        d.keyboard.press("\r")
        d.see("docs", "game.bin", "68,4 КБ")
        d.click("docs")
        d.keyboard.press("\r")
        d.see("how.txt", "empty")
        d.click("how.txt", button=2)
        d.see("Копировать", "Распаковать в папку…", "Обновить", hidden=["Удалить", "Переименовать", "Вырезать", "Распаковать сюда", "Новая папка"])
        d.keyboard.press("esc")
        d.see(hidden=["Обновить"])
        d.keyboard.press("\b")
        d.see("game.bin")
        d.keyboard.press("\b")
        d.see("readme.txt")
        d.keyboard.press("\b")
        d.see("a.txt", hidden=["readme.txt"])
        d.keyboard.press("\r")                                                          # курсор остался на архиве
        d.see("readme.txt")
        d.keyboard.press("delete")                                                      # в архиве ничего не меняют
        d.keyboard.press("f2")
        d.keyboard.press("f7")
        d.see("readme.txt", hidden=["Удалить?", "Готово"])

    def test_desk_menu_says_nothing_about_other_files(self) -> None:
        d = self.start({"GAMES.ZIP": zipped(PACK), "a.txt": b"1"})
        d.click("GAMES.ZIP", button=2)
        d.see("Распаковать сюда", "Распаковать в папку…", "Alt+F9", "Открыть")
        d.keyboard.press("esc")
        d.see(hidden=["Обновить"])
        d.click("a.txt", button=2)
        d.see("Обновить", "Копировать", hidden=["Распаковать"])

    # ---- Распаковать ----

    def test_unpack_here(self) -> None:
        d = self.start({"GAMES.ZIP": zipped(PACK)})
        self.ask("GAMES.ZIP", "Распаковать сюда")
        d.see("Распаковать?", "GAMES.ZIP", "Куда: Карта Evo", "Да", "Нет")
        self.assertEqual(self.names("/evo"), ["GAMES.ZIP"])                             # пока не сказали «Да», на диске ничего нет
        d.keyboard.press("esc")
        d.see(hidden=["Распаковать?"])
        self.ask("GAMES.ZIP", "Распаковать сюда")
        d.see("Распаковать?")
        d.keyboard.press("\r")
        d.see("ELITE", "readme.txt", hidden=["Распаковываю", "Распаковать?"])
        self.assertEqual({name: data for name, data in self.tree("/evo").items() if name != "GAMES.ZIP"}, self.whole(PACK))
        self.assertEqual(d.disks.app.stat("/evo/ELITE/game.bin")[2], calendar.timegm((2026, 12, 30, 22, 10, 4)))   # время — из архива
        d.keyboard.press("delete")                                                      # архив уже никто не держит: курсор на нём
        d.see("Удалить?", "GAMES.ZIP")
        d.keyboard.press("left")                                                        # Enter сам по себе — «Нет»
        d.keyboard.press("\r")
        self.wait(lambda: self.names("/evo") == ["ELITE", "readme.txt"])

    def test_unpack_to_a_folder(self) -> None:
        d = self.start({"D": {"old.rar": rars.sample("rar5solid")}}, path="/evo/D")
        self.ask("old.rar", "Распаковать в папку…")
        d.see("Распаковать в папку", "old", "Куда: Карта Evo / D", "Готово", "Отмена")
        d.keyboard.press("end")                                                         # предложенное имя выделено, а мы его дополняем
        d.keyboard.type("?")
        d.keyboard.press("\r")
        d.see("Такого имени быть не может")
        d.keyboard.press("\b")
        d.see("Куда: Карта Evo / D")
        d.keyboard.type("er")
        d.keyboard.press("\r")
        d.see("older", hidden=["Распаковываю", "Готово"])
        self.assertEqual(self.names("/evo/D"), ["old.rar", "older"])
        self.assertEqual(self.tree("/evo/D/older"), self.whole(rars.FILES))
        d.keyboard.press("\r")                                                          # курсор — на новой папке
        d.see("a", hidden=["old.rar"])

    def test_unpack_from_inside(self) -> None:
        """Стоим в архиве, даже глубоко: «Распаковать в папку…» — об архиве целиком, и папка встаёт рядом с ним."""
        d = self.start({"D": {"x.zip": zipped(PACK)}}, path="/evo/D/x.zip/ELITE")
        d.see("game.bin")
        d.keyboard.press("f9", ALT)
        d.see("Распаковать в папку", "Куда: Карта Evo / D")
        d.keyboard.press("\r")
        self.wait(lambda: "x" in self.names("/evo/D"))
        d.see("game.bin", hidden=["Распаковываю", "Готово"])
        self.assertEqual(self.tree("/evo/D/x"), self.whole(PACK))

    def test_same_names(self) -> None:
        """Файлы, которые уже есть: заменить, оставить — или передумать. Считаем файлы, а не папки: папка просто пополнится."""
        old = {"readme.txt": b"mine", "ELITE": {"docs": {"how.txt": b"mine", "own.txt": b"own"}}}
        d = self.start({"a.zip": zipped(PACK), **old})
        mine = {"readme.txt": b"mine", "ELITE": None, "ELITE/docs": None, "ELITE/docs/how.txt": b"mine", "ELITE/docs/own.txt": b"own"}
        look = lambda: {name: data for name, data in self.tree("/evo").items() if name != "a.zip"}   # noqa: E731
        for answer, becomes in (("Отмена", mine), ("Оставить прежнее", self.whole(PACK) | mine), ("Заменить", self.whole(PACK) | {"ELITE/docs/own.txt": b"own"})):
            self.ask("a.zip", "Распаковать сюда")
            d.see("Распаковать?")
            d.keyboard.press("\r")
            d.see("Файлы уже существуют", "совпало имён файлов: " + ("4" if answer == "Заменить" else "2"))
            d.click(answer)
            d.see(hidden=["уже существуют", "Распаковываю"])
            self.wait(lambda: look() == becomes)

    def test_stop(self) -> None:
        d = self.start({"a.zip": zipped({"one": b"1", "big": NOISE * 60, "two": b"2"}, 0)})
        self.ask("a.zip", "Распаковать в папку…")
        d.see("Готово")
        d.keyboard.press("\r")
        d.see("Распаковываю", "big", "МБ из")
        d.keyboard.press("esc")
        d.see(hidden=["Распаковываю"])
        self.assertEqual(self.names("/evo/a"), ["one"])                                 # половины файла нет ни под каким именем

    def test_troubles(self) -> None:
        d = self.start({"bad.zip": spoiled(), "all.zip": spoiled({"x.bin": NOISE}), "torn.zip": zipped(PACK)[:300], "words.zip": b"PK\3\4" + bytes(400), "names.rar": rars.sample("rar5hidden"),
                        "files.rar": rars.sample("rar5locked"), "in.zip": zipped({"in2.zip": zipped(), "Hello.app/program.elf": b"media|Hello|65536"})})
        def unpack(name: str, *shown: str) -> None:
            self.ask(name, "Распаковать в папку…")
            d.see("Готово", "Отмена")
            d.keyboard.press("\r")
            title = "Сделано не всё" if "остальное распаковано" in " ".join(shown) else "Не получилось"
            d.see(title, *shown)
            d.keyboard.press("esc")
            d.see(hidden=[title])
        unpack("bad.zip", "Испорчено в архиве, остальное распаковано:", "game.bin")
        self.assertEqual(self.tree("/evo/bad"), {name: data for name, data in self.whole(PACK).items() if name != "ELITE/game.bin"})
        unpack("all.zip", "Архив испорчен", "x.bin")
        unpack("words.zip", "Архив испорчен", "words.zip")
        unpack("names.rar", "Архив закрыт паролем", "names.rar")
        unpack("files.rar", "Архив закрыт паролем")
        self.assertNotIn("words", self.names("/evo"))
        for name, words in (("words.zip", "Архив испорчен"), ("names.rar", "Архив закрыт паролем")):
            self.show(f"/evo/{name}")
            d.see("Не получилось", words, name)
            d.keyboard.press("esc")
            d.see("bad.zip", hidden=["Не получилось"])                                  # остались, где были
        self.show("/evo/in.zip")
        d.see("in2.zip", "Hello")
        d.click("in2.zip")
        d.keyboard.press("\r")
        d.see("Этот архив лежит в другом. Сначала распакуйте его")
        d.keyboard.press("esc")
        d.see(hidden=["Не получилось"])
        d.click("Hello")
        d.keyboard.press("\r")
        d.see("Программа лежит в архиве. Сначала распакуйте её:")

    def test_no_room(self) -> None:
        """Место на диске кончилось: говорим об этом, а половины файла нигде нет."""
        d = self.start({"a.zip": zipped({"one": b"1", "zeros": bytes(60_000_000)})})
        self.ask("a.zip", "Распаковать в папку…")
        d.see("Готово")
        d.keyboard.press("\r")
        d.see("На диске не хватает места", "zeros", timeout=60)
        self.assertEqual(self.names("/evo/a"), ["one"])

    # ---- Из архива — по частям ----

    def test_copy_with_the_clipboard(self) -> None:
        d = self.start({"a.zip": zipped(PACK), "D": {}}, path="/evo/a.zip")
        d.click("ELITE")
        d.keyboard.press("c", CTRL)
        self.show("/evo/D")
        d.see("Здесь пусто")
        d.keyboard.press("v", CTRL)
        d.see("Копировать?", "ELITE", "Куда: Карта Evo / D")
        d.keyboard.press("\r")
        d.see("ELITE", hidden=["Копировать?", "Копирую"])
        self.assertEqual(self.tree("/evo/D"), {name: data for name, data in self.whole(PACK).items() if name.startswith("ELITE")})
        d.keyboard.press("v", CTRL)                                                     # ещё раз: совпадают уже файлы
        d.see("Копировать?")
        d.keyboard.press("\r")
        d.see("Файлы уже существуют")
        d.click("Заменить")
        d.see(hidden=["уже существуют", "Копирую"])

    def test_two_panels(self) -> None:
        """Коммандер: отметили в архиве и F5. Непрерывный RAR берём в его порядке, сколько бы и как бы ни отметили."""
        d = self.start({"a.rar": rars.sample("rar5solid"), "D": {}}, two=True, path="/evo/D")
        d.see("Здесь пусто", "F7 новая папка")
        d.keyboard.press("\t")
        d.see("другая панель", hidden=["F7 новая папка"])                                # теперь мы в левой, а она стоит на дисках
        self.show("/evo/a.rar")
        d.see("readme.txt", "Здесь пусто")
        d.keyboard.press("a", CTRL)
        d.see("отмечено")
        d.keyboard.press("f6")                                                          # переместить из архива нельзя, и клавиша молчит
        d.keyboard.press("f5")
        d.see("Копировать?", "Куда: Карта Evo / D")
        d.keyboard.press("\r")
        d.see(hidden=["Копировать?", "Копирую"])
        self.wait(lambda: self.tree("/evo/D") == self.whole(rars.FILES))

    def test_open_from_the_archive(self) -> None:
        """Файл из архива открывается, как с диска: игру Evo отдают Evo, картинку — просмотру."""
        d = self.start({"a.zip": zipped({"Elite.spg": b"e" * 5000}), "book.docx": zipped({"word/document.xml": b"<x/>"})})
        self.show("/evo/a.zip")
        d.see("Elite.spg")
        d.keyboard.press("\r")
        d.see("Elite", "Запустить")
        d.keyboard.press("esc")
        self.show("/evo")
        d.click("book.docx")
        d.keyboard.press("\r")
        d.see("Нет программы", "book.docx")                                             # документ — не папка, хотя внутри и ZIP


class PackTest(ArchiveCase):
    """«Упаковать в ZIP…». Готовый архив читает zipfile из Python: он сверяет и суммы, и оглавление."""

    def zip(self, path: str) -> dict:
        """Что в архиве: имя → байты, папка → None."""
        with zipfile.ZipFile(io.BytesIO(self.d.disks.app.get(path))) as pack:
            self.assertIsNone(pack.testzip())
            self.infos = {info.filename: info for info in pack.infolist()}
            self.assertEqual(len(self.infos), len(pack.infolist()))
            return {name.rstrip("/"): None if name.endswith("/") else pack.read(name) for name in self.infos}

    def test_pack_a_folder(self) -> None:
        inner = {"readme.txt": b"hello", "Письма": {"Привет.txt": LINES, "пусто.txt": b""}, "noise.bin": NOISE, "Пустая": {}}
        d = self.start({"Фото": inner, "a.txt": b"1"})
        self.ask("Фото", "Упаковать в ZIP…")
        d.see("Упаковать в ZIP", "Фото", "Куда: Карта Evo", "Готово", "Отмена")
        self.assertEqual(self.names("/evo"), ["a.txt", "Фото"])
        d.keyboard.press("\r")
        d.see("Фото.zip", hidden=["Упаковываю", "Готово"])
        want = {"Фото": None, "Фото/readme.txt": b"hello", "Фото/Письма": None, "Фото/Письма/Привет.txt": LINES, "Фото/Письма/пусто.txt": b"", "Фото/noise.bin": NOISE, "Фото/Пустая": None}
        self.assertEqual(self.zip("/evo/Фото.zip"), want)
        self.assertLess(self.infos["Фото/Письма/Привет.txt"].compress_size, len(LINES) // 2)
        self.assertEqual(self.infos["Фото/readme.txt"].date_time, (2026, 10, 5, 12, 34, 56))
        d.keyboard.press("\r")                                                          # курсор — на новом архиве, и он открывается, как папка
        d.see("Фото", "всего: 1", hidden=["a.txt"])
        d.keyboard.press("\r")
        d.see("Письма", "readme.txt", "Пустая")

    def test_pack_marked(self) -> None:
        """Несколько файлов: имя — по папке. Своё имя: «.zip» можно и не писать. Занятое не даём."""
        d = self.start({"D": {"a.txt": b"one", "b.bin": NOISE[:50], "x.zip": zipped()}}, path="/evo/D")
        d.see("a.txt")
        d.keyboard.press("a", CTRL)
        d.see("отмечено: 3")
        d.keyboard.press("f5", ALT)
        d.see("Упаковать в ZIP", "Куда: Карта Evo / D", "Готово")
        d.keyboard.press("\b")
        d.keyboard.type("x")
        d.keyboard.press("\r")
        d.see("Файл или папка с таким именем уже существует")
        d.keyboard.type("y.ZIP")
        d.see(hidden=["Файл или папка с таким именем уже существует"])
        d.keyboard.press("\r")
        d.see("xy.ZIP", hidden=["Упаковываю", "Готово"])
        self.assertEqual(self.zip("/evo/D/xy.ZIP"), {"a.txt": b"one", "b.bin": NOISE[:50], "x.zip": zipped()})
        self.assertEqual(self.names("/evo/D"), ["a.txt", "b.bin", "x.zip", "xy.ZIP"])

    def test_pack_one_file(self) -> None:
        d = self.start({"a.txt": LINES, "a.zip": zipped()})
        d.click("a.zip", button=2)
        d.see("Обновить", hidden=["Упаковать"])                                         # архив в архив не кладём
        d.keyboard.press("esc")
        d.see(hidden=["Обновить"])
        self.ask("a.txt", "Упаковать в ZIP…")
        d.see("a (2)", "Готово")                                                        # a.zip уже есть
        d.keyboard.press("\r")
        d.see("a (2).zip", hidden=["Упаковываю", "Готово"])
        self.assertEqual(self.zip("/evo/a (2).zip"), {"a.txt": LINES})

    def test_pack_links(self) -> None:
        """Ссылка на файл кладёт в архив сам файл; папка, которая ведёт в саму себя, не зацикливает; ссылка в никуда не мешает."""
        d = self.start({"D": {"in": {}}, "far.txt": b"far"})
        app = d.disks.app
        app.link("/evo/D/in/far.txt", "/evo/far.txt")
        app.link("/evo/D/in/up", "/evo/D")
        app.link("/evo/D/in/gone", "/evo/nothing")
        self.show("/evo")
        self.ask("D", "Упаковать в ZIP…")
        d.see("Готово")
        d.keyboard.press("\r")
        d.see("D.zip", hidden=["Упаковываю", "Готово"])
        self.assertEqual(self.zip("/evo/D.zip"), {"D": None, "D/in": None, "D/in/far.txt": b"far"})

    def test_pack_stops(self) -> None:
        d = self.start({"D": {f"{n}.bin": NOISE * 8 for n in range(6)}})
        self.ask("D", "Упаковать в ZIP…")
        d.see("Готово")
        d.keyboard.press("\r")
        d.see("Упаковываю", ".bin", "МБ из")
        d.keyboard.press("esc")
        d.see(hidden=["Упаковываю"])
        self.assertEqual(self.names("/evo"), ["D"])

    def test_pack_no_room(self) -> None:
        d = self.start({"a.bin": NOISE * 60, "b.bin": NOISE * 15})
        d.see("a.bin")
        d.keyboard.press("a", CTRL)
        d.keyboard.press("f5", ALT)
        d.see("Готово")
        d.keyboard.press("\r")
        d.see("На диске не хватает места", timeout=60)
        self.assertEqual(self.names("/evo"), ["a.bin", "b.bin"])


if __name__ == "__main__":
    unittest.main()
