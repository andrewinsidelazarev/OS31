"""«Файлы»: программа explorer, настоящие службы files, screen и shell; диски — в памяти ПК."""
import time
import unittest

from test_shell import Desk
from disks import RealDisks
from host import ABI, OsError

TREE = {"GAMES": {"Elite.spg": b"e" * 5000, "Rtype.spg": b"r" * 1500}, "MUSIC": {}, "Письмо.txt": "привет".encode(), "Море.jpg": b"x" * 2_500_000, "a.bin": b"123"}
CTRL, SHIFT = ABI["INPUT_CTRL"], ABI["INPUT_SHIFT"]


class ExplorerTest(unittest.TestCase):
    def start(self, path: str = "/evo", tree: dict | None = None, flags: int | None = None, two: bool = False, extra: dict | None = None, boot: int = 0) -> Desk:
        real = lambda **trees: RealDisks(flags, **trees)                                # noqa: E731
        self.d = Desk(settings={"explorer_two": "yes" if two else "no"}, disks={"evo": TREE if tree is None else tree} | (extra or {}), real=real, extra=("explorer",),
                      boot=boot)
        self.addCleanup(self.d.stop)
        self.d.see("Диск ОС")
        self.explorer = self.d.parts[-1]
        self.show(path)
        return self.d

    def show(self, path: str) -> None:
        import host
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        client.call(client.open("app.files"), ABI["APP_OPEN"], data=path.encode())

    def wait(self, what, timeout: float = 8) -> None:
        end = time.monotonic() + timeout
        while not what():
            self.assertLess(time.monotonic(), end, self.d.tang.lines())
            time.sleep(0.01)

    def disk(self, path: str = "/evo") -> dict:
        return self.d.disks.app.walk(path)

    def names(self, path: str) -> list:
        return sorted(self.d.disks.app.list(path))

    def test_look(self) -> None:
        d = self.start()
        lines = d.see("GAMES", "Письмо.txt", "2,4 МБ", "3 Б", "12 Б", "всего: 5", "Backspace", "F7", "свободно")
        self.assertNotIn("Tab", lines)                                                  # второй панели нет — нет и подсказки о ней
        order = [d.at(name)[1] for name in ("GAMES", "MUSIC", "a.bin", "Море.jpg", "Письмо.txt")]
        self.assertEqual(order, sorted(order))
        self.d.keyboard.press("esc")
        self.assertEqual(self.explorer.stopped, False)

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
        d.keyboard.type("пис")                                                          # первые буквы имени
        d.see("пис…")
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
        d.keyboard.press("f2")                                                          # курсор уже на новой папке
        d.see("Новое имя")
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
        d.see("Такое имя уже занято")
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
        d.see("Удалить?", "Вернуть будет нельзя")
        d.keyboard.press("esc")
        d.see(hidden=["Удалить?"])
        self.assertIn("GAMES", self.names("/evo"))
        d.keyboard.press(" ")                                                           # пробел отмечает и идёт ниже
        d.keyboard.press("down")
        d.keyboard.press(" ")
        d.see("отмечено: 2")
        d.keyboard.press("delete")
        d.see("Удалить?")
        d.keyboard.press("\r")
        self.wait(lambda: self.names("/evo") == ["MUSIC", "Море.jpg", "Письмо.txt"])
        d.see("всего: 3", hidden=["GAMES", "Удаляю"])

    def test_clipboard(self) -> None:
        d = self.start()
        d.see("GAMES")
        d.keyboard.press("c", CTRL)
        d.see("Ctrl+V")
        d.keyboard.press("down")
        d.keyboard.press("\r")
        d.see("Здесь пусто")
        d.keyboard.press("v", CTRL)
        d.see("GAMES", "всего: 1", hidden=["Копирую", "Здесь пусто"])
        self.assertEqual(self.disk("/evo/MUSIC/GAMES"), {"/evo/MUSIC/GAMES/Elite.spg": b"e" * 5000, "/evo/MUSIC/GAMES/Rtype.spg": b"r" * 1500})
        d.keyboard.press("v", CTRL)                                                     # второй раз: такое уже есть
        d.see("Такое уже есть")
        d.click("Оставить прежнее")
        d.see("всего: 1", hidden=["Такое уже есть", "Копирую"])
        d.keyboard.press("\b")
        d.see("Письмо.txt")
        d.keyboard.press("v", CTRL)                                                     # в ту же папку — рядом, под новым именем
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
        d.see("Папку нельзя положить в неё саму")
        self.assertEqual(self.names("/evo/GAMES"), ["Elite.spg", "Rtype.spg"])

    def test_two_panels(self) -> None:
        d = self.start(two=True)
        lines = d.see("GAMES", "Карта Evo", "Tab", "Одна панель")
        self.assertFalse(any("F5" in line for line in lines), lines)                    # вторая панель показывает диски: копировать некуда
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
        d.keyboard.press("f5")
        self.wait(lambda: self.names("/evo/MUSIC") == ["a.bin"])
        self.wait(lambda: " ".join(d.tang.lines()).count("a.bin") == 2)
        d.keyboard.type("мор")
        d.keyboard.press("f6")
        self.wait(lambda: self.names("/evo/MUSIC") == ["a.bin", "Море.jpg"] and "Море.jpg" not in self.names("/evo"))
        d.click("Одна панель")
        d.see("Две панели", "Диск ОС")
        self.assertEqual(d.settings.text("explorer.two"), "no")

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
        self.wait(lambda: "Море.jpg" in self.names("/usb") and "Море.jpg" not in self.names("/evo"))
        self.assertEqual(self.d.disks.app.get("/usb/Море.jpg"), TREE["Море.jpg"])
        time.sleep(0.2)
        d.disks.detach("usb")                                                           # флешку вынули: панель уходит к дискам
        d.see("Диски", hidden=["Старое"])

    def test_read_only(self) -> None:
        d = self.start(flags=ABI["BLOCK_FLAG_READ_ONLY"])
        lines = d.see("GAMES", "Enter")
        self.assertFalse({"F2", "F7", "Del", "Ctrl+V"} & set(lines))
        d.keyboard.press("delete")
        d.keyboard.press("f7")
        d.click("GAMES", button=2)
        d.see("Сделать рабочим столом", "Пуск", hidden=["Удалить", "Новая папка"])

    def test_menu(self) -> None:
        d = self.start()
        d.click("GAMES", button=2)
        d.see("Открыть", "Копировать", "Вырезать", "Переименовать", "Удалить", "Пуск")
        d.click("Сделать рабочим столом")
        self.wait(lambda: d.settings.text("shell.folder") == "/evo/GAMES")
        d.click("a.bin", button=2)
        d.see("Удалить", "Пуск", hidden=["Сделать рабочим столом"])
        d.click("Удалить")
        d.see("Удалить?", "a.bin")
        d.click("Отмена")
        d.see(hidden=["Удалить?"])
        d.keyboard.press("menu")                                                        # то же — клавишей
        d.see("Удалить", "Пуск")
        d.keyboard.press("esc")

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
        d.see("Не получилось")
        self.assertIn("Море.jpg", self.names("/evo"))


if __name__ == "__main__":
    unittest.main()
