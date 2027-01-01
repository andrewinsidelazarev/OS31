"""Категории и жанры программ: «Пуск», его вкладка «Библиотека», поиск по дискам и вопрос «Категория» в «Файлах». Служба library здесь настоящая."""
import time

from test_shelf import ShelfCase                                                        # noqa: I001 — он добавляет пути к остальным

import host
from disks import RealDisks
from fakes_shell import app
from host import ABI

APPS = {"Snake.app": app("games", papers="title Змейка\ntitle.en Snake\ntags удав\ngenre arcade"), "Texts.app": app("documents", papers="title Тексты\ntitle.en Texts\ngenre text-editor"),
        "Calc.app": app("tools", papers="title Калькулятор\ntitle.en Calculator")}
GAMES = {name: b"e" * 3000 for name in ("Elite.spg", "Dizzy.trd", "Chaos.scl", "Dune II.spg")}


class CategoriesTest(ShelfCase):
    def begin(self, links: tuple = ("Elite.spg",), **more):
        marks = {f"shell_app_{number}": "\n".join((f"/evo/GAMES/{name}", "games", "00" * 32, "", "")) for number, name in enumerate(links, 1)}
        d = self.start(evo={"APPS": APPS, "GAMES": GAMES, "DEMO": {"Shock.spg": b"x", "Fort.app": app("games", papers="title Форт\ntitle.en Fort")}, "Docs": {"a.txt": b"1"}}, settings=marks | more, real=RealDisks, extra=("clipboard", "formats", "library", "explorer"))
        return d

    def say(self, path: str, theme: str) -> None:
        """Слово человека о папке или игре — как из вопроса «Категория»."""
        speaker = host.Client("speaker", host.PROGRAM, "files files.write")
        self.addCleanup(speaker.stop)
        speaker.call(speaker.open("library"), ABI["LIBRARY_THEME"], 0, data=path.encode() + b"\0" + theme.encode())

    def files(self, path: str) -> None:
        self.client.call(self.client.open("app.files"), ABI["APP_OPEN"], data=path.encode())

    def test_search_on_disks(self) -> None:
        """Ищут по имени на любом языке, по тегам, по категории и жанру; игры, которых в «Пуске» нет, — ниже, с местом на диске."""
        d = self.begin()
        self.say("/evo/GAMES", "games/strategy")
        self.menu()
        d.keyboard.type("страт")
        d.see("В Пуске", "Elite", "Игра Evo · стратегия", "На дисках · ещё 3", "Chaos", "Dune II", "Карта Evo / GAMES", hidden=["Змейка", "Shock"])
        for _ in range(5):
            d.keyboard.press("\b")
        d.keyboard.type("удав")                                                         # тег
        d.see("Змейка", "Игра · аркада", hidden=["Elite", "На дисках"])
        for _ in range(4):
            d.keyboard.press("\b")
        d.keyboard.type("терминал")                                                     # и у программ самой ОС есть теги
        d.see("Консоль", hidden=["Змейка"])
        for _ in range(8):
            d.keyboard.press("\b")
        d.keyboard.type("fort")                                                         # имя на другом языке тоже подходит
        d.see("На дисках · 1", "Форт", "Карта Evo / DEMO", hidden=["В Пуске"])
        d.keyboard.press("\r")
        d.see("«Форт» запускается в первый раз", "Игры")

    def test_library_page(self) -> None:
        d = self.begin()
        self.say("/evo/GAMES", "games")
        self.menu()
        d.see("Программы", "Открытые", "Библиотека", "Настройки", "Esc", hidden=["Enter"])
        x = [d.at(name)[0] for name in ("Открытые", "Библиотека", "Настройки")]
        self.assertEqual(x, sorted(x))
        d.click("Библиотека")
        d.see("Приложения OS31", "Программы Evo", "По категориям", "Игры", "Демо", "Остальное", "Документы")
        self.wait(lambda: any(line.split()[-4:-3] == ["4"] and line.split()[-1] == "5" for line in d.tang.lines() if "Приложения OS31" in line))
        d.click("Игры")
        d.see("По категориям", "Игры", "Все", "Аркады", "Без жанра", "Программ", hidden=["Изменён", "Начните печатать"])

    def test_all_link_and_hint(self) -> None:
        many = {f"shell_app_{number}": "\n".join((f"/evo/GAMES/{name}", "games", "00" * 32, "", "")) for number, name in enumerate(("Elite.spg", "Dizzy.trd"), 1)}
        d = self.start(evo={"APPS": APPS | {f"Tool {n}.app": app("tools") for n in range(7)}, "GAMES": GAMES}, settings=many, real=RealDisks, extra=("clipboard", "formats", "library", "explorer"))
        self.say("/evo/GAMES", "games/strategy")
        self.menu()
        d.see("Игры", "Все · 5", "Dizzy", "Змейка", hidden=["Evo"])                               # четыре игры Evo и «Змейка», а здесь их три
        x, y = d.at("Dizzy")
        d.hand.to(x + 10, y - 20)
        d.see("Игра · стратегия", "Программа Evo · дискета TRD", "Карта Evo / GAMES")
        d.click("Все · 5")
        d.see("По категориям", "Стратегии", "Аркады", hidden=["Начните печатать"])

    def test_category_of_a_game(self) -> None:
        d = self.begin()
        self.files("/evo/GAMES")
        d.click("Dizzy.trd", button=2)
        d.click("Категория…")
        d.see("Категория: Dizzy.trd", "Программа Evo · TRD", "Остальное", "Не указан", "ОС запомнит выбор сама. Файл не меняется.")
        d.click("Остальное")
        d.see("Демо", "Инструменты")
        d.click("Игры")
        d.see("Игры", "Не указан", hidden=["Инструменты"])
        d.click("Не указан")
        d.click("Приключения")
        d.see("Приключения", "Сохранить", hidden=["Гонки"])
        d.click("Сохранить")
        d.see("Dizzy.trd", hidden=["Сохранить"])
        self.files("/programs/Categories/Games/Adventure")
        d.see("Приключения", "Dizzy.trd", "Система", "Evo · TRD", hidden=["Elite"])

    def test_category_of_a_folder(self) -> None:
        d = self.begin()
        self.files("/evo")
        d.click("GAMES", button=2)
        d.click("Категория…")
        d.see("Категория: папка GAMES", "Программ Evo: 4", "Для всех программ в папке: 4", "Файлы не меняются")
        d.click("Остальное")
        d.see("Инструменты")
        d.click("Игры")
        d.see("Игры", hidden=["Инструменты"])
        d.keyboard.press("\r")                                                          # Enter — «Сохранить»
        d.see("GAMES", hidden=["Сохранить"])
        self.files("/programs/Evo")
        d.see("Все", "Игры", "Остальное", "Программ")
        self.files("/programs/OS31")
        d.see("Змейка", "Тексты", "Калькулятор", "OS31", "Система", hidden=["Snake"])
        self.files("/evo")
        d.click("Docs", button=2)
        d.click("Категория…")
        d.see("В этой папке нет программ")
        time.sleep(0.2)
