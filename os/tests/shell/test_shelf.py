"""Программы «Пуска»: первый запуск, ярлыки, группы, пропавшие программы и их записи."""
import time
import unittest

from test_shell import Desk, host                                                       # noqa: I001
from disks import RealDisks
from fakes_shell import app
from host import ABI
from test_terminal import KEYS

SNAKE = "/evo/GAMES/Змейка.app"
FIRST = "«Змейка» запускается в первый раз"


def many(count: int = 12) -> dict:
    """Столько приложений, что без групп в «Пуске» не разобраться."""
    return {f"Игра {n:02}.app": app("games") for n in range(count - 2)} | {"Радио.app": app("media"), "Нечто.app": app()}


class ShelfCase(unittest.TestCase):
    """То, чем пользуются и проверки игр Evo."""

    def start(self, evo: dict | None = None, settings: dict | None = None, real=None, extra=(), **disks) -> Desk:
        self.d = Desk(settings=settings, disks={"evo": {"GAMES": {"Змейка.app": app("games")}} if evo is None else evo} | disks, real=real, extra=extra)
        self.addCleanup(self.d.stop)
        self.d.see(":")
        self.client = host.Client("program", host.PROGRAM, "programs")
        self.addCleanup(self.client.stop)
        return self.d

    def ask(self, path: str = SNAKE, code: str = "SHELL_OPEN") -> None:
        """Как двойное нажатие на значок в «Файлах» или их пункт «Добавить в программы»."""
        self.client.call(self.client.open("shell"), ABI[code], data=path.encode())

    def wait(self, what, timeout: float = 5) -> None:
        end = time.monotonic() + timeout
        while not what():
            self.assertLess(time.monotonic(), end, (self.d.tang.lines(), self.d.programs.started, self.links()))
            time.sleep(0.01)

    def started(self, *paths: str) -> None:
        self.wait(lambda: self.d.programs.started == list(paths))

    def links(self) -> dict:
        """Ярлыки, как они записаны: путь → группа."""
        values = [value.decode().split("\n") for key, (value, _) in self.d.settings.values.items() if key.startswith("shell.app.")]
        return {fields[0]: fields[1] for fields in values}

    def linked(self, **groups: str) -> None:
        self.wait(lambda: self.links() == groups)

    def put(self, path: str = SNAKE, group: str = "games", theme: str = "games", number: int = 1) -> dict:
        """Настройка с готовым ярлыком: программа уже запускалась."""
        import hashlib
        name = path.rsplit("/", 1)[1].removesuffix(".app")
        mark = hashlib.sha256(f"{theme}|{name}|{0x10000}".encode()).hexdigest()
        return {f"shell_app_{number}": "\n".join((path, group, mark, name, theme))}

    def menu(self) -> None:
        self.d.keyboard.press("win")
        self.d.see("Начните печатать")


class ShelfTest(ShelfCase):
    # ---- Первый запуск ----

    def test_normal_program_needs_no_guard(self) -> None:
        """Обычное приложение не прерывает работу ОС: не спрашиваем даже при занятом диске."""
        from fakes_shell import GuardedDisks
        d = self.start(real=GuardedDisks)
        d.disks.block()
        self.ask()
        d.see(FIRST)
        d.keyboard.press("\r")
        self.started(SNAKE)
        self.assertEqual(d.disks.guard_calls, [])

    def test_first_launch(self) -> None:
        d = self.start()
        self.ask()
        d.see(FIRST, "Добавить в программы", "Игры", "Музыка и видео", "Картинки", "Интернет", "Документы", "Инструменты", "Демо", "Остальное", "Новая группа…",
              hidden=["Просит разрешить"])
        self.assertEqual((d.programs.started, self.links()), ([], {}))
        d.keyboard.press("\r", ABI["INPUT_REPEATED"])                                   # Enter ещё держат с прошлого раза: это не ответ
        time.sleep(0.3)
        self.assertEqual(d.programs.started, [])
        d.keyboard.press("\r")
        self.started(SNAKE)
        self.linked(**{SNAKE: "games"})
        self.menu()
        d.click("Змейка")                                                               # знакомая: больше не спрашивают
        self.started(SNAKE, SNAKE)
        self.ask()
        self.started(SNAKE, SNAKE, SNAKE)

    def test_refused(self) -> None:
        d = self.start()
        self.ask()
        d.see(FIRST)
        d.click("Отмена")
        d.see(hidden=[FIRST])
        self.assertEqual((d.programs.started, self.links()), ([], {}))                  # не запустили — значит, и не решили
        self.ask()
        d.see(FIRST)
        d.click("Добавить в программы")                                                 # галочка снята — группы ни к чему
        d.see("Запустить", hidden=["Остальное"])
        d.click("Запустить")
        self.started(SNAKE)
        self.linked(**{SNAKE: "-"})
        self.ask()                                                                      # и больше не спросят
        self.started(SNAKE, SNAKE)
        self.menu()
        d.see("Консоль", hidden=["Змейка"])

    def test_not_started_is_not_added(self) -> None:
        d = self.start()
        d.programs.status = ABI["OS_E_NO_MEMORY"]
        self.ask()
        d.see(FIRST)
        d.keyboard.press("\r")
        d.see("Не хватает памяти")
        self.assertEqual(self.links(), {})

    def test_rights_in_the_same_window(self) -> None:
        d = self.start()
        d.programs.asks = "net files"
        self.ask()
        d.see(FIRST, "Просит разрешить:", "Доступ к сети:", "Добавить в программы", hidden=["выходить в сеть"])
        d.click("Инструменты")
        d.click("Запустить")
        self.started(SNAKE)
        self.assertEqual(len(d.programs.allowed), 1)
        self.linked(**{SNAKE: "tools"})

    def test_network_access(self) -> None:
        """Программе нужна сеть: насколько далеко её пускать, решают здесь же, и правило записано раньше, чем она запустится."""
        d = self.start()
        d.programs.asks = "net"
        self.ask()
        d.see(FIRST, "Доступ к сети:", "Интернет и домашняя сеть", "Только домашняя сеть", "Без сети", hidden=["Просит разрешить"])
        d.click("Только домашняя сеть")
        d.click("Запустить")
        self.started(SNAKE)
        rule = {key: value for key, (value, _) in d.settings.values.items() if key.startswith("net.access.")}
        self.assertEqual(list(rule.values()), [b"home"])
        d.programs.allowed.clear()                                                      # просит снова: выбор стоит на прежнем правиле
        self.ask()
        d.see("просит разрешения", "Доступ к сети:")
        d.click("Интернет и домашняя сеть")
        d.keyboard.press("\r")
        self.started(SNAKE, SNAKE)
        self.assertFalse([key for key in d.settings.values if key.startswith("net.access.")])   # можно всё — и настройки нет

    def test_own_group(self) -> None:
        d = self.start()
        self.ask()
        d.click("Новая группа…")
        d.see("Имя группы", hidden=["Остальное"])
        d.keyboard.press("\r")                                                          # без имени группы не бывает
        d.keyboard.type("  наши   гонкиъ")
        d.keyboard.press("\b")
        d.see("гонки")
        d.keyboard.press("\r")
        d.see("наши гонки", "Остальное")
        d.keyboard.press("\r")
        self.started(SNAKE)
        self.linked(**{SNAKE: "=наши гонки"})
        self.menu()
        d.see("наши гонки", "Змейка")                                                   # своя группа видна, даже если программа одна

    def test_name_of_a_theme(self) -> None:
        d = self.start()
        self.ask()
        d.click("Новая группа…")
        d.see("Имя группы")
        d.keyboard.type("ДЕМО\r")                                                       # такая группа уже есть
        d.see("Остальное")
        d.keyboard.press("\r")
        self.linked(**{SNAKE: "demo"})

    def test_modes(self) -> None:
        d = self.start(settings={"shell_newapps": "add"})
        self.ask()
        self.linked(**{SNAKE: "games"})
        d.settings.put("shell.app.1", None)
        d.settings.put("shell.newapps", "no")
        time.sleep(0.3)
        self.ask()
        self.started(SNAKE, SNAKE)
        time.sleep(0.2)
        self.assertEqual(self.links(), {})

    def test_usual_places_are_not_asked_about(self) -> None:
        d = self.start(evo={"APPS": {"Змейка.app": app("games")}})
        self.ask("/evo/APPS/Змейка.app")
        self.started("/evo/APPS/Змейка.app")
        self.linked(**{"/evo/APPS/Змейка.app": "games"})
        d.see(hidden=[FIRST])

    # ---- Группы ----

    def test_groups(self) -> None:
        d = self.start(evo={"APPS": many()})
        self.menu()
        d.see("Файлы", "Игры", "Игра 00", "Игра 07", hidden=["Последние"])
        self.assertLess(d.at("Файлы")[1], d.at("Игры")[1])
        d.click("Игры")                                                                 # свернули
        d.see("Музыка и видео", "Радио", "Остальное", hidden=["Игра 00"])
        self.wait(lambda: d.settings.text("shell.folded") == "games")
        d.keyboard.type("игра 03")                                                      # поиск видит и свёрнутое
        d.see("Игра 03", "Игра", hidden=["приложение"])                                 # справа — что это за программа
        d.keyboard.press("\r")
        self.started("/evo/APPS/Игра 03.app")
        self.menu()
        d.see("Последние", "Игра 03", hidden=["Игра 00"])
        d.click("Игры")
        d.see("Игра 00")
        self.wait(lambda: d.settings.text("shell.folded") is None)
        d.hand.to(640, 400)
        d.keyboard.move(wheel=-9)
        d.see("Нечто", hidden=["Wild Commander"])                                       # докрутили до конца

    def test_few_programs_have_no_groups(self) -> None:
        d = self.start(evo={"APPS": {"Б.app": app("media"), "А.app": app("tools")}}, settings=self.put())
        self.menu()
        d.see("А", "Б", "Змейка", hidden=["Инструменты", "Последние"])

    def test_menu_of_a_shortcut(self) -> None:
        d = self.start(settings=self.put())
        self.menu()
        d.click("Змейка", button=2)
        d.see("Запустить", "Показать в «Файлах»", "Перенести в группу…", "Убрать из «Пуска»", "Начните печатать")
        self.assertFalse(any(line.strip() in ("Пуск", "Win") for line in d.tang.lines()), d.tang.lines())   # в меню «Пуска» пункта «Пуск» нет
        d.click("Перенести в группу…")
        d.see("Группа для «Змейка»")
        d.click("Демо")
        self.linked(**{SNAKE: "demo"})
        d.see("Начните печатать", "Змейка", hidden=["Группа для"])                      # «Пуск» снова наверху
        d.click("Змейка", button=2)
        d.see("Перенести в группу…")
        d.keyboard.press("esc")
        d.see("Начните печатать", hidden=["Перенести в группу…"])
        d.click("Змейка", button=2)
        d.click("Показать в «Файлах»")
        self.wait(lambda: d.apps["files"].calls == ["где " + SNAKE])
        d.see(hidden=["Начните печатать"])
        self.menu()
        d.click("Змейка", button=2)
        d.click("Убрать из «Пуска»")
        d.see("Начните печатать", hidden=["Змейка"])
        self.linked(**{SNAKE: "-"})

    def test_menu_by_the_keyboard(self) -> None:
        d = self.start(settings=self.put())
        self.menu()
        d.see("Змейка")
        for _ in range(5):                                                              # Файлы, Консоль, Wild Commander, Музыка, Змейка
            d.keyboard.press("\t")
        d.keyboard.tell(ABI["INPUT_EV_KEY"], 1, ABI["INPUT_KEY_MENU"] | ABI["INPUT_PRESSED"], 0, 0)
        d.see("Перенести в группу…")
        d.keyboard.press("down")
        d.keyboard.press("\r")
        self.started(SNAKE)

    def test_own_group_changes(self) -> None:
        d = self.start(settings=self.put(group="=Гонки"))
        self.menu()
        d.click("Гонки", button=2)
        d.click("Переименовать…")
        d.see("Новое имя группы «Гонки»")
        d.keyboard.type(" 2\r")
        self.linked(**{SNAKE: "=Гонки 2"})
        d.click("Гонки 2")
        self.wait(lambda: d.settings.text("shell.folded") == "=Гонки 2")
        d.see(hidden=["Змейка"])
        d.click("Гонки 2", button=2)
        d.click("Распустить группу")
        self.linked(**{SNAKE: "games"})
        d.see("Змейка", hidden=["Гонки"])
        self.wait(lambda: d.settings.text("shell.folded") is None)

    def test_nothing_is_lost_when_not_saved(self) -> None:
        """Настройка не записалась: ни ярлыки, ни группа не пропадают и не делятся надвое, и об этом сказано."""
        racer, group, words = "/evo/GAMES/Байкер.app", "=Гонки", "Изменение не записалось"
        both = {SNAKE: group, racer: group}
        settings = self.put(group=group) | self.put(racer, group, number=2)
        d = self.start(evo={"GAMES": {"Змейка.app": app("games"), "Байкер.app": app("games")}, "NEW": {}}, settings=settings)
        for key, wanted in (("shell.app.2", both), (None, dict.fromkeys(both, "=Гонки 2"))):
            d.settings.refused = key
            self.menu()
            d.click("Гонки", button=2)
            d.click("Переименовать…")
            d.see("Новое имя группы «Гонки»")
            d.keyboard.type(" 2\r")
            if key:
                d.see(words)
                d.keyboard.press("esc")
                d.see(hidden=[words])
            self.linked(**wanted)
            d.keyboard.press("esc")
            d.see(hidden=["Начните печатать"])

    def test_moved_but_not_saved(self) -> None:
        d = self.start(evo={"GAMES": {}, "NEW": {"Змейка.app": app("games")}}, settings=self.put())
        d.settings.refused = "shell.app.1"
        self.ask("/evo/NEW/Змейка.app")
        d.see("Изменение не записалось")
        self.assertEqual(self.links(), {SNAKE: "games"})

    def test_group_on_the_panel(self) -> None:
        d = self.start(evo={"APPS": many()})
        self.menu()
        d.click("Игры", button=2)
        d.click("Поставить на панель")
        self.wait(lambda: d.settings.text("shell.pins") == "games")
        d.see("Начните печатать", hidden=["Поставить на панель"])
        d.keyboard.press("esc")
        d.see(hidden=["Начните печатать"])
        x = 6 + 40 + 4 + 4 + 4 + 40 + 4 + 40 + 4 + 20                                   # «Пуск», промежуток, «Файлы», «Консоль» — и она
        d.hand.click(x, 694)
        d.see("Игра 00", "Игра 09", hidden=["Нечто"])
        d.click("Игра 05")
        self.started("/evo/APPS/Игра 05.app")
        d.hand.click(x, 694, button=2)
        d.see("Показать программы", "Пуск")
        d.click("Убрать с панели")
        self.wait(lambda: d.settings.text("shell.pins") is None)

    def test_pinned_group_from_the_first_second(self) -> None:
        d = self.start(evo={"APPS": many()}, settings={"shell_pins": "games\n=Пустая", "shell_garden": "macos"})
        self.wait(lambda: any(path.endswith("APPS") for path in d.disks.lists))         # чтобы знать, кто в группе, диски смотрят сразу
        d.tang.settle()
        d.hand.click(760, 676)                                                          # последняя в доке
        d.see("Игра 00", "Игра 09")

    def test_layout_without_groups(self) -> None:
        d = self.start(evo={"APPS": many(), "my.txt": b"panel place=bottom long=yes\n  start\n  clock\n"}, settings={"shell_garden": "/evo/my.txt"})
        self.menu()
        d.click("Игры", button=2)
        d.see("Свернуть группу", hidden=["Поставить на панель"])                        # её там не было бы видно

    def test_menu_of_other_things_in_start(self) -> None:
        d = self.start(settings={"shell_folder": "/evo"}, evo={"Письмо.txt": b"x"})
        self.menu()
        d.click("Файлы", button=2)
        d.click("Открыть")
        self.wait(lambda: d.apps["files"].calls == [""])
        self.menu()
        d.click("Настройки")
        d.click("Мышь", button=2)
        d.click("Открыть")
        self.wait(lambda: d.apps["settings"].calls == ["mouse"])                        # та самая вкладка
        self.menu()
        d.keyboard.type("письмо")
        d.see("на рабочем столе")
        d.tang.settle()
        found = max(d.places("Письмо.txt"))                                             # левее — значок на столе
        d.hand.click(found[0] + 4, found[1] - 4, button=2)
        d.click("Показать в «Файлах»")
        self.wait(lambda: d.apps["files"].calls == ["", "где /evo/Письмо.txt"])

    # ---- Добавить самому ----

    def test_add(self) -> None:
        d = self.start()
        self.ask(code="SHELL_ADD")
        d.see("Добавить «Змейка» в программы", "Остальное")
        d.keyboard.press("\r")
        self.linked(**{SNAKE: "games"})
        d.see(hidden=["Добавить «Змейка»"])
        self.assertEqual(d.programs.started, [])
        self.ask(code="SHELL_ADD")                                                      # уже там — можно сменить группу
        d.see("Группа для «Змейка»")
        d.click("Инструменты")
        self.linked(**{SNAKE: "tools"})

    def test_add_from_files(self) -> None:
        d = self.start(real=RealDisks, extra=("explorer",))
        self.client.call(self.client.open("app.files"), ABI["APP_OPEN"], data=b"/evo/GAMES")
        d.click("Змейка", button=2)
        d.click("Добавить в программы")
        d.see("Добавить «Змейка» в программы")
        d.keyboard.press("\r")
        self.linked(**{SNAKE: "games"})

    def test_open_with(self) -> None:
        """«Открыть с помощью»: файл получает программа, которую выбрал человек, — путь файла уходит ей параметром запуска."""
        evo = {"GAMES": {"Змейка.app": app("games")}, "Письмо.txt": b"1"}
        d = self.start(evo=evo, settings=self.put(), real=RealDisks, extra=("explorer",))
        self.client.call(self.client.open("app.files"), ABI["APP_OPEN"], data=b"/evo")
        d.click("Письмо.txt", button=2)
        d.click("Открыть с помощью…")
        d.see("Змейка", hidden=["Обновить"])                                           # список программ встал на место меню
        d.click("Змейка")
        self.started(SNAKE + "\0/evo/Письмо.txt")                                       # после пути программы и нуля — путь файла
        d.see(hidden=["Змейка"])
        self.ask("/evo/Письмо.txt")                                                     # двойное нажатие на файл без своей программы — тот же вопрос
        d.see("Открыть с помощью", "Змейка")
        d.keyboard.press("esc")
        d.see(hidden=["Змейка"])
        self.assertEqual(len(self.d.programs.started), 1)

    def test_open_with_many(self) -> None:
        """Программ больше, чем строк в меню: до остальных ведёт последняя строка."""
        names = [f"Программа {number:02}" for number in range(1, 31)]
        links = {}
        for number, name in enumerate(names, 1):
            links |= self.put(f"/evo/GAMES/{name}.app", number=number)
        d = self.start(evo={"GAMES": {name + ".app": app("games") for name in names}, "Письмо.txt": b"1"}, settings=links)
        self.ask("/evo/Письмо.txt")
        seen = []
        for page in range(3):
            lines = " ".join(d.see("Открыть с помощью", "Ещё…") if page < 2 else d.see("Открыть с помощью", names[-1], hidden=["Ещё…"]))
            here = [name for name in names if name in lines]
            self.assertTrue(here and not set(here) & set(seen), (here, seen))
            seen += here
            if page < 2:
                d.click("Ещё…")
                d.see(hidden=[here[0]])
        self.assertEqual(sorted(seen), names)
        d.click(names[-1])
        self.started(f"/evo/GAMES/{names[-1]}.app\0/evo/Письмо.txt")

    def test_program_that_opens_its_files(self) -> None:
        """Программа сама говорит, какие файлы открывает. Двойной щелчок по такому файлу запускает её, а о прочих спрашивают, как и раньше."""
        texts = app("documents", "texts", papers="title Тексты\ntitle.en Texts\nopens docx rtf")
        d = self.start(evo={"Отчёт.DOCX": b"PK", "Письмо.rtf": b"{\\rtf1", "Снимок.xyz": b"1"}, sys={"SYSTEM31": {"APPS": {"Texts.app": texts}}})
        path = "/sys/SYSTEM31/APPS/Texts.app"
        self.ask("/evo/Отчёт.DOCX")
        self.started(path + "\0/evo/Отчёт.DOCX")
        self.ask("/evo/Письмо.rtf")
        self.started(path + "\0/evo/Отчёт.DOCX", path + "\0/evo/Письмо.rtf")
        self.ask("/evo/Снимок.xyz")
        d.see("Открыть с помощью", "Тексты")
        d.keyboard.press("esc")
        d.disks.volumes["sys"]["SYSTEM31"]["APPS"].clear()                              # программу убрали — её больше не зовут
        self.ask("/evo/Отчёт.DOCX")
        d.see("Открыть с помощью")
        self.assertEqual(len(d.programs.started), 2)

    def test_programs_of_the_os(self) -> None:
        """Программы самой ОС лежат на её диске, в SYSTEM31/APPS. «Тексты» видны в «Пуске» под именем на языке человека и в «Открыть с
        помощью»; у «Музыки» плитка одна, у «Просмотра» её нет: их открывает сама оболочка. О первом запуске не спрашивают, ярлыка нет."""
        texts = "/sys/SYSTEM31/APPS/Texts.app"
        own = {"SYSTEM31": {"APPS": {"Texts.app": app("documents", "texts", papers="title Тексты\ntitle.en Texts\ntags документ, редактор\ngenre text-editor"), "Music.app": app("media", "music"), "Viewer.app": app("pictures", "viewer")}}}
        d = self.start(evo={"Письмо.txt": b"1"}, sys=own)
        self.menu()
        d.see("Тексты", "Музыка", "Файлы", hidden=["Texts", "Music", "Viewer"])
        d.keyboard.type("текст")                                                        # и поиск знает её по имени на языке человека
        d.see("Тексты", "Документы · текстовый редактор", hidden=["Файлы"])
        d.keyboard.press("\r")
        self.started(texts)
        d.see(hidden=["запускается в первый раз", "Начните печатать"])
        self.assertEqual(self.links(), {})
        self.ask("/evo/Письмо.txt")                                                     # файл без своей программы: чем открыть?
        d.see("Открыть с помощью", "Тексты", hidden=["Texts", "Music", "Viewer"])
        d.click("Тексты")
        self.started(texts, texts + "\0/evo/Письмо.txt")
        self.ask("/sys/SYSTEM31/APPS/Viewer.app")                                       # «Просмотр» выбрали в списке программ «Файлов»
        self.started(texts, texts + "\0/evo/Письмо.txt", "/sys/SYSTEM31/APPS/Viewer.app")
        d.see(hidden=["запускается в первый раз"])
        self.assertEqual(self.links(), {})

    def test_long_name_of_the_chosen_icon(self) -> None:
        """Подсказки выключены: длинное имя выделенного значка видно целиком — одной строкой, которая растёт от края экрана."""
        long = "Reamonn - Supergirl + - FTView 512x288 24p 32 kHz.avi"
        d = self.start(settings={"shell_folder": "/evo", "shell_hints": "no"}, evo={long: b"x"})
        d.see("Reamonn")
        self.assertFalse(any("32 kHz.avi" in line for line in d.tang.lines()))            # под значком имя обрезано
        d.click("Reamonn")
        d.see(long)                                                                     # выделили — имя целиком
        self.assertGreaterEqual(d.at(long)[0], 8)                                       # значок у левого края: строка растёт вправо
        d.click("24.12.2026")                                                           # нажали на другое — выделение снято, имя снова короткое
        d.see("Reamonn", hidden=["32 kHz.avi"])

    def test_add_from_the_desktop(self) -> None:
        d = self.start(settings={"shell_folder": "/evo/GAMES"})
        d.click("Змейка", button=2)
        d.click("Добавить в программы")
        d.see("Добавить «Змейка» в программы")

    # ---- Пропала ----

    def lose(self, to: dict | None = None, **more) -> Desk:
        """Программа была в GAMES, теперь её там нет; to — что лежит на карте вместо этого."""
        d = self.start(evo={"GAMES": {}} | (to or {}), settings=self.put(), **more)
        self.menu()
        d.click("Змейка")
        return d

    def test_lost_and_forgotten(self) -> None:
        d = self.lose()
        d.see("«Змейка» здесь больше нет", "Было здесь: Карта Evo › GAMES", "Найти на дисках", "Удалить ярлык", "Отмена")
        d.click("Отмена")
        d.see(hidden=["больше нет"])
        self.linked(**{SNAKE: "games"})
        self.menu()
        d.see("Змейка", "не найдено")
        d.click("Змейка")
        d.click("Удалить ярлык")
        self.linked()
        self.assertEqual(d.programs.started, [])

    def test_lost_nearby(self) -> None:
        d = self.lose({"APPS": {"Змейка.app": app("games")}})                           # лежит в обычном месте: спрашивать не о чем
        self.started("/evo/APPS/Змейка.app")
        self.linked(**{"/evo/APPS/Змейка.app": "games"})
        d.see(hidden=["больше нет"])

    def test_hunt(self) -> None:
        d = self.lose({"Разное": {"Старое": {"Змея.app": app("games", "Змейка")}}, "Кино": {f"Папка {n}": {} for n in range(20)}})
        d.click("Найти на дисках")
        new = "/evo/Разное/Старое/Змея.app"                                             # узнали и под другим именем
        self.started(new)
        self.linked(**{new: "games"})

    def test_hunt_another_version(self) -> None:
        d = self.lose({"NEW": {"Змейка.app": app("games", version=0x20100)}})
        d.click("Найти на дисках")
        d.see("Вот что нашлось", "Карта Evo › NEW", "другая версия: 2.1.0")
        self.assertEqual(d.programs.started, [])
        d.click("Карта Evo › NEW")
        self.started("/evo/NEW/Змейка.app")
        self.linked(**{"/evo/NEW/Змейка.app": "games"})

    def test_hunt_several(self) -> None:
        d = self.lose({"A": {"Змейка.app": app("games")}}, usb1={"B": {"Змейка.app": app("games")}})
        d.click("Найти на дисках")
        d.see("Вот что нашлось", "Карта Evo › A", "usb1 › B", "та же самая")
        d.click("usb1 › B")
        self.started("/usb1/B/Змейка.app")

    def test_hunt_finds_nothing(self) -> None:
        d = self.lose({"A": {"Чужая.app": app("games")}})
        d.click("Найти на дисках")
        d.see("Ни на одном диске её нет")
        self.assertFalse([path for path in d.programs.looked if "Чужая" in path])       # чужие программы целиком не читаем
        d.click("Удалить ярлык")
        self.linked()

    def test_hunt_is_stopped(self) -> None:
        d = self.lose({f"Папка {n}": {f"Внутри {m}": {} for m in range(40)} for n in range(40)})
        d.click("Найти на дисках")
        d.see("Поиск программы «Змейка»")
        d.click("Отмена")
        d.see(hidden=["Поиск программы"])
        time.sleep(0.2)
        before = len(d.disks.lists)
        time.sleep(0.5)
        self.assertLessEqual(len(d.disks.lists), before + 1)                            # и диски в покое

    def test_moved_and_started_from_files(self) -> None:
        d = self.start(evo={"GAMES": {}, "NEW": {"Змейка.app": app("games")}}, settings=self.put())
        self.ask("/evo/NEW/Змейка.app")                                                 # та же программа, только переехала: спрашивать не о чем
        self.started("/evo/NEW/Змейка.app")
        self.linked(**{"/evo/NEW/Змейка.app": "games"})
        d.see(hidden=[FIRST])

    def test_moved_with_a_file(self) -> None:
        """Открывали файл, а программа тем временем переехала: на новом месте она открывает его же, хотя сперва спросила о записях."""
        evo = {"GAMES": {"data": {"Змейка": {"рекорды.txt": b"100"}}}, "APPS": {"Змейка.app": app("games")}, "Письмо.xyz": b"1"}
        d = self.start(evo=evo, settings=self.put(), real=RealDisks)
        self.ask("/evo/Письмо.xyz")
        d.see("Открыть с помощью", "Змейка")
        d.click("Змейка")
        d.see("Записи «Змейка» остались на прежнем месте")
        d.click("Не переносить")
        self.started("/evo/APPS/Змейка.app\0/evo/Письмо.xyz")
        self.linked(**{"/evo/APPS/Змейка.app": "games"})

    def test_moved_but_not_wanted_in_start(self) -> None:
        d = self.start(evo={"GAMES": {}, "NEW": {"Змейка.app": app("games")}}, settings=self.put(group="-"))
        self.ask("/evo/NEW/Змейка.app")                                                 # из «Пуска» её убрали — и на новом месте не вернётся
        self.started("/evo/NEW/Змейка.app")
        self.linked(**{"/evo/NEW/Змейка.app": "-"})
        d.see(hidden=[FIRST])

    def test_copy_is_known(self) -> None:
        d = self.start(evo={"GAMES": {"Змейка.app": app("games")}, "NEW": {"Змейка.app": app("games")}}, settings=self.put())
        self.ask("/evo/NEW/Змейка.app")
        self.started("/evo/NEW/Змейка.app")
        self.linked(**{SNAKE: "games"})
        d.see(hidden=[FIRST])

    def test_disk_is_out(self) -> None:
        d = self.start(settings=self.put("/usb1/Змейка.app"), usb1={"Змейка.app": app("games")})
        self.menu()
        d.see("Змейка", hidden=["нет диска"])
        d.disks.states["usb1"] = ABI["FILES_VOLUME_EMPTY"]
        d.see("Змейка", "нет диска")                                                    # «Пуск» открыт — видно сразу
        d.click("Змейка")
        d.see("Диска с «Змейка» нет на месте", "Вставьте диск", "Найти на дисках", hidden=["Удалить ярлык"])
        d.disks.states["usb1"] = ABI["FILES_VOLUME_READY"]
        self.started("/usb1/Змейка.app")                                                # вставили — запустилась сама
        d.see(hidden=["Вставьте диск"])

    # ---- Записи ----

    def records(self, to: str, **disks) -> Desk:
        d = self.start(evo={"GAMES": {"data": {"Змейка": {"рекорды.txt": b"100", "игры": {"1.sav": b"x" * 9000}}}}} | disks.pop("evo", {}), settings=self.put(), real=RealDisks, **disks)
        self.menu()
        d.click("Змейка")
        d.see("Записи «Змейка» остались на прежнем месте", "Карта Evo › GAMES")
        self.assertEqual(d.programs.started, [])
        self.linked(**{SNAKE: "games"})                                                 # о записях ещё не решено — и ярлык на прежнем месте
        return d

    def test_records_are_not_forgotten(self) -> None:
        """Закрыли вопрос о записях — в другой раз ОС спросит снова: ярлык переезжает последним."""
        d = self.records("/evo/APPS", evo={"APPS": {"Змейка.app": app("games")}})
        d.keyboard.press("esc")
        d.see(hidden=["остались на прежнем месте"])
        self.linked(**{SNAKE: "games"})
        self.menu()
        d.click("Змейка")
        d.see("Записи «Змейка» остались на прежнем месте")
        d.click("Не переносить")
        self.started("/evo/APPS/Змейка.app")
        self.linked(**{"/evo/APPS/Змейка.app": "games"})

    def test_records_on_the_same_disk(self) -> None:
        d = self.records("/evo/APPS", evo={"APPS": {"Змейка.app": app("games")}})
        d.tang.settle()
        d.hand.click(*d.places("Перенести")[-1])                                        # кнопка — ниже вопроса
        self.started("/evo/APPS/Змейка.app")
        self.assertEqual(d.disks.app.get("/evo/APPS/data/Змейка/игры/1.sav"), b"x" * 9000)
        self.assertNotIn("Змейка", d.disks.app.list("/evo/GAMES/data"))

    def test_records_on_another_disk(self) -> None:
        d = self.records("/usb1/APPS", usb1={"APPS": {"Змейка.app": app("games")}})
        d.keyboard.press("\r")
        self.started("/usb1/APPS/Змейка.app")
        self.assertEqual(d.disks.app.get("/usb1/APPS/data/Змейка/рекорды.txt"), b"100")
        self.assertEqual(d.disks.app.get("/usb1/APPS/data/Змейка/игры/1.sav"), b"x" * 9000)
        self.assertNotIn("Змейка", d.disks.app.list("/evo/GAMES/data"))

    def test_records_stay(self) -> None:
        d = self.records("/evo/APPS", evo={"APPS": {"Змейка.app": app("games")}})
        d.click("Не переносить")
        self.started("/evo/APPS/Змейка.app")
        self.assertEqual(d.disks.app.get("/evo/GAMES/data/Змейка/рекорды.txt"), b"100")


assert "\t" in KEYS and "esc" in KEYS

if __name__ == "__main__":
    unittest.main()
