"""«Файлы»: программа explorer, настоящие службы files, screen и shell; диски — в памяти ПК."""
import re
import time
import unittest

from test_shell import Desk
from disks import Disk, RealDisks, images
from host import ABI, OsError

TREE = {"GAMES": {"Elite.spg": b"e" * 5000, "Rtype.spg": b"r" * 1500}, "MUSIC": {}, "Письмо.txt": "привет".encode(), "Море.jpg": b"x" * 2_500_000, "a.bin": b"123"}
CTRL, SHIFT = ABI["INPUT_CTRL"], ABI["INPUT_SHIFT"]
LOCATION = "Открыть расположение файла"


class ExplorerTest(unittest.TestCase):
    def setUp(self) -> None:
        # Вместе запускаются сценарии с настоящими и подменными службами.
        # У нового рабочего стола не должно быть портов от предыдущего.
        import host
        host.forget()

    def start(self, path: str = "/evo", tree: dict | None = None, flags: int | None = None, two: bool = False, extra: dict | None = None, boot: int = 0) -> Desk:
        real = lambda **trees: RealDisks(flags, **trees)                                # noqa: E731
        self.d = Desk(settings={"explorer_two": "yes" if two else "no"}, disks={"evo": TREE if tree is None else tree} | (extra or {}), real=real, extra=("explorer",),
                      boot=boot)
        self.addCleanup(self.d.stop)
        self.d.see("Диск ОС")
        self.explorer = self.d.parts[-1]
        self.show(path)
        return self.d

    def show(self, path: str, code: str = "APP_OPEN") -> None:
        import host
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        client.call(client.open("app.files"), ABI[code], data=path.encode())

    def wait(self, what, timeout: float = 8) -> None:
        end = time.monotonic() + timeout
        while not what():
            self.assertLess(time.monotonic(), end, self.d.tang.lines())
            time.sleep(0.01)

    def disk(self, path: str = "/evo") -> dict:
        return self.d.disks.app.walk(path)

    def runs(self) -> bool:
        """Программа ещё работает: у закончившейся не остаётся ни одного потока."""
        import host
        return host.host().host_threads(self.explorer.pointer) > 0

    def names(self, path: str) -> list:
        return sorted(self.d.disks.app.list(path))

    def keys(self, row: str, keys: str) -> bool:
        """Подписан ли пункт меню row клавишами keys: они стоят в той же строке справа."""
        at = self.d.tang.where(row)
        return bool(at) and any(x > at[0] and abs(y - at[1]) < 12 for x, y in self.d.places(keys))

    def above(self, title: str, row: str) -> bool:
        """Стоит ли надпись title прямо над строкой меню row — так выглядят заголовок меню и заголовок раздела."""
        at = self.d.tang.where(row)
        return bool(at) and any(abs(x - at[0]) < 40 and 0 < at[1] - y < 70 for x, y in self.d.places(title))

    def test_busy_disk(self) -> None:
        """Папку запросили сразу у «Файлов». Здесь отказ приходит на FILES_LIST, без открытия значка оболочкой."""
        from fakes_shell import BusyDisks
        self.d = Desk(disks={"evo": {}, "evo_nemo1": {}}, real=BusyDisks, extra=("explorer",))
        self.addCleanup(self.d.stop)
        self.d.see("Master")
        self.show("/evo-nemo1")
        self.d.reads("Диск /evo-nemo1 занят.")
        self.d.see("Процесс console (PID 8)", "Проверка поверхности, 12%", hidden=["Файл сейчас занят", "OS_E_BUSY"])
        self.assertEqual(self.d.disks.asked, [(b"/evo-nemo1", 0)])

    def test_look(self) -> None:
        d = self.start()
        lines = d.see("GAMES", "Письмо.txt", "2,4 МБ", "3 Б", "12 Б", "всего: 5", "Backspace", "F7", "свободно")
        self.assertNotIn("Tab", lines)                                                  # второй панели нет — нет и подсказки о ней
        order = [d.at(name)[1] for name in ("GAMES", "MUSIC", "a.bin", "Море.jpg", "Письмо.txt")]
        self.assertEqual(order, sorted(order))
        self.d.keyboard.press("esc")
        self.assertTrue(self.runs())

    def test_programs_have_their_own_icons(self) -> None:
        """Значок программы OS31 — по её паспорту. Без него в «Файлах» у всех был бы один и тот же, а на столе — свой."""
        from fakes_shell import app
        d = self.start(tree={"Радио.app": app("media"), "Папка": {}, "note.txt": b"1"})
        d.see("Радио", "Папка")
        self.wait(lambda: len([path for _, path in d.programs.shown if path == "/evo/Радио.app"]) == 1)

    def test_margins(self) -> None:
        """Строка отстоит от краёв листа поровну слева и справа — и с полосой прокрутки, и без неё; то же и в каждой из двух панелей."""
        many = {f"Файл {n:02}.txt": b"1" for n in range(40)}
        d = self.start(tree=TREE | {"Много": many})
        d.see("GAMES")

        def even(sheets: int) -> None:
            boxes = d.tang.boxes(1120, 600)
            rows, all = [box for box in boxes if box[3] - box[1] == 28 and box[2] - box[0] > 300], [box for box in boxes if box[3] - box[1] > 480 and box[2] - box[0] > 300]
            seen = {min((sheet for sheet in all if sheet[0] < row[0] and row[2] < sheet[2]), key=lambda sheet: sheet[2] - sheet[0]) + row for row in rows}
            self.assertGreaterEqual(len({both[:4] for both in seen}), sheets)
            self.assertEqual({(both[4] - both[0], both[2] - both[6]) for both in seen}, {(10, 10)})

        even(1)
        self.show("/evo/Много")
        d.see("Файл 07.txt")
        even(1)
        d.settings.put("explorer.two", "yes")
        d.see("Tab")
        even(3)                                                                         # лист одной панели и два — двух

    def test_hidden_files(self) -> None:
        d = self.start(tree=TREE | {".profile": b"1", ".trash": {}})
        d.see("GAMES", "всего: 5", hidden=[".profile"])
        d.settings.put("explorer.hidden", "yes")                                        # окно открыто — видно сразу
        d.see(".profile", ".trash", "всего: 7")
        d.settings.put("explorer.two", "yes")                                           # и вторая панель — тоже
        d.see("Tab")
        d.settings.put("explorer.hidden", "no")
        d.see("всего: 5", hidden=[".profile"])

    def test_walk_with_keys(self) -> None:
        d = self.start()
        d.see("GAMES")
        d.keyboard.press("\r")                                                          # курсор — на первой папке
        d.see("Elite.spg", "4,9 КБ", hidden=["Письмо.txt"])
        d.keyboard.press("\b")
        d.see("Письмо.txt", hidden=["Elite.spg"])
        d.keyboard.press("\b")
        d.see("Диски", hidden=["Письмо.txt"])
        d.keyboard.press("\b")                                                          # выше дисков ничего нет
        d.keyboard.press("\r")                                                          # курсор остался на том, из чего вышли
        d.see("Письмо.txt")
        d.keyboard.press("П", ABI["INPUT_SHIFT"])                                       # первые буквы имени, большие и маленькие
        d.keyboard.press("shift")                                                       # Shift между буквами набранного не сбрасывает
        d.keyboard.type("ис")
        d.see("Пис…")
        d.keyboard.press("\r")
        d.see("Нет программы")                                                          # текст открывать ещё нечем — говорит оболочка

    def test_walk_with_mouse(self) -> None:
        d = self.start()
        x, y = d.at("GAMES")
        d.hand.click(x, y)
        d.hand.click(x, y)
        d.see("Elite.spg", hidden=["Письмо.txt"])
        x, y = d.at("Elite.spg")
        d.click("Имя")                                                                  # второе нажатие на тот же столбик — наоборот
        self.wait(lambda: d.tang.where("Elite.spg")[1] > d.tang.where("Rtype.spg")[1])
        d.click("Размер")                                                               # сначала большие
        self.wait(lambda: d.tang.where("Elite.spg")[1] < d.tang.where("Rtype.spg")[1])

    def test_new_folder_and_name(self) -> None:
        d = self.start(tree={"a.bin": b"1"})
        d.see("a.bin")
        d.keyboard.press("f7")
        d.see("Готово", "Отмена")
        for _ in "Новая папка":
            d.keyboard.press("\b")
        d.keyboard.type("Песни")
        d.keyboard.press("\r")
        self.wait(lambda: "Песни" in self.names("/evo"))
        d.see("Песни", hidden=["Готово"])
        marks = d.tang.lines().count("EN")
        d.keyboard.press("f2")                                                          # курсор уже на новой папке
        d.see("Новое имя")
        self.wait(lambda: d.tang.lines().count("EN") == marks + 1)                      # в окне с набором — язык ввода
        d.keyboard.speak(1)
        self.wait(lambda: d.tang.lines().count("EN") == 0 and "RU" in d.tang.lines())   # сменили — видно сразу
        d.keyboard.speak(0)
        self.wait(lambda: d.tang.lines().count("EN") == marks + 1)
        d.keyboard.press("home")
        d.keyboard.type("1 ")
        d.keyboard.press("\r")
        self.wait(lambda: "1 Песни" in self.names("/evo"))
        d.see("1 Песни", hidden=["Готово"])
        d.keyboard.press("f2")
        d.see("Новое имя")
        for _ in "1 Песни":
            d.keyboard.press("\b")
        d.keyboard.type("a.bin")                                                        # имя занято: служба заменила бы файл молча
        d.keyboard.press("\r")
        d.see("Файл или папка с таким именем уже существует")
        self.assertEqual(self.disk(), {"/evo/1 Песни": None, "/evo/a.bin": b"1"})

    def test_bad_names(self) -> None:
        d = self.start(tree={})
        d.see("Здесь пусто")
        d.keyboard.press("f7")
        d.see("Готово")
        d.keyboard.type("?")
        d.keyboard.press("\r")
        d.see("Такого имени быть не может")
        d.keyboard.press("esc")
        d.see(hidden=["Готово"])
        self.assertEqual(self.names("/evo"), [])

    def test_delete(self) -> None:
        d = self.start()
        d.see("GAMES")
        d.keyboard.press("delete")
        d.see("Удалить?", "Вернуть будет нельзя", "Да", "Нет")
        d.keyboard.press("esc")
        d.see(hidden=["Удалить?"])
        self.assertIn("GAMES", self.names("/evo"))
        d.keyboard.press(" ")                                                           # пробел отмечает и идёт ниже
        d.keyboard.press("down")
        d.keyboard.press(" ")
        d.see("отмечено: 2")
        d.keyboard.press("delete")
        d.see("Удалить?")
        d.keyboard.press("\r")                                                          # Enter по привычке ничего не удаляет: выбрано «Нет»
        d.see("отмечено: 2", hidden=["Удалить?"])
        d.keyboard.press("delete")
        d.see("Удалить?")
        d.keyboard.press("\t")                                                          # Tab ходит по кнопкам: «Да», снова «Нет»…
        d.keyboard.press("\t")
        d.keyboard.press("\r")
        d.see("отмечено: 2", hidden=["Удалить?"])
        self.assertIn("GAMES", self.names("/evo"))
        d.keyboard.press("delete")                                                      # …а прошлый выбор новому вопросу не достаётся
        d.see("Удалить?")
        d.keyboard.press("left")
        d.keyboard.press("\r")
        self.wait(lambda: self.names("/evo") == ["MUSIC", "Море.jpg", "Письмо.txt"])
        d.see("всего: 3", hidden=["GAMES", "Удаляю"])

    def test_enter_does_not_replace(self) -> None:
        """Файл уже существует: Enter по привычке оставляет прежний, заменить нужно выбрать самому."""
        d = self.start(tree={"Новое": {"x.txt": b"new"}, "Старое": {"x.txt": b"old"}}, path="/evo/Новое")
        d.see("x.txt")
        for keys, wanted in (("", b"old"), ("left", b"new")):
            self.show("/evo/Новое")
            d.see("Новое", "x.txt")
            d.keyboard.press("c", CTRL)
            d.see("Ctrl+V")
            self.show("/evo/Старое")
            d.see("Старое", "x.txt")
            d.keyboard.press("v", CTRL)
            d.see("Копировать?")
            d.keyboard.press("\r")
            d.see("Файл уже существует", "x.txt", hidden=["совпало имён"])               # имя одно — его и называем
            if keys:
                d.keyboard.press(keys)
            d.keyboard.press("\r")
            d.see("всего: 1", hidden=["уже существует", "Копирую"])
            self.assertEqual(self.disk("/evo/Старое"), {"/evo/Старое/x.txt": wanted})

    def test_what_exists(self) -> None:
        """Вопрос называет то, что совпало: файл, папка, файлы, папки или и то и другое."""
        tree = {"A": {"1": b"1"}, "B": {"2": b"2"}, "x.txt": b"x", "y.txt": b"y"}
        d = self.start(tree={"Новое": tree, "Старое": tree}, path="/evo/Новое")
        for down, marks, words in ((0, 1, ("Папка уже существует", "A")), (0, 2, ("Папки уже существуют", "совпало имён в этой папке: 2")),
                                   (2, 1, ("Файл уже существует", "x.txt")), (2, 2, ("Файлы уже существуют", "совпало имён в этой папке: 2")),
                                   (1, 2, ("Файлы и папки уже существуют", "совпало имён в этой папке: 2"))):
            with self.subTest(words=words):
                self.show("/evo/Новое")
                d.see("Новое", "y.txt")
                d.keyboard.press("home")
                for _ in range(down):
                    d.keyboard.press("down")
                for _ in range(marks):
                    d.keyboard.press("insert")
                d.see(f"отмечено: {marks}")
                d.keyboard.press("c", CTRL)
                d.see("Ctrl+V")
                d.keyboard.press("esc")
                self.show("/evo/Старое")
                d.see("Старое", "y.txt", hidden=["отмечено"])
                d.keyboard.press("v", CTRL)
                d.see("Копировать?")
                d.keyboard.press("\r")
                d.see(*words)
                d.keyboard.press("esc")
                d.see(hidden=["уже существу"])

    def test_closed_while_copying(self) -> None:
        """Окно закрыли посреди копирования: половины файла на диске не остаётся, прежнее цело."""
        d = self.start(path="/evo")
        d.see("Море.jpg")
        for _ in range(3):
            d.keyboard.press("down")
        d.keyboard.press("c", CTRL)
        d.see("Ctrl+V")
        self.show("/evo/MUSIC")
        d.see("Здесь пусто")
        d.disks.disks["evo"][0].set(delay_ms=4)
        d.keyboard.press("v", CTRL)
        d.see("Копировать?")
        d.keyboard.press("\r")
        d.see("Копирую", "из 2,4 МБ")
        self.wait(lambda: any(name.endswith(".part") for name in self.names("/evo/MUSIC")))
        d.keyboard.press("f4", ABI["INPUT_ALT"])
        d.see(hidden=["Копирую", "Здесь пусто"])
        self.wait(lambda: not self.runs())
        d.disks.disks["evo"][0].set(delay_ms=0)
        self.assertEqual(self.disk("/evo/MUSIC"), {})
        self.assertEqual(self.disk()["/evo/Море.jpg"], b"x" * 2_500_000)

    def test_shown_in_its_folder(self) -> None:
        """«Показать в «Файлах»»: открыта папка, где лежит файл, и стоят на нём."""
        d = self.start(path="/evo/MUSIC")
        d.see("Здесь пусто")
        self.show("/evo/Письмо.txt", "APP_SHOW")
        d.see("Письмо.txt", "GAMES")
        d.keyboard.press("delete")
        d.see("Удалить?")
        d.keyboard.press("left")
        d.keyboard.press("\r")
        self.wait(lambda: "Письмо.txt" not in self.names("/evo"))
        self.assertEqual(self.names("/evo"), ["GAMES", "MUSIC", "a.bin", "Море.jpg"])

    def test_clipboard(self) -> None:
        d = self.start()
        d.see("GAMES")
        d.keyboard.press("c", CTRL)
        d.see("Ctrl+V")
        d.keyboard.press("down")
        d.keyboard.press("\r")
        d.see("Здесь пусто")
        d.keyboard.press("v", CTRL)
        d.see("Копировать?", "GAMES", "Куда: Карта Evo / MUSIC", "Да", "Нет")     # сначала вопрос: что и куда
        d.keyboard.press("esc")                                                         # «Нет» — на диске ничего не изменилось
        d.see("Здесь пусто", hidden=["Копировать?"])
        self.assertEqual(self.names("/evo/MUSIC"), [])
        d.keyboard.press("v", CTRL)
        d.see("Копировать?")
        d.keyboard.press("\r")                                                          # Enter — «Да»
        d.see("GAMES", "всего: 1", hidden=["Копирую", "Здесь пусто", "Копировать?"])
        self.assertEqual(self.disk("/evo/MUSIC/GAMES"), {"/evo/MUSIC/GAMES/Elite.spg": b"e" * 5000, "/evo/MUSIC/GAMES/Rtype.spg": b"r" * 1500})
        d.keyboard.press("v", CTRL)                                                     # второй раз: папка уже существует
        d.see("Копировать?")
        d.click("Да")
        d.see("Папка уже существует", "GAMES")
        d.click("Оставить прежнее")
        d.see("всего: 1", hidden=["уже существует", "Копирую"])
        d.keyboard.press("\b")
        d.see("Письмо.txt")
        d.keyboard.press("v", CTRL)                                                     # в ту же папку — рядом, под новым именем
        d.see("Копировать?")
        d.keyboard.press("\r")
        d.see("GAMES (2)")
        self.assertEqual(len(self.disk("/evo/GAMES (2)")), 2)
        self.assertFalse([name for name in self.disk() if name.endswith(".part")])

    def test_progress_in_words(self) -> None:
        """Пока файл копируется, видно не только полоску, но и сколько сделано: проценты и объём."""
        d = self.start()
        d.see("GAMES")
        for _ in range(3):                                                              # GAMES, MUSIC, a.bin, Море.jpg
            d.keyboard.press("down")
        d.keyboard.press("c", CTRL)
        d.see("Ctrl+V")
        d.keyboard.press("up")
        d.keyboard.press("up")
        d.keyboard.press("\r")
        d.see("Здесь пусто")
        d.disks.disks["evo"][0].set(delay_ms=4)                                         # диск медленный: копирование успеть увидеть
        d.keyboard.press("v", CTRL)
        d.see("Копировать?")
        d.keyboard.press("\r")
        lines = " ".join(d.see("Копирую", "Море.jpg", "из 2,4 МБ"))
        self.assertRegex(lines, r"\d+ % · \d+(,\d)? (Б|КБ|МБ) из 2,4 МБ")
        d.disks.disks["evo"][0].set(delay_ms=0)
        d.see("Море.jpg", "всего: 1", hidden=["Копирую"])
        self.assertEqual(self.disk("/evo/MUSIC"), {"/evo/MUSIC/Море.jpg": b"x" * 2_500_000})

    def test_evo_disks(self) -> None:
        d = self.start(boot=ABI["EVO_NEMO_SLAVE"])
        lines = " ".join(d.see("Nemo HDD Slave", "GAMES"))
        self.assertGreaterEqual(lines.count("Nemo HDD Slave"), 2, lines)                # и в списке дисков, и в пути

    def test_into_itself(self) -> None:
        d = self.start()
        d.see("GAMES")
        d.keyboard.press("x", CTRL)
        d.keyboard.press("\r")
        d.see("Elite.spg")
        d.keyboard.press("v", CTRL)
        d.see("Переместить?", "Куда: Карта Evo / GAMES")
        d.keyboard.press("\r")
        d.see("Папку нельзя положить в неё саму")
        self.assertEqual(self.names("/evo/GAMES"), ["Elite.spg", "Rtype.spg"])

    def test_offered_name_is_chosen(self) -> None:
        """Имя, которое предлагаем сами, выделено: своё набирают сразу. У файла выделено всё, кроме хвоста. Курсор ставят и мышью."""
        d = self.start(tree={"a.bin": b"1"})
        d.see("a.bin")
        d.keyboard.press("f7")
        d.see("Готово", "Новая папка", "Tab", "выбрать кнопку", hidden=["Del", "удалить"])  # внизу — клавиши вопроса, а не панели под ним
        d.keyboard.type("Песни")
        d.keyboard.press("\r")
        d.see("Песни", "Del", hidden=["Готово", "выбрать кнопку"])
        d.keyboard.type("a.")
        d.keyboard.press("f2")
        d.see("Новое имя")
        d.keyboard.type("b")
        d.keyboard.press("\r")
        d.see("b.bin", hidden=["a.bin", "Готово"])
        d.keyboard.press("f2")
        d.see("Новое имя")
        d.keyboard.press("a", CTRL)
        d.keyboard.type("море.bin")
        d.see("море.bin")
        x, y = max(d.places("море.bin"), key=lambda place: place[1])
        d.hand.click(x + 1, y - 4)                                                      # у левого края первой буквы: курсор — перед ней
        d.keyboard.type("1 ")
        d.keyboard.press("right", ABI["INPUT_SHIFT"])
        d.keyboard.type("М")
        d.keyboard.press("\r")
        d.see("1 Море.bin", hidden=["Готово"])
        self.assertEqual(self.disk(), {"/evo/1 Море.bin": b"1", "/evo/Песни": None})

    def test_nothing_is_done_out_of_sight(self) -> None:
        """Список прокрутили колесом, а курсор остался выше: Enter сначала показывает, на чём он, и только второй раз открывает."""
        d = self.start(tree={f"Папка {number:02}": {f"внутри {number:02}": b"1"} for number in range(60)})
        d.see("Папка 00")
        d.hand.click(*d.at("Папка 01"))
        for _ in range(8):
            d.keyboard.move(wheel=-9)
        d.see("Папка 59", hidden=["Папка 01"])
        d.keyboard.press("\r")
        d.see("Папка 01", hidden=["Папка 59", "внутри 01"])
        d.keyboard.press("\r")
        d.see("внутри 01", "всего: 1")

    def test_one_panel_keeps_the_active_one(self) -> None:
        d = self.start(two=True)
        d.see("GAMES", "Одна панель")
        d.keyboard.press("\t")                                                          # слева — диски
        d.keyboard.press("end")
        d.keyboard.press("\r")
        self.wait(lambda: " ".join(d.tang.lines()).count("Письмо.txt") == 2)
        d.keyboard.type("mu")
        d.keyboard.press("\r")
        self.wait(lambda: " ".join(d.tang.lines()).count("Письмо.txt") == 1)
        d.click("Одна панель")
        d.see("Две панели", "MUSIC", hidden=["Письмо.txt", "GAMES"])                     # осталась та, с которой работали

    def test_two_panels(self) -> None:
        d = self.start(two=True)
        lines = d.see("GAMES", "Карта Evo", "Tab", "Одна панель")
        self.assertFalse(any("F5" in line for line in lines), lines)                    # вторая панель показывает диски: копировать некуда
        # Основная панель — справа: в ней открытая папка, курсор и кнопка «Одна панель». Вторая, с дисками, — слева от неё.
        games, button = d.at("GAMES")[0], d.at("Одна панель")[0]
        self.assertTrue(0 < button - games < 500, (games, button))                      # папка и кнопка — в одной половине окна
        self.assertLess(max(x for x, _ in d.places("Диски")), button)                   # и кнопка правее обеих строк пути
        # Правая кнопка мимо имён: меню — о той панели, над которой указатель.
        y = d.at("Письмо.txt")[1] + 120
        d.hand.click(games, y, button=2)                                                # справа — карта: новую папку создать можно
        d.see("Обновить", "Новая папка", "Пуск")
        d.keyboard.press("esc")
        d.see(hidden=["Обновить"])
        d.hand.click(games - 500, y, button=2)                                          # слева — список дисков: там папок не создают
        d.see("Обновить", "Пуск", hidden=["Новая папка"])
        d.keyboard.press("esc")
        d.see(hidden=["Обновить"])
        d.hand.click(games, d.at("GAMES")[1])                                           # курсор — снова в основную панель
        d.keyboard.press("\t")
        d.keyboard.press("end")
        d.keyboard.press("\r")                                                          # вторая панель — на ту же карту
        self.wait(lambda: " ".join(d.tang.lines()).count("Письмо.txt") == 2)
        d.keyboard.type("mu")
        d.keyboard.press("\r")
        self.wait(lambda: " ".join(d.tang.lines()).count("Письмо.txt") == 1)
        d.keyboard.press("\t")
        d.keyboard.type("a.b")
        d.see("F5", "F6")
        d.click("a.bin", button=2)                                                      # две панели: в меню — в другую панель, буфера нет
        d.see("Копировать", "Переместить", "Удалить", hidden=["Вырезать", "Вставить сюда"])
        self.assertTrue(self.keys("Копировать", "F5") and self.keys("Переместить", "F6") and self.keys("Удалить", "Del, F8"))
        d.keyboard.press("esc")
        d.see(hidden=["Обновить"])
        d.keyboard.press("f5")
        d.see("Копировать?", "a.bin", "Куда: Карта Evo / MUSIC")
        d.keyboard.press("\r")
        self.wait(lambda: self.names("/evo/MUSIC") == ["a.bin"])
        d.see("всего: 1", hidden=["Копирую", "Копировать?"])                           # окно с полоской ушло, вторая панель перечитана
        self.wait(lambda: " ".join(d.tang.lines()).count("a.bin") == 2)
        d.keyboard.type("мор")
        d.keyboard.press("f6")
        d.see("Переместить?", "Море.jpg")
        d.click("Нет")                                                                  # передумали: файл на месте
        d.see(hidden=["Переместить?"])
        self.assertIn("Море.jpg", self.names("/evo"))
        d.keyboard.press("f6")
        d.see("Переместить?")
        d.click("Да")
        self.wait(lambda: self.names("/evo/MUSIC") == ["a.bin", "Море.jpg"] and "Море.jpg" not in self.names("/evo"))
        d.click("Одна панель")
        d.see("Две панели", "Диск ОС", "GAMES")                                       # осталась основная панель — та, что была справа
        self.assertEqual(d.settings.text("explorer.two"), "no")

    def test_copy_as_a_link(self) -> None:
        """Две панели: Shift+F5 кладёт в другую панель не копию, а ссылку. Сначала вопрос, как перед копированием."""
        d = self.start(two=True)
        d.see("GAMES", "Tab")
        d.keyboard.press("\t")
        d.keyboard.press("end")
        d.keyboard.press("\r")                                                          # вторая панель — на ту же карту
        self.wait(lambda: " ".join(d.tang.lines()).count("Письмо.txt") == 2)
        d.keyboard.type("mu")
        d.keyboard.press("\r")
        self.wait(lambda: " ".join(d.tang.lines()).count("Письмо.txt") == 1)
        d.keyboard.press("\t")
        d.keyboard.type("пис")
        d.click("Письмо.txt", button=2)
        d.see("Копировать как ссылку", hidden=["Вставить ярлык"])                        # в коммандере — «ссылка», буфера обмена нет
        self.assertTrue(self.keys("Копировать как ссылку", "Shift+F5"))
        d.keyboard.press("esc")
        d.see(hidden=["Обновить"])
        d.keyboard.press("f5", SHIFT)
        d.see("Создать ссылку?", "Письмо.txt", "Куда: Карта Evo / MUSIC", "Да", "Нет")
        d.keyboard.press("esc")                                                         # «Нет» — на диске ничего не изменилось
        d.see(hidden=["Создать ссылку?"])
        self.assertEqual(self.names("/evo/MUSIC"), [])
        d.keyboard.press("f5", SHIFT)
        d.see("Создать ссылку?")
        d.keyboard.press("\r")
        self.wait(lambda: self.names("/evo/MUSIC") == ["Письмо.txt"])
        self.assertEqual(d.disks.app.real("/evo/MUSIC/Письмо.txt"), "/evo/Письмо.txt")   # это ссылка, а не копия
        self.assertEqual(d.disks.app.get("/evo/MUSIC/Письмо.txt"), TREE["Письмо.txt"])   # и читается через неё сам файл
        self.assertIn("Письмо.txt", self.names("/evo"))

    def test_paste_a_shortcut(self) -> None:
        """Одна панель: «Вставить ярлык» (Ctrl+Shift+V) кладёт не копию, а ссылку на скопированное."""
        d = self.start()
        d.see("GAMES")
        d.keyboard.type("пис")
        d.keyboard.press("c", CTRL)
        d.see("Ctrl+V")
        d.keyboard.press("home")
        d.keyboard.press("down")
        d.keyboard.press("\r")                                                          # в папку MUSIC
        d.see("Здесь пусто")
        d.click("Здесь пусто", button=2)
        d.see("Вставить сюда", "Вставить ярлык")
        self.assertTrue(self.keys("Вставить ярлык", "Ctrl+Shift+V"))
        d.keyboard.press("esc")
        d.see(hidden=["Обновить"])
        d.keyboard.press("v", CTRL | SHIFT)
        d.see("Создать ярлык?", "Письмо.txt", "Куда: Карта Evo / MUSIC", "Да", "Нет")
        d.keyboard.press("\r")
        self.wait(lambda: self.names("/evo/MUSIC") == ["Письмо.txt"])
        d.see("Письмо.txt", "всего: 1", hidden=["Создать ярлык?"])
        self.assertEqual(d.disks.app.real("/evo/MUSIC/Письмо.txt"), "/evo/Письмо.txt")
        d.keyboard.press("x", CTRL)                                                     # вырезанное ярлыком не вставить: оно с места уедет
        d.click("всего: 1", button=2)
        d.see("Вставить сюда", hidden=["Вставить ярлык"])

    def test_shortcut_location(self) -> None:
        """По ярлыку игры выбирается сам файл. У обычного файла такого пункта нет."""
        import host
        clipboard = host.Module("clipboard")
        self.addCleanup(clipboard.stop)
        reader = host.Client("reader", host.PROGRAM)
        self.addCleanup(reader.stop)
        port = reader.open("clipboard")

        d = self.start()
        d.see("GAMES")
        d.disks.app.link("/evo/MUSIC/Игра.spg", "../GAMES/Rtype.spg")
        d.click("Письмо.txt", button=2)
        d.see("Переименовать", "Удалить", hidden=[LOCATION, "Показать в папке"])
        d.keyboard.press("esc")
        d.see(hidden=["Обновить"])
        self.show("/evo/MUSIC")
        d.click("Игра.spg", button=2)
        d.see(LOCATION, hidden=["Показать в папке"])
        self.assertTrue(self.keys(LOCATION, "Ctrl+Enter"))
        d.click(LOCATION)
        d.see("Elite.spg", "Rtype.spg", hidden=["Игра.spg", LOCATION])
        d.keyboard.press("c", CTRL)
        self.wait(lambda: reader.call(port, ABI["CLIPBOARD_GET"], 0, room=4096)[1] == b"/evo/GAMES/Rtype.spg")
        self.assertEqual(d.evorun.started, [])
        self.assertEqual(d.programs.started, [])

    def test_shortcut_folder_location(self) -> None:
        """Ctrl+Enter проходит всю цепочку и останавливается на папке другого диска. Внутрь заходим уже по Enter."""
        d = self.start(extra={"usb": {"AAA": {}, "TARGET": {"here.txt": b"data"}}})
        d.see("GAMES")
        d.disks.app.link("/evo/MUSIC/First", "/usb/TARGET")
        d.disks.app.link("/evo/MUSIC/Second", "First")
        self.show("/evo/MUSIC")
        d.click("Second", button=2)
        d.see(LOCATION)
        d.keyboard.press("esc")
        d.see(hidden=[LOCATION])
        d.keyboard.press("\r", CTRL)
        d.see("AAA", "TARGET", hidden=["here.txt", "First", "Second"])
        d.keyboard.press("\r")
        d.see("here.txt", hidden=["AAA"])

    def test_found_shortcut_location(self) -> None:
        """В результатах поиска у файла показывают его папку, у ссылки — папку цели."""
        d = self.start()
        d.see("GAMES")
        d.disks.app.link("/evo/MUSIC/Play.spg", "../GAMES/Rtype.spg")
        d.keyboard.press("f", CTRL)
        d.see("Найти файлы")
        d.keyboard.type("spg")
        d.keyboard.press("\r")
        d.see("GAMES/Elite.spg", "MUSIC/Play.spg", "всего: 3", hidden=["Найти файлы"])
        d.click("GAMES/Elite.spg", button=2)
        d.see("Показать в папке", hidden=[LOCATION])
        d.keyboard.press("esc")
        d.see(hidden=["Показать в папке"])
        d.click("MUSIC/Play.spg", button=2)
        d.see(LOCATION, hidden=["Показать в папке"])
        d.click(LOCATION)
        d.see("Elite.spg", "Rtype.spg", "всего: 2", hidden=["Play.spg", "Найдено:"])
        self.assertEqual(d.evorun.started, [])

    def test_broken_shortcut_location(self) -> None:
        """Файл успели удалить. Оставляем открытой папку ярлыка."""
        d = self.start()
        d.see("GAMES")
        d.disks.app.link("/evo/MUSIC/Gone.spg", "/evo/GAMES/Rtype.spg")
        self.show("/evo/MUSIC")
        d.click("Gone.spg", button=2)
        d.see(LOCATION)
        d.disks.app.remove("/evo/GAMES/Rtype.spg")
        d.click(LOCATION)
        d.see("Этого здесь больше нет")
        d.keyboard.press("esc")
        d.see("Gone.spg", hidden=["Этого здесь больше нет", "Elite.spg"])
        self.assertEqual(d.evorun.started, [])

    def test_shortcut_over_its_own_file(self) -> None:
        """Ярлык скопировали или вырезали и вставили туда, где лежит сам файл. Замени мы файл ярлыком, файла бы не стало. То же с папкой."""
        app = self.start().disks.app
        d = self.d
        d.see("GAMES")
        app.link("/evo/MUSIC/Письмо.txt", "/evo/Письмо.txt")
        app.link("/evo/MUSIC/GAMES", "/evo/GAMES")
        games = self.names("/evo/GAMES")
        for name in ("Письмо.txt", "GAMES"):
            for key in ("c", "x"):
                with self.subTest(name=name, key=key):
                    self.show("/evo/MUSIC")
                    d.see("всего: 2")
                    d.keyboard.type(name[:2].lower())
                    d.keyboard.press(key, CTRL)
                    self.show("/evo")
                    d.see("a.bin")
                    d.keyboard.press("v", CTRL)
                    d.see("Да", "Нет")
                    d.keyboard.press("\r")
                    d.see("Это и так лежит здесь", name, hidden=["Заменить"])
                    d.keyboard.press("esc")
                    d.see(hidden=["Это и так лежит здесь"])
                    self.assertEqual(app.get("/evo/Письмо.txt"), TREE["Письмо.txt"])
                    self.assertEqual(self.names("/evo/GAMES"), games)
                    self.assertEqual(app.real("/evo/MUSIC/GAMES"), "/evo/GAMES")          # и сам ярлык на месте

    def test_folder_into_itself_through_a_shortcut(self) -> None:
        """Папку копируют в неё саму, но зашли в неё через ярлык. Без проверки копия росла бы, пока не кончится место."""
        d = self.start()
        d.see("GAMES")
        d.disks.app.link("/evo/MUSIC/Ход", "/evo/GAMES")
        games = self.names("/evo/GAMES")
        d.keyboard.type("ga")
        d.keyboard.press("c", CTRL)
        d.keyboard.type("mu")
        d.keyboard.press("\r")
        d.see("Ход")
        d.keyboard.press("\r")
        d.see("Elite.spg")
        d.keyboard.press("v", CTRL)
        d.see("Да", "Нет")
        d.keyboard.press("\r")
        d.see("Папку нельзя положить в неё саму")
        self.assertEqual(self.names("/evo/GAMES"), games)

    def test_find(self) -> None:
        """Поиск: часть имени или маска, в папке и во всех вложенных. Найденное — списком, с путём от папки поиска."""
        d = self.start()
        d.see("GAMES")
        d.click("GAMES", button=2)
        d.see("Обновить", "Найти…")
        self.assertTrue(self.keys("Найти…", "Ctrl+F"))
        d.keyboard.press("esc")
        d.see(hidden=["Обновить"])
        d.keyboard.press("f", CTRL)
        d.see("Найти файлы", "Часть имени или маска")
        d.keyboard.type("spg")                                                          # часть имени; файлы лежат во вложенной папке
        d.keyboard.press("\r")
        d.see("GAMES/Elite.spg", "GAMES/Rtype.spg", "всего: 2", "Найдено: spg", hidden=["Письмо.txt", "Найти файлы"])
        d.disks.app.put("/evo/GAMES/Новая.spg", b"1")
        d.keyboard.press("r", CTRL)                                                     # «Обновить» ищет снова, а не уходит из найденного
        d.see("GAMES/Новая.spg", "всего: 3", "Найдено: spg")
        d.disks.app.remove("/evo/GAMES/Новая.spg")
        d.click("Найдено: spg")                                                         # и последняя часть пути — тоже
        d.see("GAMES/Elite.spg", "всего: 2", "Найдено: spg", hidden=["GAMES/Новая.spg"])
        d.hand.click(*d.at("GAMES/Elite.spg"))
        d.keyboard.press("\r", CTRL)                                                    # Ctrl+Enter — показать в папке
        d.see("Elite.spg", "Rtype.spg", "всего: 2", hidden=["GAMES/Elite.spg", "Найдено"])
        d.keyboard.press("\b")
        d.see("MUSIC", "Письмо.txt")
        d.keyboard.press("f", CTRL)
        d.see("Найти файлы")
        d.keyboard.type("*.JPG;пис")                                                    # две маски; большие и маленькие буквы не различаются
        d.keyboard.press("\r")
        d.see("Море.jpg", "Письмо.txt", "всего: 2", "Найдено:", hidden=["MUSIC"])
        d.keyboard.press("\b")                                                          # из найденного «вверх» — обратно в папку, где искали
        d.see("GAMES", "MUSIC", "всего: 5", hidden=["Найдено"])
        d.keyboard.press("\r")                                                          # и курсор там же, где стоял до поиска: на GAMES
        d.see("Elite.spg", "всего: 2")
        d.keyboard.press("\b")
        d.see("GAMES", "MUSIC", "всего: 5")
        d.keyboard.press("f", CTRL)
        d.see("Найти файлы")
        d.keyboard.type("такого нет")
        d.keyboard.press("\r")
        d.see("Ничего не найдено", "всего: 0")
        d.keyboard.press("esc")                                                         # Esc — тоже обратно в папку
        d.see("GAMES", "MUSIC", "всего: 5", hidden=["Ничего не найдено"])
        d.keyboard.press("f", CTRL)
        d.see("Найти файлы")
        d.keyboard.type("*" + "a*" * 14)                                                # такую маску перебором не проверить и за год
        d.keyboard.press("\r")
        d.see("Ничего не найдено", "всего: 0")
        self.assertEqual(self.disk("/evo").keys(), {f"/evo/{name}" for name in ("GAMES", "GAMES/Elite.spg", "GAMES/Rtype.spg", "MUSIC", "Письмо.txt", "Море.jpg", "a.bin")})

    def test_changed_while_away(self) -> None:
        """Файл сохранила другая программа, пока человек был в ней: вернулся в «Файлы» — он уже в списке. Отметки, курсор и место в списке
        те же."""
        d = self.start()
        d.see("GAMES", "Письмо.txt", "всего: 5")
        d.keyboard.press("down")
        d.keyboard.press("insert")                                                      # отметить MUSIC
        d.see("отмечено: 1")
        d.keyboard.press("\t", ABI["INPUT_ALT"])                                        # на рабочий стол
        self.d.disks.app.put("/evo/Новое.txt", b"new")
        d.keyboard.press("\t", ABI["INPUT_ALT"])                                        # и обратно
        d.see("Новое.txt", "отмечено: 1")
        d.keyboard.press("\t", ABI["INPUT_ALT"])
        self.d.disks.app.remove("/evo/a.bin")
        d.keyboard.press("\t", ABI["INPUT_ALT"])
        d.see("Новое.txt", "отмечено: 1", hidden=["a.bin"])
        d.keyboard.press("esc")
        d.see("всего: 5")

    def test_another_card_at_once(self) -> None:
        """Карту сменили быстрее, чем «Файлы» успели увидеть пустое место: файлы прежней карты на экране не остаются."""
        d = self.start("/evo/GAMES")
        d.see("Elite.spg")
        real = self.d.disks
        real.detach("evo")
        image = images.make("fat16", {"Другая.txt": b"2"}, blocks=65536)
        disk = Disk(len(image) // 512, 512, None)
        disk.load(image)
        port = disk.port(real.source)
        real.disks["evo"] = disk, real.source.call(real.link, ABI["FILES_ATTACH"], 0, data=b"evo", give=port)[0][0]
        d.see(hidden=["Elite.spg"], timeout=12)

    def test_system_disk_is_hidden(self) -> None:
        d = self.start()
        d.see("GAMES")
        self.assertEqual(len(d.places("Диск ОС")), 1)                                   # слева, среди дисков
        d.settings.put("explorer.system", "no")
        d.see("GAMES", hidden=["Диск ОС"])
        self.show("/")
        d.see(hidden=["GAMES", "Диск ОС"])
        d.settings.put("explorer.system", "yes")
        self.wait(lambda: len(d.places("Диск ОС")) == 2)                                # и слева, и в самой панели

    def test_between_disks(self) -> None:
        d = self.start(two=True, extra={"usb": {"Старое": {"x": b"1"}}})
        d.see("GAMES", "usb")
        d.keyboard.press("\t")
        d.keyboard.press("end")
        d.keyboard.press("\r")
        d.see("Старое")
        d.keyboard.press("\t")
        d.keyboard.type("мор")
        d.keyboard.press("f6")
        d.see("Переместить?")
        d.keyboard.press("\r")
        self.wait(lambda: "Море.jpg" in self.names("/usb") and "Море.jpg" not in self.names("/evo"))
        self.assertEqual(self.d.disks.app.get("/usb/Море.jpg"), TREE["Море.jpg"])
        time.sleep(0.2)
        d.disks.detach("usb")                                                           # флешку вынули: панель уходит к дискам
        d.see("Диски", hidden=["Старое"])

    def test_new_file_survives_moving(self) -> None:
        """Папку переносят на другой диск, а в ней тем временем появился новый файл: он не пропадает."""
        d = self.start(tree={"Папка": {"a.bin": bytes(300_000), "b.bin": bytes(300_000), "В": {"c.txt": b"c"}}}, two=True, extra={"usb": {"Старое": {"x": b"1"}}})
        d.see("Папка", "usb")
        d.keyboard.press("\t")
        d.keyboard.press("end")
        d.keyboard.press("\r")
        d.see("Старое")
        d.keyboard.press("\t")
        d.keyboard.type("папк")
        disk, _ = d.disks.disks["usb"]
        disk.set(delay_ms=60)
        d.keyboard.press("f6")
        d.see("Переместить?")
        d.keyboard.press("\r")
        self.wait(lambda: "Папка" in self.names("/usb") and self.names("/usb/Папка"), 20)     # файлы уже идут: список того, что переносить, прочитан
        d.disks.app.put("/evo/Папка/новый.txt", b"new")
        disk.set(delay_ms=0)
        self.wait(lambda: self.names("/evo/Папка") == ["новый.txt"], 20)
        d.see(hidden=["Переместить?", "Перемещаю"])
        self.assertEqual(sorted(self.names("/usb/Папка")), ["a.bin", "b.bin", "В"])
        self.assertEqual(d.disks.app.get("/usb/Папка/В/c.txt"), b"c")
        self.assertEqual(d.disks.app.get("/evo/Папка/новый.txt"), b"new")

    def test_read_only(self) -> None:
        d = self.start(flags=ABI["BLOCK_FLAG_READ_ONLY"])
        lines = d.see("GAMES", "Enter")
        self.assertFalse({"F2", "F7", "Del", "Ctrl+V"} & set(lines))
        d.keyboard.press("delete")
        d.keyboard.press("f7")
        d.click("GAMES", button=2)
        d.see("Сделать рабочим столом", "Пуск", hidden=["Удалить", "Новая папка"])

    def test_check_disk(self) -> None:
        """Меню диска запоминает именно его корень. На FAT16 и системном диске проверки нет."""
        d = self.start("/", extra={"usb": {}})
        self.wait(lambda: len(d.places("Карта Evo")) == 2)
        d.disks.detach("evo")
        d.see("usb", hidden=["Карта Evo"])
        for name, kind in (("evo", "fat32"), ("usb2", "exfat")):
            image = images.make(kind, {"Папка": {}})
            disk = Disk(len(image) // 512, 512, None)
            disk.load(image)
            port = disk.port(d.disks.source)
            d.disks.disks[name] = disk, d.disks.source.call(d.disks.link, ABI["FILES_ATTACH"], 0, data=name.encode(), give=port)[0][0]
        self.wait(lambda: len(d.places("Карта Evo")) == len(d.places("usb2")) == 2)
        for title, target, where in [("Карта Evo", "evo", max), ("usb", "", min), ("usb2", "usb2", min), ("Диск ОС", "", max)]:
            x, y = where(d.places(title))
            d.hand.click(x + 4, y - 4, button=2)
            if target:
                d.click("Проверить диск…")
                self.wait(lambda: d.programs.started == [f"/sys/SYSTEM31/APPS/CheckDisk.app\0/{target}"])
                d.programs.started.clear()
            else:
                d.see("Открыть", hidden=["Проверить диск…"])
                d.keyboard.press("esc")
            d.see(hidden=["Открыть"])
        self.show("/evo")
        d.see("Папка")
        d.keyboard.press("menu")
        d.click("Проверить диск…")
        self.wait(lambda: d.programs.started == ["/sys/SYSTEM31/APPS/CheckDisk.app\0/evo"])
        self.show("/evo/Папка")
        d.see("Здесь пусто")
        d.keyboard.press("menu")
        d.see("Обновить", hidden=["Проверить диск…"])

    def test_menu(self) -> None:
        d = self.start()
        d.click("GAMES", button=2)
        d.see("Открыть", "Копировать", "Вырезать", "Переименовать", "Удалить", "Пуск", "Обновить", "Новая папка", "Отметить…")
        # От общего к частному: диск под своим именем и его дела, потом папка под курсором и всё, что можно с ней.
        order = [d.at(text)[1] for text in ("Обновить", "Новая папка", "Отметить…", "Открыть", "Переименовать", "Копировать", "Удалить", "Пуск")]
        self.assertEqual(order, sorted(order))
        self.wait(lambda: self.above("Карта Evo", "Обновить") and self.above("GAMES", "Открыть"))   # заголовок меню и заголовок раздела
        self.assertFalse(any("evo" in line for line in d.tang.lines()))                 # имя тома человеку не показывают
        for row, keys in (("Обновить", "Ctrl+R"), ("Новая папка", "F7"), ("Открыть", "Enter, F3"), ("Переименовать", "F2"), ("Копировать", "Ctrl+C"),
                          ("Вырезать", "Ctrl+X"), ("Удалить", "Del, F8"), ("Пуск", "Win")):
            self.assertTrue(self.keys(row, keys), (row, keys, d.tang.lines()))            # справа — клавиши, которыми то же делается без меню
        d.click("Сделать рабочим столом")
        self.wait(lambda: d.settings.text("shell.folder") == "/evo/GAMES")
        d.click("a.bin", button=2)
        d.see("Удалить", "Пуск", hidden=["Сделать рабочим столом"])
        d.click("Удалить")
        d.see("Удалить?", "a.bin")
        d.click("Нет")
        d.see(hidden=["Удалить?"])
        x, y = d.at("Письмо.txt")
        d.hand.click(x, y + 120, button=2)                                              # мимо имён: меню то же — о файле под курсором
        d.see("Обновить", "Новая папка", "Копировать", "Удалить", "Пуск")
        d.keyboard.press("esc")
        d.see(hidden=["Обновить"])
        d.keyboard.press("menu")                                                        # то же — клавишей
        d.see("Удалить", "Пуск")
        d.keyboard.press("esc")

    def test_marks(self) -> None:
        """«Отметить…» открывает второе меню на месте первого: всё, снять отметки, по маске."""
        d = self.start()
        d.click("a.bin", button=2)
        d.click("Отметить…")
        d.see("Всё", "Снять отметки", "По маске…", hidden=["Обновить"])
        d.click("Всё")
        d.see("отмечено: 5")
        d.keyboard.press("menu")
        d.click("Отметить…")
        d.click("Снять отметки")
        d.see("всего: 5", hidden=["отмечено"])
        d.keyboard.press("menu")
        d.click("Отметить…")
        d.click("По маске…")
        d.see("Отметить по маске", "*.bin")                                             # маску подсказал файл под курсором
        for _ in "*.bin":
            d.keyboard.press("\b")
        d.see(hidden=["*.bin"])
        for part in ("*.JPG;", " п?сь", "мо.*"):                                        # две маски; буквы — любые, большие и маленькие
            d.keyboard.type(part)                                                       # по частям: стенд печатает быстрее человека
            d.see(part.strip())
        d.see("*.JPG; п?сьмо.*")
        d.keyboard.press("\r")
        d.see("отмечено: 2", hidden=["Отметить по маске"])
        d.keyboard.press("delete")
        d.see("Удалить?", "отмечено: 2")
        d.keyboard.press("left")
        d.keyboard.press("\r")
        self.wait(lambda: self.names("/evo") == ["GAMES", "MUSIC", "a.bin"])

    def test_hints(self) -> None:
        """Подсказки клавиш: одна панель — проводник с Ctrl+C, Ctrl+X, Ctrl+V; две — коммандер с клавишами F по возрастанию."""
        d = self.start()
        d.see("GAMES")
        d.keyboard.type("мор")                                                          # картинка: у неё есть и «обои»
        d.see("F9")
        d.keyboard.press("c", CTRL)
        lines = d.see("Enter", "Ctrl+C", "Ctrl+X", "Ctrl+V", "F2", "F7", "F9", "Del")
        self.assertFalse(any(key in line for line in lines for key in ("F3", "F5", "F6", "F8")), lines)
        order = [d.at(key)[0] for key in ("Enter", "Backspace", "Ctrl+C", "Ctrl+X", "Ctrl+V", "F2", "F7", "F9", "Del")]
        self.assertEqual(order, sorted(order))
        d.settings.put("explorer.two", "yes")
        d.see("Tab")
        d.keyboard.press("\t")                                                          # вторая панель — тоже на карту: будет куда копировать
        d.keyboard.press("end")
        d.keyboard.press("\r")
        self.wait(lambda: " ".join(d.tang.lines()).count("Письмо.txt") == 2)
        d.keyboard.press("\t")
        lines = d.see("F2", "F3", "F5", "F6", "F7", "F8", "F9")
        self.assertFalse(any(key in line for line in lines for key in ("Ctrl+", "Enter", "Del")), lines)
        order = [d.at(key)[0] for key in ("Backspace", "Tab", "F2", "F3", "F5", "F6", "F7", "F8", "F9")]
        self.assertEqual(order, sorted(order))
        d.keyboard.press("f3")                                                          # F3 — открыть: картинку открывать пока нечем
        d.see("Нет программы")

    def test_right_alt(self) -> None:
        """Правый Alt сам по себе — правая кнопка мыши; вместе с буквой — третий знак раскладки, меню не выскакивает."""
        d = self.start()
        key = lambda code, down: d.keyboard.tell(ABI["INPUT_EV_KEY"], 1, code | (ABI["INPUT_PRESSED"] if down else 0), 0, 0)   # noqa: E731
        d.hand.to(*d.at("MUSIC"))
        key(ABI["INPUT_KEY_RIGHT_ALT"], True)
        key(4 + ord("q") - 97, True)                                                    # AltGr + Q — буква, а не меню
        key(4 + ord("q") - 97, False)
        key(ABI["INPUT_KEY_RIGHT_ALT"], False)
        time.sleep(0.3)
        d.see(hidden=["Обновить"])
        key(ABI["INPUT_KEY_RIGHT_ALT"], True)
        key(ABI["INPUT_KEY_RIGHT_ALT"], False)
        d.see("Обновить", "Переименовать", "Пуск")                                     # меню — о папке под указателем
        self.wait(lambda: self.above("MUSIC", "Открыть"))

    def test_shared_clipboard(self) -> None:
        """Буфер обмена — общий: скопированное в «Файлах» видит другая программа, а положенное ею «Файлы» вставляют."""
        import host
        service = host.Module("clipboard")
        self.addCleanup(service.stop)
        other = host.Client("program", host.PROGRAM)
        self.addCleanup(other.stop)
        link, text_kind, files_kind = other.open("clipboard"), ABI["CLIPBOARD_TEXT"], ABI["CLIPBOARD_FILES"]
        get = lambda: (lambda ret, data: (ret[0], data.decode()))(*other.call(link, ABI["CLIPBOARD_GET"], 0, room=4096))   # noqa: E731
        put = lambda kind, text: other.call(link, ABI["CLIPBOARD_PUT"], kind, data=text.encode())                      # noqa: E731
        d = self.start()
        d.see("GAMES")
        d.keyboard.type("a.b")
        d.keyboard.press("c", CTRL)                                                     # скопировали файл в «Файлах»
        self.wait(lambda: get() == (files_kind, "/evo/a.bin"))                          # другая программа его видит
        d.keyboard.press("esc")
        d.keyboard.type("mus")
        d.keyboard.press("\r")
        d.see("Здесь пусто")
        put(files_kind, "/evo/Письмо.txt")                                              # другая программа положила свой файл
        d.keyboard.press("v", CTRL)
        d.see("Копировать?", "Письмо.txt")
        d.keyboard.press("\r")
        self.wait(lambda: self.names("/evo/MUSIC") == ["Письмо.txt"])
        d.see("Письмо.txt", "всего: 1", hidden=["Копирую"])
        d.keyboard.press("f2")                                                          # текст: имя файла из поля — в буфер и обратно
        d.see("Новое имя")
        d.keyboard.press("c", CTRL)                                                     # выделено имя без хвоста — его и копируем
        self.wait(lambda: get() == (text_kind, "Письмо"))
        d.keyboard.press("a", CTRL)
        d.keyboard.press("c", CTRL)
        self.wait(lambda: get() == (text_kind, "Письмо.txt"))
        put(text_kind, "Из буфера.txt\n")
        for _ in "Письмо.txt":
            d.keyboard.press("\b")
        d.keyboard.press("v", CTRL)
        d.see("Из буфера.txt")
        d.keyboard.press("\r")
        self.wait(lambda: self.names("/evo/MUSIC") == ["Из буфера.txt"])

    def test_quiet_desk(self) -> None:
        """На столе ничего не делается — и службы ничего не делают. Служба, которая ходит по кругу, на ПК незаметна, а на плате отнимает
        процессор у звука: «Файлы» так подписывались на буфер обмена, каждый раз заново, по многу тысяч раз в секунду."""
        import host
        clipboard = host.Module("clipboard")
        self.addCleanup(clipboard.stop)
        d = self.start()
        d.see("GAMES")
        time.sleep(1)
        busy = [part for part in (*d.parts, clipboard) if isinstance(part, host.Module)]
        before = [part.calls() for part in busy]
        time.sleep(1.5)
        made = {part.name: part.calls() - was for part, was in zip(busy, before)}
        self.assertEqual({name: count for name, count in made.items() if count > 300}, {}, made)

    def test_hints_in_files(self) -> None:
        """Подсказки в окне: у кнопки без слов и у имени, которое не поместилось в строку."""
        long = "Очень длинное имя файла, которое в строку списка никак не поместится, как ни старайся.txt"
        d = self.start(tree=TREE | {long: b"1"}, two=True)
        d.see("GAMES", "Очень длинное")
        self.assertFalse(any("как ни старайся" in line for line in d.tang.lines()))     # в списке имя обрезано
        d.hand.to(*d.at("Очень длинное"))
        d.see("как ни старайся.txt")                                                    # в подсказке — целиком
        x, y = max((at for at in d.places("Диски") if at[1] < 80), key=lambda at: at[0])   # строка пути основной панели
        d.hand.to(x - 34, y - 4)                                                        # стрелка «вверх» слева от пути: слов на ней нет
        d.see("На уровень выше", hidden=["как ни старайся"])
        d.hand.to(x + 300, y + 300)
        d.see(hidden=["На уровень выше"])
        d.settings.put("shell.hints", "no")                                             # подсказки выключены: имя под курсором — во всю строку
        d.settings.put("explorer.two", "no")
        d.see("Две панели")
        d.hand.to(*d.at("Очень длинное"))
        time.sleep(1.2)
        self.assertFalse(any("как ни старайся" in line for line in d.tang.lines()))     # подсказки больше нет, имя обрезано
        d.keyboard.type("оче")                                                          # курсор — на этот файл
        d.see("как ни старайся.txt")
        d.keyboard.press("esc")
        d.keyboard.press("home")                                                        # курсор ушёл — имя снова обрезано
        d.see(hidden=["как ни старайся"])

    def test_long_list(self) -> None:
        d = self.start(tree={f"файл{i:03}.txt": b"x" * i for i in range(200)})
        d.see("файл000.txt", "всего: 200")
        d.hand.to(*d.at("файл005.txt"))
        d.keyboard.move(wheel=-1)
        d.see("файл003.txt", hidden=["файл002.txt"])
        d.keyboard.press("end")
        d.see("файл199.txt", hidden=["файл100.txt"])
        d.keyboard.press("home")
        d.see("файл000.txt")
        d.keyboard.type("файл1")
        d.see("файл100.txt")
        d.keyboard.press("esc")
        x, y = d.at("файл100.txt")
        d.keyboard.press("home")
        d.see("файл000.txt")
        right = d.tang.where("Изменён")[0] + 100
        found = None
        for x in range(right - 60, right + 60, 3):                                      # полоса прокрутки — у правого края
            d.hand.drag(x, y, x, y + 100)
            try:
                d.see(hidden=["файл000.txt"], timeout=0.3)
                found = x
                break
            except AssertionError:
                pass
        self.assertTrue(found)

    def test_window(self) -> None:
        d = self.start()
        d.see("GAMES")
        self.show("/evo/GAMES")                                                         # программу попросили ещё раз: то же окно
        d.see("Elite.spg", hidden=["Письмо.txt"])
        d.settings.put("shell.language", "en")
        d.see("Changed", "4.9 KB", hidden=["Изменён"])
        self.show("/evo/нет такой")
        d.see("It is no longer there", "Elite.spg")

    def test_disk_full(self) -> None:
        d = self.start(two=True, extra={"usb": {}})
        d.see("GAMES", "usb")
        d.disks.disks["usb"][0].set(fail_writes=1000)
        d.keyboard.press("\t")
        d.keyboard.press("end")
        d.keyboard.press("\r")
        d.see("Здесь пусто")
        d.keyboard.press("\t")
        d.keyboard.type("мор")
        d.keyboard.press("f5")
        d.see("Копировать?")
        d.keyboard.press("\r")
        d.see("Не получилось")
        self.assertIn("Море.jpg", self.names("/evo"))

    # ---- Диски библиотеки ----

    def shelves(self) -> Desk:
        """Настоящая библиотека и её диски. Какие файлы — картинки, она узнаёт от модулей форматов."""
        tree = {"GAMES": {"Elite.spg": b"e" * 5000}, "Фото": {"Лето": {"Море.jpg": b"x" * 3000, "Пляж.jpg": b"y" * 2000}, "Зима.jpg": b"z" * 1000}, "Письмо.txt": b"text"}
        real = lambda **trees: RealDisks(**trees)                                       # noqa: E731
        self.d = Desk(settings={"explorer_two": "no"}, disks={"evo": tree}, real=real, pictures=("jpeg",), extra=("library", "explorer"))
        self.addCleanup(self.d.stop)
        self.d.see("Карта Evo")
        self.explorer = self.d.parts[-1]
        self.show("/")
        return self.d

    def test_shelf_look(self) -> None:
        d = self.shelves()
        d.see("Медиатека", "Картинки", "Документы", "Программы", "Карта Evo")
        self.show("/pictures")
        d.see("Все файлы", "Недавние", "По папкам", "По расширениям", "всего: 4", "Ctrl+F")
        order = [d.at(name)[1] for name in ("Все файлы", "Недавние", "По папкам")]
        self.assertEqual(order, sorted(order))                                          # порядок — библиотеки, а не алфавит
        d.keyboard.press("\r")
        d.see("Зима.jpg", "Море.jpg", "Пляж.jpg", "всего: 3", "Все файлы")
        self.show("/pictures/Folders")
        d.see("Лето", "Фото", "всего: 2")
        self.show("/programs/Evo")
        d.see("Elite.spg", "Программы Evo", "4,9 КБ")
        self.show("/media/Music")
        d.see("Исполнители", "Альбомы", "Все песни", "Списки песен", "Музыка", "Медиатека")

    def test_library_sleeps_until_needed(self) -> None:
        """Открыли карту Evo — библиотека диски не обходит; открыли её диск — обошла."""
        d = self.shelves()
        self.show("/evo")
        d.see("GAMES", "Письмо.txt")
        time.sleep(1)
        looker = d.disks.app
        library = looker.open("library")
        self.assertEqual(looker.call(library, ABI["LIBRARY_STATE"], 0)[0][0], 0)
        self.show("/pictures/All")
        d.see("Зима.jpg", "всего: 3")
        self.assertEqual(looker.call(library, ABI["LIBRARY_STATE"], 0)[0][0], 5)

    def test_find_begins_at_the_top(self) -> None:
        """Вложенные папки поиск обходит в своём порядке, но найденное человек видит с начала, а вернувшись, стоит там же, где стоял. Начал
        прокручивать, пока поиск идёт, — список под ним не прыгает."""
        d = self.start(tree={f"Папка {number:02}": {f"файл {number:02}-{one:02}.txt": b"1" for one in range(30)} for number in range(15)})
        d.see("Папка 00")
        d.hand.click(*d.at("Папка 03"))
        d.keyboard.press("f", CTRL)
        d.see("Найти файлы")
        d.keyboard.type("*.txt\r")
        d.see("Папка 00/файл 00-00.txt", "всего: 450", hidden=["Папка 14/"])
        d.keyboard.press("\b")
        d.see("Папка 00", "всего: 15", hidden=["Найдено"])
        d.keyboard.press("\r")
        d.see("файл 03-00.txt")
        d.keyboard.press("\b")
        d.see("всего: 15")
        d.disks.disks["evo"][0].set(delay_ms=60)                                        # медленный диск: поиск идёт, а человек уже смотрит
        d.keyboard.press("f", CTRL)
        d.see("Найти файлы")
        d.keyboard.type("*.txt\r")
        d.see("Найдено", "файл")
        self.wait(lambda: sum("файл" in line for line in d.tang.lines()) > 10)
        d.keyboard.press("down")
        d.keyboard.press("down")
        d.keyboard.press("insert")
        d.see("отмечено: 1")
        shown = next(line for line in d.tang.lines() if "файл" in line)
        d.disks.disks["evo"][0].set(delay_ms=0)
        time.sleep(2)
        d.see("отмечено: 1", shown.split("  ")[0])

    def test_shelf_find(self) -> None:
        d = self.shelves()
        self.show("/pictures")
        d.see("Все файлы")
        d.keyboard.press("f", CTRL)
        d.see("Найти файлы", "Название, исполнитель")
        d.keyboard.type("мор")
        d.keyboard.press("\r")
        d.see("Море.jpg", "всего: 1", "Найдено: мор", hidden=["Пляж.jpg"])
        d.keyboard.press("\r", CTRL)                                                    # показать в папке — в настоящей
        d.see("Море.jpg", "Пляж.jpg", "Карта Evo", "Лето", hidden=["Найдено"])
        self.show("/pictures")
        d.see("Все файлы")
        d.keyboard.press("f", CTRL)
        d.see("Найти файлы")
        d.keyboard.type("*.jpg")
        d.keyboard.press("\r")
        d.see("Море.jpg", "Пляж.jpg", "Зима.jpg", "всего: 3")

    def test_late_listing(self) -> None:
        """Диск отвечает медленно. Список, который спросили раньше, не стирает найденное и не возвращает в папку, из которой уже ушли."""
        d = self.start(tree={"GAMES": {f"Игра {number}.spg": b"1" for number in range(3)}, "Письмо.txt": b"text"}, path="/evo/GAMES")
        d.see("Игра 0.spg", "всего: 3")
        d.disks.disks["evo"][0].set(delay_ms=60)
        d.keyboard.press("r", CTRL)
        d.keyboard.press("f", CTRL)
        d.keyboard.type("игра 1\r")
        d.see("Игра 1.spg", "всего: 1", "Найдено: игра 1", hidden=["Игра 0.spg"])
        time.sleep(1)
        d.see("Игра 1.spg", "всего: 1", "Найдено: игра 1", hidden=["Игра 0.spg"])
        d.keyboard.press("\b")
        d.see("Игра 0.spg", "всего: 3", hidden=["Найдено"])
        d.keyboard.press("\b")                                                          # вверх — и тут же «Обновить»
        d.keyboard.press("r", CTRL)
        d.see("GAMES", "Письмо.txt", hidden=["Игра 0.spg"])
        time.sleep(1)
        d.see("GAMES", "Письмо.txt", hidden=["Игра 0.spg"])

    def test_empty_folder_opens_nothing(self) -> None:
        """В пустой папке открывать нечего: подсказки «Enter открыть» там нет, остальные на месте."""
        d = self.start(tree={"Пусто": {}, "Письмо.txt": b"1"}, path="/evo")
        d.see("Письмо.txt", "открыть")
        self.show("/evo/Пусто")
        d.see("Здесь пусто", "новая папка", hidden=["открыть"])

    def test_folders_marked(self) -> None:
        """Отмечены одни папки: сколько они занимают, заранее не известно, и «0 Б» не пишем. Есть среди отмеченного файл — размер файлов виден."""
        d = self.start()
        d.click("MUSIC")
        d.keyboard.press("insert")
        d.see("отмечено: 1", hidden=["0 Б"])
        d.keyboard.press("insert")                                                      # отметка сама перешла на строку ниже: там a.bin
        d.see("отмечено: 2  ·  ")

    def test_time_of_files(self) -> None:
        """«Файлы» запустились вместе с ОС, когда часов ещё не было. Часы пришли — время файлов показано по местному поясу, а не по Гринвичу."""
        d = self.start(tree={"A": {"x.txt": b"1"}, "Письмо.txt": b"2"}, path="/evo")
        d.see("Письмо.txt")
        shown = lambda: next((found[0] for line in d.tang.lines() if (found := re.search(r"\d\d\.\d\d\.\d\d *\d\d:\d\d", line))), "")  # noqa: E731
        first = shown()
        d.clock.zone = 60
        self.show("/evo/A")
        d.see("x.txt")
        self.show("/evo")
        d.see("Письмо.txt")
        self.wait(lambda: shown() != first)

    def test_two_steps_up(self) -> None:
        """«Вверх» нажали дважды, а диск ещё не ответил на первое: поднимаемся на две ступени, и курсор стоит на той папке, из которой вышли."""
        d = self.start(tree={"A": {"B": {"C.txt": b"1"}}, "Z.txt": b"2"}, path="/evo/A/B")
        d.see("C.txt")
        d.disks.disks["evo"][0].set(delay_ms=60)
        d.keyboard.press("\b")
        d.keyboard.press("\b")
        d.see("Z.txt", hidden=["C.txt"])
        d.disks.disks["evo"][0].set(delay_ms=0)
        d.keyboard.press("\r")                                                          # курсор — на папке A
        d.see("B", hidden=["Z.txt"])

    def test_shelf_find_stays_inside(self) -> None:
        """Ищут внутри раздела — находится только то, что в нём есть. Папки библиотеки находятся по первым буквам своих русских названий."""
        d = self.shelves()
        self.show("/programs")
        d.see("Приложения OS31", "Программы Evo")
        for section, title, words, hidden in (("Evo", "Программы Evo", ("Elite.spg", "всего: 1"), "Ничего не найдено"),
                                              ("OS31", "Приложения OS31", ("Ничего не найдено",), "Elite.spg")):
            self.show(f"/programs/{section}")
            d.see(title, "Программы", "всего:", hidden=["По категориям"])
            d.keyboard.press("f", CTRL)
            d.see("Найти файлы")
            d.keyboard.type("elite")
            d.keyboard.press("\r")
            d.see(*words, hidden=[hidden, "Найти файлы"])
        self.show("/pictures/Recent")
        d.see("Зима.jpg", "всего: 3")
        d.keyboard.press("f", CTRL)
        d.see("Найти файлы")
        d.keyboard.type("зима")
        d.keyboard.press("\r")
        d.see("Зима.jpg", "всего: 1", hidden=["Море.jpg"])
        self.show("/media/Music")
        d.see("Исполнители", "Альбомы")
        d.keyboard.type("аль")
        d.see("аль…")
        d.keyboard.press("\r")
        d.see("Альбомы", hidden=["Исполнители"])

    def test_shelf_delete(self) -> None:
        d = self.shelves()
        self.show("/pictures/All")
        d.see("Зима.jpg", "Море.jpg", "всего: 3")
        d.click("Море.jpg", button=2)
        d.see("Показать в папке", "Копировать", "Удалить", hidden=["Переименовать", "Вырезать", "Вставить"])
        d.click("Удалить")
        d.see("Удалить?", "Удалятся сами файлы на дисках")
        d.keyboard.press("left")
        d.keyboard.press("\r")
        d.see("Зима.jpg", "Пляж.jpg", "всего: 2", hidden=["Море.jpg", "Удалить?"])
        self.assertEqual(self.names("/evo/Фото/Лето"), ["Пляж.jpg"])
        self.show("/pictures")
        d.see("По папкам")
        d.click("По папкам", button=2)                                                  # придуманную папку удалить нельзя
        d.see("Обновить", hidden=["Удалить", "Показать в папке"])

    def test_shelf_copy(self) -> None:
        d = self.shelves()
        self.show("/pictures/All")
        d.see("Зима.jpg", "всего: 3")
        d.click("Пляж.jpg")
        d.keyboard.press("c", CTRL)
        self.show("/evo/GAMES")
        d.see("Elite.spg", hidden=["Зима.jpg"])
        d.keyboard.press("v", CTRL)
        d.see("Пляж.jpg", "Копировать?")
        d.keyboard.press("\r")
        d.see("Elite.spg", "Пляж.jpg", "всего: 2", hidden=["Копировать?"])
        self.assertEqual(self.d.disks.app.get("/evo/GAMES/Пляж.jpg"), b"y" * 2000)       # сама картинка, а не ссылка на неё
        self.show("/pictures/Folders")
        d.see("Лето", "Фото")
        d.click("Лето")
        d.keyboard.press("c", CTRL)
        self.show("/evo/GAMES")
        d.see("Elite.spg")
        d.keyboard.press("v", CTRL)
        d.see("Копировать?")
        d.keyboard.press("\r")
        d.see("Лето", "всего: 3", hidden=["Копировать?"])
        self.assertEqual(self.d.disks.app.walk("/evo/GAMES/Лето"), {"/evo/GAMES/Лето/Море.jpg": b"x" * 3000, "/evo/GAMES/Лето/Пляж.jpg": b"y" * 2000})



if __name__ == "__main__":
    unittest.main()
