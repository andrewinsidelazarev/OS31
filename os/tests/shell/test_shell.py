"""Рабочий стол: настоящие службы shell и screen; Tang, Evo, мышь, клавиатура, диски и Wi-Fi — заменители."""
import re
import sys
import threading
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "terminal"), str(HERE.parent / "screen"), str(HERE)]

import formatbench                                                                      # noqa: E402
import host                                                                             # noqa: E402
from fakes import Clock, Settings                                                       # noqa: E402
from fakes_preferences import Audio, Bluetooth, Update, Weather                         # noqa: E402
from fakes_shell import App, Commander, Disks, Evorun, Library, Net, Programs, Share, Wifi, app  # noqa: E402
from host import ABI, Module                                                            # noqa: E402
from tang import Tang                                                                   # noqa: E402
from test_screen import Hand                                                            # noqa: E402
from test_terminal import Evo, Keyboard                                                 # noqa: E402

NOW = 1798117440 - 1798117440 % 60 + 5                                                  # 24 декабря 2026 года, секунда шестая
SHELL = host.OS_ROOT / "modules" / "shell"


class Desk:
    """Стол целиком: с ним работает и проверка, и рисовальщик картинок."""

    def __init__(self, settings: dict | None = None, disks: dict | None = None, extra=(), now: int = NOW, real=None, own: dict | None = None, more=(),
                 boot: int = ABI["EVO_SD"], pictures: bool | tuple = False) -> None:
        """pictures — на диске ОС лежат модули форматов: без них ни одна картинка не открывается (обои, просмотр). True — модули
        картинок; можно назвать и свои: (*formatbench.PICTURES, "plain")."""
        own = own or {}                                                                 # свои заменители вместо обычных: clock, keyboard, programs
        self.tang, self.keyboard = Tang(), own.get("keyboard") or Keyboard()
        # Диск ОС проверкам удобен: он есть и без Evo. Сама ОС его не показывает: explorer_system=None — как у человека.
        chosen = {"shell_language": "ru", "explorer_system": "yes"} | (settings or {})
        self.settings = Settings(**{key: value for key, value in chosen.items() if value is not None})
        if hasattr(self.keyboard, "settings"):
            self.keyboard.settings = self.settings                                      # раскладки она берёт из настроек, а спросят её сразу
        given = disks if disks is not None else {"sys": {}, "evo": {"GAMES": {}}}
        modules = formatbench.PICTURES if pictures is True else tuple(pictures or ())
        if modules and not real:
            given = given | {"sys": given.get("sys", {}) | formatbench.tree(*modules)}
        self.disks = (real or Disks)(**given)
        if modules and real:
            formatbench.write(self.disks.app, *modules)
        self.runner = formatbench.Runner(*modules) if modules else None                  # вместо ядра запускает модули форматов
        self.clock, self.programs, self.commander = own.get("clock") or Clock(now), own.get("programs") or Programs(), Commander()
        self.evorun = Evorun()
        self.evorun.disks = self.disks
        self.programs.disks = self.disks                                                # какие приложения где лежат, видно по дискам
        self.wifi = Wifi(("Дом", "secret", -50), ("Кафе", "", -70), ("Сосед", "x", -80))
        self.net, self.shares = own.get("net") or Net(), {name: Share(name, self.settings) for name in ("smb", "ftp")}
        self.apps = {name: App(name, module) for name, module in (("files", "explorer"), ("console", "console"), ("settings", "preferences")) if module not in extra}
        width = 1280 * int((settings or {}).get("screen_size", 100)) // 100
        self.hand = Hand(self.keyboard, width, width * 9 // 16)
        self.parts = [self.tang, Evo(tang=self.tang, boot=boot), self.keyboard, self.settings, self.disks, self.clock, self.programs, self.evorun, self.commander, self.wifi, self.net, *self.shares.values(), *self.apps.values(), *more,
                      *([self.runner] if self.runner else []), Module("screen"), Module("formats"), Module("shell"), *map(Module, extra)]

    def stop(self) -> None:
        for part in reversed(self.parts):
            part.stop()

    def see(self, *shown: str, hidden=(), timeout: float = 8) -> list[str]:
        """Дождаться, пока на экране будет всё из shown и ничего из hidden."""
        end = time.monotonic() + timeout
        while True:
            lines = self.tang.lines()
            if all(any(s in r for r in lines) for s in shown) and not any(s in r for r in lines for s in hidden):
                break
            if time.monotonic() > end:
                raise AssertionError(f"ждали {shown}, без {hidden}; на экране: {lines}; {self.tang.failure}")
            time.sleep(0.01)
        assert not self.tang.error and not self.tang.overflow, self.tang.failure
        return lines

    def reads(self, text: str, shown: bool = True, timeout: float = 8) -> None:
        """Дождаться крупного заголовка плашки — или пока его не станет. В крупном шрифте промежутки между буквами проверка принимает за пробелы,
        поэтому сравниваем без них."""
        end, bare = time.monotonic() + timeout, text.replace(" ", "")
        while any(bare in line.replace(" ", "") for line in self.tang.lines()) != shown:
            if time.monotonic() > end:
                raise AssertionError(f"{'ждали' if shown else 'не ушёл'} заголовок {text!r}; на экране: {self.tang.lines()}; {self.tang.failure}")
            time.sleep(0.01)

    def at(self, text: str) -> tuple[int, int]:
        while True:
            self.see(text)
            self.tang.settle(1)
            place = self.tang.where(text)
            time.sleep(0.05)
            if place and place == self.tang.where(text):                                # текст мог уйти или ещё ехать вместе с окном
                return place[0] + 4, place[1] - 4

    def click(self, text: str, button: int = 1) -> None:
        self.hand.click(*self.at(text), button=button)

    def places(self, text: str) -> list:
        found = []
        for row in self.tang.rows():
            line = "".join(letter for _, _, letter in row)
            at = line.find(text)
            while at >= 0:
                found.append(row[at][:2])
                at = line.find(text, at + 1)
        return found


class ShellTest(unittest.TestCase):
    def setUp(self) -> None:
        host.forget()

    def start(self, **how) -> Desk:
        self.desk = Desk(**how)
        self.addCleanup(self.desk.stop)
        self.desk.see("English" if (how.get("settings") or {}).get("shell_language") == "" else ":")
        return self.desk

    def wait(self, what, timeout: float = 5) -> None:
        end = time.monotonic() + timeout
        while not what():
            self.assertLess(time.monotonic(), end, self.desk.tang.lines())
            time.sleep(0.01)

    def test_network_transfer(self) -> None:
        d = self.start()
        self.wait(lambda: d.net.port)
        d.net.flow(1, "Отчёт за декабрь.docx", 0.1, 3, ms=600)
        d.net.flow(2, "радио", 9, 0, state="STREAM", client="music")                    # у радио нет конца, а о мелочи говорить рано
        time.sleep(0.8)
        self.assertFalse(d.places("Отчёт") or d.places("радио"))
        d.net.flow(1, "Отчёт за декабрь.docx", 1.27, 3, speed=1.6, ms=2100, tell=False)  # дальше оболочка спрашивает сама
        d.see("Отчёт за декабрь.docx", "42 %", "SMB · от 192.168.1.23", "1,6 МБ/с")
        d.net.flow(3, "Архив.zip", 68, 100, way="GOES", client="ftp")
        d.see("68 %", "FTP · на 192.168.1.23")
        d.net.flow(4, "OS31 0.3.5", 1, 4, client="update", host="example.org")
        d.see("Обновление · от example.org", "25 %")
        d.net.flow(5, "", 3.2, 0, client="сама", peer=(10, 0, 0, 7))
        d.see("и ещё 1", hidden=["Приём данных"])
        d.net.flow(3, state=None)                                                       # молча пропала: ни «готово», ни обрыва
        d.see("Приём данных", "3,2 МБ", "сама · от 10.0.0.7", hidden=["Архив.zip", "и ещё"])
        d.net.flow(1, "Отчёт за декабрь.docx", 3, 3, state="DONE")
        d.see("готово")
        d.see("25 %", hidden=["Отчёт", "готово"])                                       # повисело и ушло
        d.net.flow(4, "OS31 0.3.5", 2, 4, state="BROKEN", client="update", host="example.org")
        d.see("связь прервана", "50 %")
        d.net.flow(5, state=None)
        d.net.flow(4, state=None)
        time.sleep(2.5)
        d.see("связь прервана")                                                         # об обрыве человек узнает, когда посмотрит
        asked = d.net.asked
        time.sleep(1.2)
        self.assertLessEqual(d.net.asked - asked, 1)                                    # передач нет — и спрашивать незачем

    def test_transfer_is_hidden_and_shown_again(self) -> None:
        d = self.start()
        self.wait(lambda: d.net.port)
        d.net.flow(1, "film.avi", 30, 100)
        x, y = d.at("film.avi")
        d.see("film.avi", "30 %")
        d.hand.to(1244, y)                                                              # крестик виден всегда, число — левее него
        d.see("30 %", "Скрыть. Передача продолжится")
        d.hand.click(1244, y)
        d.see(":", hidden=["film.avi"])
        d.net.flow(2, "другой.avi", 30, 100)                                            # следующий файл той же папки
        time.sleep(0.8)
        self.assertFalse(d.places("другой.avi"))
        d.hand.to(1126, 694)                                                            # стрелка слева от значка сети
        d.see("Показать передачу по сети")
        d.hand.click(1126, 694)
        d.see("film.avi", "другой.avi")
        d.click("другой.avi", button=2)
        d.click("Скрыть. Передача продолжится")
        d.see(":", hidden=["film.avi", "Скрыть"])

    def test_failed_transfer_says_why_and_closes(self) -> None:
        """Не хватило места — так и сказано, а не «связь прервана»; кончившееся крестик не прячет, а закрывает."""
        d = self.start()
        self.wait(lambda: d.net.port)
        d.net.flow(1, "OS31 0.3.5", 30, 100, client="update")
        x, y = d.at("OS31 0.3.5")
        d.net.flow(1, "OS31 0.3.5", 90, 100, state="FULL", client="update")
        d.see("нет места на диске", "90 %", hidden=["связь прервана"])
        d.hand.to(1244, y)
        d.see("Закрыть", hidden=["Скрыть"])
        d.hand.click(1244, y)
        d.see(":", hidden=["OS31 0.3.5", "Закрыть"])
        d.net.flow(2, "Отчёт.docx", 30, 100)
        d.see("30 %")
        d.net.flow(2, "Отчёт.docx", 40, 100, state="FAILED")
        d.see("не удалось", "40 %")

    def test_program_is_not_let_into_the_network(self) -> None:
        """Об отказе говорят один раз и сразу дают разрешить: ровно то, чего не хватило."""
        d = self.start(settings={"net_access_weather": "none", "net_access_.radio": "home"})
        self.wait(lambda: d.net.port)
        d.net.block("Radio", "station.example.org")
        d.see("Radio", "Интернет закрыт · station.example.org", "Разрешить")
        d.net.block("weather", peer=(192, 168, 1, 5), wanted="HOME")                    # второе ждёт, пока уйдёт первое
        time.sleep(0.5)
        self.assertFalse(d.places("Погода"))
        d.click("Разрешить")
        d.see("Погода", "Сеть закрыта · 192.168.1.5", hidden=["Radio"])
        self.assertIsNone(d.settings.text("net.access..radio"))
        d.click("Разрешить")
        d.see(":", hidden=["Сеть закрыта"])
        self.assertEqual(d.settings.text("net.access.weather"), "home")                 # домой просилась — дома и пустили
        d.net.block("weather", "api.example.org")
        d.see("Интернет закрыт · api.example.org")
        x, y = d.at("Погода")
        d.hand.click(1256 - 12, y)                                                      # крестик
        d.see(":", hidden=["Интернет закрыт"])
        d.net.block("weather", "api.example.org")
        time.sleep(0.6)
        self.assertFalse(d.places("Интернет закрыт"))                                   # уже сказали
        d.settings.put("net.access.weather", "none")
        d.net.block("weather", "api.example.org")
        d.see("Интернет закрыт")                                                        # правило сменили — это снова новость
        d.click("Погода", button=2)
        d.see("Скрыть", "Доступ к сети в «Настройках»")
        d.click("Скрыть")
        d.see(":", hidden=["Интернет закрыт", "Скрыть"])

    def test_refusal_stands_above_the_transfer(self) -> None:
        d = self.start(settings={"net_access_.radio": "none"})
        self.wait(lambda: d.net.port)
        d.net.block("Radio", wanted="HOME")
        d.see("Сеть закрыта")
        alone = d.at("Сеть закрыта")[1]
        d.net.flow(1, "film.avi", 30, 100)
        d.see("film.avi")
        self.assertLess(d.at("Сеть закрыта")[1], alone - 90)
        d.net.flow(1, state=None)
        d.see(":", hidden=["film.avi"])
        self.assertEqual(d.at("Сеть закрыта")[1], alone)
        d.see(":", hidden=["Сеть закрыта"], timeout=20)                                 # постояло и ушло само

    def test_system_disk_is_hidden(self) -> None:
        d = self.start(settings={"explorer_system": None})
        d.see("Карта Evo", hidden=["Диск ОС"])
        d.settings.put("explorer.system", "yes")
        d.see("Карта Evo", "Диск ОС")
        d.settings.put("explorer.system", None)
        d.see("Карта Evo", hidden=["Диск ОС"])

    def test_evo_disks_are_named_by_what_they_are(self) -> None:
        """Загрузочный диск — всегда /evo, поэтому карта это или жёсткий диск, видно только по устройству."""
        disks = {name: {} for name in ("evo", "evo_p2", "evo_sd1", "evo_sd2", "evo_nemo2", "evo_smuc1", "evo_smuc2_p3", "tang")}
        d = self.start(disks=disks, boot=ABI["EVO_NEMO_MASTER"])
        lines = " ".join(d.see("Nemo HDD", "Master", "Slave", "SMUC HDD", "Карта Evo 2", "раздел 2", "раздел 3", "Карта Tang"))
        found = [lines.count(name) for name in ("Nemo HDD", "SMUC HDD", "Master", "Slave", "Карта Evo", "раздел", "evo-", "…")]
        self.assertEqual(found, [3, 2, 3, 2, 2, 2, 0, 0], lines)                        # подписи — в две строки, но целиком

    def test_windows_layout(self) -> None:
        d = self.start()
        lines = d.see("Диск ОС", "Карта Evo", "24.12.2026")
        self.assertTrue(any(re.fullmatch(r"\d+:\d\d", r) for r in lines), lines)
        x, y = d.at("24.12.2026")
        self.assertTrue(x > 1150 and y > 680, (x, y))                                   # часы — внизу справа
        self.assertEqual(d.at("Диск ОС")[0] < 120, True)
        self.assertEqual(self.room(d), (0, 0, 1280, 668))                               # окна кончаются у панели

    def room(self, d: Desk) -> tuple:
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        at, size = client.call(client.open("screen"), ABI["SCREEN_ROOM"])[0][:2]
        return at & 0xFFFF, at >> 16, size & 0xFFFF, size >> 16

    def test_other_layouts(self) -> None:
        d = self.start(settings={"shell_garden": "macos"})
        d.see("чт, 24 декабря", "Диск ОС")
        self.assertTrue(d.at("чт, 24 декабря")[1] < 34)                                 # часы — сверху
        self.assertTrue(d.at("Диск ОС")[0] > 1100)                                      # значки — справа
        top, bottom = self.room(d)[1], sum(self.room(d)[1::2])
        self.assertTrue(top == 34 and 600 < bottom < 660, self.room(d))                 # полоса — ровно 34, как названа в схеме
        d.settings.put("shell.garden", "free")
        d.see("четверг, 24 декабря 2026")
        self.assertEqual(self.room(d), (0, 0, 1280, 720))
        d.settings.put("shell.garden", "/evo/none.txt")                                 # такого файла нет — обычный сад
        d.see("24.12.2026")

    def test_windows_cover_the_widgets_without_panels(self) -> None:
        """Сад без панелей: окно программы ложится поверх дока с «Пуском» и «Файлами». Сам док работает, пока открыт, а
        из-под окна «Пуск» достают правой кнопкой мыши."""
        d = self.start(settings={"shell_garden": "free"})
        d.see("четверг, 24 декабря 2026")
        d.tang.settle()
        start = 48, 672                                                                 # кнопка «Пуск» в доке, внизу слева
        d.hand.click(*start)
        d.see("Начните печатать")
        d.keyboard.press("esc")
        d.see(hidden=["Начните печатать"])
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        client.call(client.open("screen"), ABI["SCREEN_OPEN"], 1240, 640, data="Письмо".encode())       # закрывает почти весь экран
        d.see("Письмо", hidden=["четверг, 24 декабря 2026"])
        d.tang.settle()
        d.hand.click(*start)                                                            # здесь теперь окно, а не «Пуск»
        time.sleep(0.5)
        d.see("Письмо", hidden=["Начните печатать"])
        d.hand.click(*start, button=2)
        d.see("Свернуть", "Закрыть", "Пуск", "Win+↓", "Alt+F4", "Win")              # у пунктов — их клавиши
        d.click("Пуск")
        d.see("Начните печатать", "Файлы")

    def test_widgets_work_among_icons(self) -> None:
        """Значков — на весь стол: лист с их столбиком стоит и под виджетами. Нажатие всё равно достаётся виджету."""
        disks = {"evo": {"D": {f"файл{i:02}.txt": b"" for i in range(99)}}}
        d = self.start(settings={"shell_garden": "free", "shell_folder": "/evo/D"}, disks=disks)
        d.see("файл00", "четверг, 24 декабря 2026")
        d.tang.settle()
        seen = [place for i in range(99) if (place := d.tang.where(f"файл{i:02}"))]
        self.assertGreater(max(x for x, _ in seen), 1100)                               # столбики дошли до часов и дока
        d.click("четверг, 24 декабря 2026")
        d.see("Декабрь 2026")                                                           # календарь
        d.keyboard.press("esc")
        d.see(hidden=["Декабрь 2026"])
        d.hand.click(48, 672)
        d.see("Начните печатать")

    def test_own_layout(self) -> None:
        garden = "# мой стол\nclock place=center date=yes floor=-1\npanel place=left long=yes room=yes size=60\n  start\n  watermelon\n  stretch\n  wifi\nfolder\n"
        d = self.start(settings={"shell_garden": "/evo/desk.txt"}, disks={"evo": {"desk.txt": garden.encode()}})
        x, y = d.at("24.12.2026")
        self.assertTrue(600 < x < 740 and 300 < y < 420, (x, y))
        self.assertEqual(self.room(d), (60, 0, 1220, 720))
        self.assertTrue(d.at("Карта Evo")[0] > 60)

    def test_panels_inside_panels(self) -> None:
        """Сотня панелей одна в другой не вешает оболочку: размер каждой считается один раз, а глубже восьмой их просто нет."""
        garden = "".join(f"{' ' * n}panel{' place=left long=yes' if not n else ''}\n" for n in range(100)) + " start\nclock place=center\nfolder\n"
        d = self.start(settings={"shell_garden": "/evo/desk.txt"}, disks={"evo": {"desk.txt": garden.encode()}})
        d.see("Карта Evo")

    def test_icons_flow_around_widgets(self) -> None:
        garden = "panel place=top-left margin=20 look=dock\n  clock date=long size=big\nfolder\n"
        disks = {"evo": {"desk.txt": garden.encode(), "D": {f"файл{i:02}.txt": b"" for i in range(20)}}}
        d = self.start(settings={"shell_garden": "/evo/desk.txt", "shell_folder": "/evo/D"}, disks=disks)
        d.see("файл00", "файл19")
        d.tang.settle()
        clock = d.tang.where("четверг")
        for i in range(20):
            x, y = d.tang.where(f"файл{i:02}")
            self.assertFalse(x < clock[0] + 260 and y < clock[1] + 20, (i, x, y))

    def test_start(self) -> None:
        d = self.start()
        d.see("Диск ОС")
        d.keyboard.press("win")
        d.see("Программы", "Настройки", "Файлы", "Консоль", "Wild Commander", "Начните печатать")
        d.keyboard.press("win")
        d.see(hidden=["Начните печатать"])
        d.hand.click(24, 694)                                                           # кнопка на панели
        d.see("Начните печатать")
        d.keyboard.type("конс")
        d.see("конс", "приложение", hidden=["Wild Commander", "Начните печатать"])
        d.keyboard.press("\r")
        self.wait(lambda: d.apps["console"].calls == [""])
        d.see(hidden=["приложение"])
        d.keyboard.press("esc", ABI["INPUT_CTRL"])                                      # Ctrl + Esc — для клавиатур без клавиши Windows
        d.see("Начните печатать")
        d.hand.click(1000, 100)                                                         # мимо — закрылся
        d.see(hidden=["Начните печатать"])
        d.keyboard.press("win")
        d.keyboard.type("ничего такого")
        d.see("Ничего не нашлось", "Esc", "очистить")
        d.keyboard.press("esc")                                                         # сначала стирает набранное, потом закрывает — и подпись говорит то же
        d.see("Начните печатать", "закрыть", hidden=["очистить"])
        d.keyboard.press("esc")
        d.see(hidden=["Начните печатать"])
        d.click("Диск ОС")
        d.keyboard.press("win")
        d.click("Файлы")
        self.wait(lambda: d.apps["files"].calls == [""])

    def test_start_by_the_keyboard(self) -> None:
        d = self.start()
        d.keyboard.press("win")
        d.see("Консоль")
        d.keyboard.press("down")                                                        # первое место — «Файлы»
        d.keyboard.press("right")
        d.keyboard.press("\r")
        self.wait(lambda: d.apps["console"].calls == [""])

    def test_music_from_start(self) -> None:
        """«Музыка» — программа с диска ОС: в «Пуске» она стоит рядом со встроенными. Нет её на дисках — так и скажем."""
        d = self.start(disks={"sys": {"SYSTEM31": {"APPS": {"Music.app": app("media", "music")}}}, "evo": {}})
        d.keyboard.press("win")
        d.click("Музыка")
        self.wait(lambda: d.programs.started == ["/sys/SYSTEM31/APPS/Music.app"])
        self.assertFalse([key for key, _ in d.settings.values.items() if key.startswith("shell.app")])      # свою программу ярлыком не ставим
        d.disks.volumes["sys"]["SYSTEM31"]["APPS"].clear()
        d.keyboard.press("win")
        d.click("Музыка")
        d.see("Не получилось", "Этого здесь больше нет", "Музыка")

    def test_settings(self) -> None:
        d = self.start()
        d.keyboard.press("win")
        d.see("Программы")
        d.click("Настройки")
        d.see("Экран", "Звук", "Язык и клавиатура", "Мышь", "Bluetooth", "Сеть", "Время и погода", "Диски", "Защита", "Обновление", "О системе")
        d.click("Язык и клавиатура")
        self.wait(lambda: d.apps["settings"].calls == ["language"])
        d.see(hidden=["Язык и клавиатура"])                                             # «Пуск» своё дело сделал
        d.settings.put("shell.language", "it")
        d.see("Disco dell’OS")                                                          # язык меняется сразу
        d.keyboard.press("win")
        d.click("Impostazioni")
        d.see("Lingua", "Dischi")
        d.settings.put("shell.language", "en")
        d.see("Language and keys")
        d.keyboard.press("esc")
        d.see("OS disk", hidden=["Language and keys"])                                  # «Пуск» закрывал собой значки
        d.settings.put("shell.garden", "macos")
        d.see("Thu 24 December")
        d.settings.put("screen.size", "90")
        d.see("OS disk", timeout=10)                                                    # экран поднят заново, другого размера
        self.wait(lambda: d.tang.mode >> 1 == 2)
        d.see("Thu 24 December", "OS disk")

    def test_search_finds_settings(self) -> None:
        d = self.start()
        d.keyboard.press("win")
        d.keyboard.type("двойн")
        d.see("Скорость двойного щелчка", "Мышь")                                                 # справа — вкладка, на которой это лежит
        d.keyboard.press("\r")
        self.wait(lambda: d.apps["settings"].calls == ["mouse.double"])
        d.keyboard.press("win")
        d.keyboard.type("такого нет\r")                                                 # ничего не нашлось — Enter ничего и не делает
        d.see("Ничего не нашлось")
        d.keyboard.press("esc")
        d.keyboard.type("wifi")                                                         # без чёрточки — тоже слово
        d.see("Wi-Fi", "Сеть", hidden=["Ничего не нашлось"])
        d.keyboard.press("esc")
        d.keyboard.type("настройки")
        d.see("приложение")
        d.keyboard.press("\r")
        self.wait(lambda: d.apps["settings"].calls[1:] == [""])
        d.keyboard.press("win")
        d.keyboard.type("ка")                                                           # найденного больше, чем видно: дальше — колесом
        d.see("Карта Evo")
        x, y = d.at("Карта Evo")
        before = d.tang.lines()
        d.hand.to(640, 300)
        d.keyboard.move(wheel=-3)
        self.wait(lambda: d.tang.lines() != before)
        d.keyboard.type("рта")
        d.see("Карта Evo", "диск")

    def test_first_start_chooses_the_keyboard(self) -> None:
        for name, layouts in (("Русский", "en ru"), ("Italiano", "it en"), ("English", "en")):
            with self.subTest(name):
                d = self.start(settings={"shell_language": ""})
                d.click(name)
                self.wait(lambda: d.settings.text("input.languages") == layouts)        # noqa: B023
                d.stop()

    def test_hidden_and_raised_widgets(self) -> None:
        d = self.start()
        d.see("24.12.2026")
        d.settings.put("shell.hide", "clock folder")
        d.see(hidden=["24.12.2026", "Диск ОС"])
        d.keyboard.press("win")
        d.see("Начните печатать")
        d.keyboard.press("win")
        d.settings.put("shell.hide", "")
        d.see("24.12.2026", "Диск ОС")
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        screen = client.open("screen")
        client.call(screen, ABI["SCREEN_OPEN"], 0, 0, ABI["SCREEN_FULL"], data="Кино".encode())
        d.see(hidden=["24.12.2026"])                                                    # приложение на весь экран выше всех виджетов
        d.settings.put("shell.over", "clock")
        d.see("24.12.2026", hidden=["Диск ОС"])                                         # кроме тех, которым это разрешили

    def test_twelve_hours_and_the_first_day(self) -> None:
        d = self.start()
        d.click("24.12.2026")
        d.see("Декабрь 2026", "пн")
        self.assertLess(d.at("пн")[0], d.at("вс")[0])
        self.assertTrue(any(re.fullmatch(r"\d+:\d\d", r) for r in d.tang.lines()), d.tang.lines())
        first = d.at("вт")[0]
        d.settings.put("clock.week", "sunday")
        self.wait(lambda: d.at("вт")[0] > first)                                        # столбики сдвинулись: первым — воскресенье
        self.assertLess(d.at("вс")[0], d.at("пн")[0])
        # 24 декабря — четверг: стоит под своим днём
        self.assertLess(abs(d.at("чт")[0] - next(x for x, y in d.places("24") if y > d.at("чт")[1] + 20 and x < d.at("чт")[0] + 30)), 16)
        d.settings.put("clock.hours", "12")
        d.see(" PM") if NOW % 86400 >= 43200 else d.see(" AM")

    def small(self, **how) -> Desk:
        d = self.start(more=(Audio(), Bluetooth()), **how)
        self.audio, self.air = d.parts[-5 - len(how.get("extra", ())):][:2]
        d.see("EN")
        return d

    def test_typing_language(self) -> None:
        d = self.small()
        d.click("EN")
        d.see("RU")
        self.assertEqual(d.keyboard.language, 1)
        d.click("RU", button=2)
        d.see("Язык ввода", "English", "Russian", "Настройки: Язык и клавиатура", "Пуск")
        d.click("English")
        d.see("EN", hidden=["Язык ввода"])
        d.click("EN", button=2)
        d.click("Настройки: Язык и клавиатура")
        self.wait(lambda: d.apps["settings"].calls == ["language"])

    def icons(self, d: Desk) -> dict:
        """Где стоят виджеты без слов: между языком и часами, по порядку."""
        x = d.at("EN")[0]
        return {name: (x + 48 + 44 * n, 694) for n, name in enumerate(("bluetooth", "wifi", "sound"))}

    def test_sound(self) -> None:
        d = self.small()
        at = self.icons(d)["sound"]
        volume = lambda: self.audio.outputs[1][2]                                       # noqa: E731
        d.hand.to(*at)
        d.keyboard.move(wheel=2)                                                        # колесо над значком — громче
        self.wait(lambda: volume() == 80)
        d.hand.click(*at)
        d.see("PCM5102", "80 %", "Без звука")
        d.keyboard.press("left")
        d.see("75 %")
        self.wait(lambda: volume() == 75)
        x, y = d.at("75 %")
        d.hand.to(x - 34, y)                                                            # ползунок ведут мышью
        d.keyboard.move(buttons=1)
        d.see("100 %")
        d.hand.to(x - 200, y)
        self.wait(lambda: volume() < 60)
        d.keyboard.move(buttons=0)
        now = volume()
        d.hand.to(x - 34, y)                                                            # отпустили — больше не идёт за рукой
        time.sleep(0.2)
        self.assertEqual(volume(), now)
        x, y = d.at("Без звука")
        d.hand.click(x + 270, y)
        self.wait(lambda: self.audio.outputs[1][1] & ABI["AUDIO_MUTED"])
        d.keyboard.press("right")                                                       # прибавили — звук вернулся
        self.wait(lambda: not self.audio.outputs[1][1] & ABI["AUDIO_MUTED"])
        d.keyboard.press("esc")
        d.see(hidden=["Без звука"])
        d.hand.click(*at, button=2)
        d.see("Громкость", "Без звука", "Настройки: Звук")
        d.click("Настройки: Звук")
        self.wait(lambda: d.apps["settings"].calls == ["sound"])

    def test_tiles_in_a_program(self) -> None:
        """У программы на весь экран свои плитки языка, громкости и сети. Нажали — оболочка делает то же, что по нажатию на свои, прямо у плитки программы."""
        d = self.small()
        client = host.Client("program", host.PROGRAM)                                   # прав у программы нет никаких
        self.addCleanup(client.stop)
        desk, shell, port = client.open("screen"), client.open("shell"), client.port()
        number = client.call(desk, ABI["SCREEN_OPEN"], 500, 300, ABI["SCREEN_MENUS"], data="Письмо".encode(), give=port)[0][0]
        d.see("Письмо")
        eye = host.Client("eye", host.SERVICE, "screen.shell")
        self.addCleanup(eye.stop)
        corner = eye.call(eye.open("screen"), ABI["SCREEN_LIST"], 0, room=64)[0][2]
        left, top = corner & 0xFFFF, corner >> 16

        def tile(what: str, menu: bool = False, x: int = 60, y: int = 40) -> None:
            client.call(shell, ABI["SHELL_TILE"], number, y << 16 | x, ABI["SHELL_TILE_" + what] | (ABI["SHELL_TILE_MENU"] if menu else 0), 32 << 16 | 80)

        tile("LANGUAGE")                                                                # язык — следующий, как на столе
        d.see("RU")
        self.assertEqual(d.keyboard.language, 1)
        tile("SOUND")
        d.see("PCM5102", "70 %", "Без звука")
        x, y = d.at("70 %")
        self.assertLess(abs(x - (left + 60 + 340 - 40)), 40)                            # панель растёт из плитки программы, а не из панели задач
        self.assertLess(abs(y - (top + 40 + 32 + 12 + 80)), 20)
        d.keyboard.press("right")
        self.wait(lambda: self.audio.outputs[1][2] == 75)
        with self.assertRaises(host.OsError):                                           # открыто одно — второго поверх не будет
            tile("NETWORK")
        d.keyboard.press("esc")
        d.see(hidden=["Без звука"])
        tile("NETWORK")
        d.see("Выберите свою сеть", "Дом")
        d.keyboard.press("esc")
        d.see(hidden=["Выберите свою сеть"])                                            # пока панель открыта, щелчок мимо неё только закрывает её
        d.hand.click(left + 100, top + 56, button=2)                                    # правая кнопка: вместо меню окна — меню плитки, у указателя
        self.items(client, port)
        tile("LANGUAGE", menu=True)
        d.see("Язык ввода", "English", "Настройки: Язык и клавиатура", hidden=["Закрыть"])
        self.assertLess(abs(d.at("Язык ввода")[1] - (top + 56)), 60)
        d.click("English")
        d.see("EN", hidden=["Язык ввода"])
        time.sleep(0.6)
        d.see(hidden=["Закрыть"])                                                       # и обычное меню окна следом не выскочит
        tile("SOUND", menu=True)                                                        # клавишей: меню под плиткой
        d.see("Громкость", "Настройки: Звук")
        self.assertGreater(d.at("Громкость")[1], top + 40 + 32)
        d.keyboard.press("esc")
        d.see(hidden=["Громкость"])
        with self.assertRaises(host.OsError):
            client.call(shell, ABI["SHELL_TILE"], number, 0, 9, 0)
        other = host.Client("other", host.PROGRAM)
        self.addCleanup(other.stop)
        other.call(other.open("screen"), ABI["SCREEN_OPEN"], 300, 100, 0, data="Другое".encode(), give=other.port())
        d.see("Другое")
        before = d.keyboard.language
        for what in ("LANGUAGE", "SOUND"):                                              # окно не впереди: ни языка, ни панели
            with self.assertRaises(host.OsError):
                tile(what)
        self.assertEqual(d.keyboard.language, before)

    def test_sound_of_the_headphones(self) -> None:
        """Проигрыватель отправил музыку в наушники, а остальной звук идёт в ЦАП: виджет показывает и меняет громкость наушников."""
        d = self.small()
        at = self.icons(d)["sound"]
        d.hand.click(*at)
        d.see("PCM5102", "70 %")
        self.audio.apart = 2
        self.audio.tell()
        d.see("WH-1000XM5", "40 %", hidden=["PCM5102"])
        d.keyboard.press("right")
        d.see("45 %")
        self.wait(lambda: (self.audio.outputs[1][2], self.audio.outputs[2][2]) == (70, 45))
        self.audio.apart = 0
        self.audio.tell()
        d.see("PCM5102", "70 %", hidden=["WH-1000XM5"])

    def test_weather(self) -> None:
        """Виджет погоды: значок с температурой, подсказка, плита прогноза и меню. Места нет — предлагает его выбрать."""
        weather = Weather()
        d = self.start(more=(weather,))
        weather.settings = d.settings
        d.see("Погода", hidden=["°"])                                                   # места нет — значок места и слово «Погода»
        time.sleep(1.5)
        d.settings.put("weather.place", "Тренто")                                       # место выбрали — служба сказала о новом прогнозе
        weather.tell()
        d.see("+3°")
        at = d.at("+3°")
        d.hand.to(*at)                                                                  # подсказка: место и небо словами
        d.see("Тренто: +3°, пасмурно")
        d.hand.click(*at)                                                               # плита прогноза
        d.see("Тренто", "+3 °C", "Пасмурно", "Ветер", "2 м/с", "Давление", "759 мм рт. ст.", "Осадки за час", "0,0 мм")
        d.see("Прогноз", "Осадки", "Мин.", "Макс.", "Сегодня", "–4°", "+3°", "0 мм", "пт", "25.12", "1,2 мм", "сб", "26.12", "Open-Meteo", "Обновить")
        self.assertFalse(any("24.12" in line and "чт" in line for line in d.tang.lines()))  # сегодняшняя строка названа словом, а не числом
        d.click("Обновить")
        self.wait(lambda: weather.refreshed == 1)
        d.see("Прогноз")                                                                # плита осталась
        weather.now.update(temperature=-12, sky=ABI["WEATHER_SNOW"])
        weather.tell()
        d.see("–12°", "–12 °C", "Снег")                                                 # новый прогноз виден сразу, и в виджете, и на плите
        d.keyboard.press("esc")
        d.see(hidden=["Прогноз"])
        d.hand.click(*d.at("–12°"), button=2)                                           # правая кнопка — меню виджета
        d.see("Прогноз", "Обновить", "Настройки: Время и погода", "Пуск")
        d.click("Настройки: Время и погода")
        self.wait(lambda: d.apps["settings"].calls == ["weather.place"])                # сразу к строке «Место»
        weather.now.update(state=ABI["WEATHER_SILENT"])                                  # служба молчит — прежний прогноз остаётся
        weather.tell()
        d.keyboard.press("esc")
        d.hand.click(*d.at("–12°"))
        d.see("Служба не ответила", "–12 °C", "Обновить")
        d.keyboard.press("esc")
        weather.now.update(temperature=None)                                            # а если прогноза и не было — так и сказано
        weather.tell()
        d.see("Погода", hidden=["°"])
        d.hand.click(*d.at("Погода"))
        d.see("Тренто", "Служба не ответила", "Обновить")

    def test_weather_in_free_garden(self) -> None:
        """Без панелей погода стоит под часами: температура крупно, под ней — место."""
        weather = Weather()
        d = self.start(more=(weather,), settings={"shell_garden": "free", "weather_place": "Тренто"})
        weather.settings = d.settings
        weather.tell()
        d.see("+3°", "Тренто")
        clock, degrees, place = d.at(":"), d.at("+3°"), d.at("Тренто")
        self.assertLess(clock[1], degrees[1])                                           # под часами
        self.assertLess(degrees[1], place[1])                                           # место — под температурой
        d.hand.click(*place)
        d.see("Прогноз", "Ветер", "2 м/с")
        self.assertLess(d.at("Прогноз")[0], clock[0] - 200)                             # плита — левее всей колонки с часами

    def test_bluetooth(self) -> None:
        d = self.small()
        at = self.icons(d)["bluetooth"]
        d.hand.click(*at)
        self.wait(lambda: d.apps["settings"].calls == ["bluetooth"])
        d.hand.click(*at, button=2)
        d.see("Настройки: Bluetooth", "Выключить Bluetooth")
        d.click("Выключить Bluetooth")
        self.wait(lambda: d.settings.text("bluetooth.on") == "0")
        before = d.at("EN")[0]
        self.air.state = ABI["BLUETOOTH_OFF"]
        self.air.tell()

        def offered() -> bool:
            """Меню выключенного Bluetooth предлагает его включить."""
            d.hand.click(*at, button=2)
            d.see("Настройки: Bluetooth")
            shown = any("Включить Bluetooth" in line for line in d.tang.lines())
            if not shown:
                d.keyboard.press("esc")
                d.see(hidden=["Настройки: Bluetooth"])
            return shown

        self.wait(offered)                                                              # выключен — значок остаётся: отсюда же его и включают
        d.click("Включить Bluetooth")
        self.wait(lambda: d.settings.text("bluetooth.on") == "1")
        d.see(hidden=["Включить Bluetooth"])
        self.assertEqual(d.at("EN")[0], before)                                         # и стоит на прежнем месте

    def test_new_version(self) -> None:
        update = Update()
        d = self.start(more=(update,))
        host.advance(61_000)
        d.see("Вышла новая версия OS31", "0.5.0", "Посмотреть")
        d.click("Посмотреть")
        self.wait(lambda: d.apps["settings"].calls == ["update"])
        self.assertEqual(d.settings.text("update.told"), "0.5.0")
        host.advance(25 * 3_600_000)
        time.sleep(0.5)
        d.see(hidden=["Вышла новая версия OS31"])                                         # об одной и той же — один раз

    def test_new_version_waits(self) -> None:
        update = Update()
        d = self.start(more=(update,))
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        screen = client.open("screen")
        window = client.call(screen, ABI["SCREEN_OPEN"], 300, 200, data="Письмо".encode())[0][0]
        d.see("Письмо")
        host.advance(61_000)
        time.sleep(0.5)
        d.see(hidden=["Вышла новая версия OS31"])                                         # человек занят
        client.call(screen, ABI["SCREEN_CLOSE"], window)
        d.see("Вышла новая версия OS31")
        d.click("Нет")
        d.see(hidden=["Вышла новая версия OS31"])

    def asked_about_core(self) -> tuple:
        update = Update()
        update.tang, update.phase = ABI["UPDATE_TANG_OTHER"], ABI["UPDATE_TRIAL"]
        d = self.start(more=(update,))
        host.advance(5000)
        d.see("Диск ОС", hidden=["Записать новое ядро в Tang?"])                          # новая версия ещё на пробе — рано
        update.phase = ABI["UPDATE_IDLE"]
        host.advance(3000)
        d.see("Записать новое ядро в Tang?", "Оно пришло с этой версией ОС", "Экран погаснет на полминуты", "Да", "Нет")
        return d, update

    def test_new_core(self) -> None:
        d, update = self.asked_about_core()
        d.keyboard.press("\r")                                                          # под клавишей Enter ничего нет
        self.assertEqual(update.calls, [])
        d.click("Да")
        self.wait(lambda: update.calls == [("TANG", ABI["UPDATE_TANG_WRITE"])])
        for good, said in ((1, "Ядро в Tang записано"), (0, "Ядро в Tang не записалось")):
            update.phase = ABI["UPDATE_CORE"]
            evo = d.parts[1]
            evo.reset(0)                                                                # экран погас
            time.sleep(0.3)
            evo.reset(2 + good)                                                         # и вернулся
            d.see("Диск ОС", hidden=[said], timeout=30)
            update.written, update.good, update.tang, update.phase = update.written + 1, good, ABI["UPDATE_TANG_SAME"], ABI["UPDATE_IDLE"]
            host.advance(5000)
            d.see(said, "Понятно")
            d.click("Понятно")
            d.see(hidden=[said, "Записать новое ядро в Tang?"])
        self.assertEqual(len(update.calls), 1)

    def test_keep_the_core(self) -> None:
        d, update = self.asked_about_core()
        d.click("Нет")
        self.wait(lambda: update.calls == [("TANG", ABI["UPDATE_TANG_KEEP"])])
        host.advance(20_000)
        time.sleep(0.3)
        d.see("Диск ОС", hidden=["Записать новое ядро в Tang?"])

    def test_first_start(self) -> None:
        d = self.start(settings={"shell_language": ""})
        d.see("English", "Русский", "Italiano")
        d.hand.click(30, 100)                                                           # пока язык не выбран, уйти нельзя
        d.keyboard.press("esc")
        d.see("English", "Русский", "Italiano")
        d.click("Русский")
        d.see("Диск ОС", hidden=["Italiano"])
        self.assertEqual(d.settings.text("shell.language"), "ru")

    def test_context_menus(self) -> None:
        d = self.start()
        d.see("Диск ОС")
        d.hand.click(700, 300, button=2)                                                # пустое место стола
        d.see("Рабочий стол", "Настройки стола", "Обновить", "Пуск", hidden=["Открытые"])
        d.click("Пуск")                                                                 # обязательный пункт любого меню
        d.see("Начните печатать", hidden=["Настройки стола"])
        d.keyboard.press("esc")
        d.click("Карта Evo", button=2)
        d.see("Открыть", "Сделать рабочим столом", "Пуск")
        d.keyboard.press("esc")
        d.see(hidden=["Сделать рабочим столом"])
        d.click("24.12.2026", button=2)
        d.see("Календарь", "Пуск")
        d.hand.click(700, 300)
        d.see(hidden=["Календарь"])
        d.hand.click(24, 694, button=2)
        d.see("Настройки", "Пуск")
        d.click("Настройки")
        d.see("Время и погода")
        d.keyboard.press("esc")
        d.see(hidden=["Время и погода"])
        d.hand.click(700, 300, button=2)
        d.click("Настройки стола")
        self.wait(lambda: d.apps["settings"].calls == ["desk"])
        d.click("24.12.2026", button=2)
        d.click("Настройки: Время и погода")
        self.wait(lambda: d.apps["settings"].calls == ["desk", "time"])

    def test_category_changes_the_icon(self) -> None:
        """В «Файлах» сменили категорию программы — её значок на столе меняется сам. А без перемен библиотеку о категориях не спрашивают."""
        library, game = Library(), "/evo/GAMES/Elite.spg"
        d = self.start(disks={"evo": {"GAMES": {"Elite.spg": b"game", "note.txt": b""}}}, settings={"shell_folder": "/evo/GAMES"}, more=(library,))
        d.see("Elite")
        self.wait(lambda: library.asked == [game])
        time.sleep(3)
        self.assertEqual(library.asked, [game])
        library.themes[game], library.change = "games/simulator", 2
        self.wait(lambda: library.asked == [game, game])

    def test_busy_disk(self) -> None:
        """Двойной щелчок по занятому диску показывает владельца, занятие и ход проверки."""
        from fakes_shell import BusyDisks
        d = self.start(disks={"evo": {}, "evo_nemo1": {}}, real=BusyDisks)
        again = d.at("Master")
        for owner in (d.disks.owner, None):
            d.disks.owner = owner
            d.hand.click(*again)
            d.hand.click(*again)
            if owner:
                d.reads("Диск /evo-nemo1 занят.")
                d.see("Процесс console (PID 8)", "Проверка поверхности, 12%", hidden=["Не запускается", "OS_E_BUSY"])
            else:
                d.see("Сейчас занято", "/evo-nemo1", hidden=["Процесс console", "Не запускается", "OS_E_BUSY"])
            self.assertEqual(d.disks.asked, [(b"/evo-nemo1", 0)])
            d.disks.asked.clear()
            d.click("Понятно")
            d.see(hidden=["Понятно"])
        self.assertEqual(d.apps["files"].calls, [])

    def test_busy_disk_from_console(self) -> None:
        """Настоящие console, files и shell. После остановки проверки значок снова открывает диск."""
        from disks import RealDisks
        from fakes import Serial
        serial = Serial()
        d = self.start(disks={"evo": {}, "evo-nemo1": {}}, real=RealDisks, more=(serial,), extra=("console",))
        at = d.at("Master")
        serial.wait("os31> ")
        disk, _ = d.disks.disks["evo-nemo1"]
        writes = disk.counts()["writes"]
        disk.set(delay_ms=25)
        serial.type("surface /evo-nemo1\r")
        serial.wait("KiB read")
        d.hand.click(*at)
        d.hand.click(*at)
        d.reads("Диск /evo-nemo1 занят.")
        lines = d.see("Процесс console (PID ", "Проверка поверхности,", hidden=["Не запускается", "OS_E_BUSY"])
        self.assertRegex("\n".join(lines), r"Проверка поверхности, \d+%")
        self.assertFalse(d.apps["files"].calls)
        serial.type("\x03")
        self.assertIn("Cancelled", serial.wait("os31> "))
        self.assertEqual(disk.counts()["writes"], writes)
        disk.set(delay_ms=0)
        d.click("Понятно")
        d.see(hidden=["Понятно"])
        d.hand.click(*at)
        d.hand.click(*at)
        self.wait(lambda: d.apps["files"].calls)

    def test_link_location_on_desktop(self) -> None:
        """Из меню ссылки на столе открывается папка цели с выделением файла, сама картинка не запускается."""
        from disks import RealDisks
        d = self.start(real=RealDisks, disks={"evo": {"Desk": {"Фото.png": b"pic"}, "Pictures": {"lake.png": b"pic"}}})
        target = "/evo/Pictures/lake.png"
        d.disks.app.link("/evo/Лето", target)
        d.disks.app.link("/evo/Desk/Вид.png", "../Лето")
        d.disks.app.link("/evo/Desk/Потеря", "../missing")
        d.settings.put("shell.folder", "/evo/Desk")
        locate = "Открыть расположение файла"
        d.click("Фото.png", button=2)
        d.see("Сделать обоями", hidden=[locate])
        d.keyboard.press("esc")
        d.see(hidden=["Сделать обоями"])
        d.click("Вид.png", button=2)
        d.see(locate, "Сделать обоями")
        d.click(locate)
        self.wait(lambda: d.apps["files"].calls == ["где " + target])
        d.click("Потеря", button=2)
        d.click(locate)
        d.see("Не удалось найти цель ссылки", "Понятно")
        self.assertEqual(d.apps["files"].calls, ["где " + target])

    def test_opening_icons(self) -> None:
        d = self.start(disks={"evo": {"GAMES": {}, "APPS": {"Шахматы.app": app()}, "письмо.txt": b"x"}})
        d.click("Карта Evo")
        time.sleep(0.7)
        self.assertEqual(d.apps["files"].calls, [])                                     # одно нажатие только выбирает
        at = d.at("Карта Evo")
        d.hand.click(*at)
        d.hand.click(*at)
        self.wait(lambda: d.apps["files"].calls == ["/evo"])
        d.click("Карта Evo", button=2)
        d.click("Сделать рабочим столом")
        d.see("GAMES", "APPS", "письмо.txt", hidden=["Карта Evo"])
        self.assertEqual(d.settings.text("shell.folder"), "/evo")
        at = d.at("письмо.txt")
        d.hand.click(*at)
        d.hand.click(*at)
        d.see("Открыть с помощью", "Шахматы")                                           # сама ОС такой файл не знает, а программа на диске есть
        d.keyboard.press("esc")
        d.see(hidden=["Открыть с помощью"])
        d.keyboard.press("win")
        d.click("Шахматы")                                                              # нашлось в /evo/APPS
        self.wait(lambda: d.programs.started == ["/evo/APPS/Шахматы.app"])

    def test_nothing_opens_the_file(self) -> None:
        d = self.start(disks={"evo": {"письмо.txt": b"x"}}, settings={"shell_folder": "/evo"})
        at = d.at("письмо.txt")
        d.hand.click(*at)
        d.hand.click(*at)
        d.see("Не получилось", "Нет программы, которая открывает такой файл", "Понятно")
        d.click("Понятно")
        d.see(hidden=["Не получилось"])

    def test_consent(self) -> None:
        d = self.start(disks={"evo": {"APPS": {"Радио.app": app()}}})
        d.programs.asks = "net files strange"
        d.keyboard.press("win")
        d.click("Радио")
        d.see("«Радио» просит разрешения", "Просит разрешить:", "читать файлы", "strange", "Доступ к сети:", hidden=["Добавить в программы", "выходить в сеть"])
        self.assertEqual(d.programs.started, [])
        d.click("Отмена")
        d.see(hidden=["Просит разрешить:"])
        self.assertEqual((d.programs.allowed, d.programs.started), ([], []))
        d.keyboard.press("win")
        d.click("Радио")
        d.click("Запустить")
        self.wait(lambda: d.programs.started == ["/evo/APPS/Радио.app"])
        self.assertEqual(len(d.programs.allowed), 1)
        d.programs.status = ABI["OS_E_NO_MEMORY"]
        d.keyboard.press("win")
        d.click("Радио")
        d.see("Не хватает памяти")

    def test_program_from_another_address(self) -> None:
        """Под знакомым именем пришла программа с другого адреса: сначала вопрос. Сверить её можно прямо из него."""
        path = "/evo/APPS/Радио.app"
        d = self.start(disks={"evo": {"APPS": {"Радио.app": app(papers="download https://evil.example/r.zip")}}})
        d.programs.doubt[path] = ("MOVED", "https://site.example/radio/r.zip")

        def ask() -> None:
            d.keyboard.press("win")
            d.click("Радио")
            d.see("«Радио» теперь с другого адреса", "Раньше: site.example/radio", "Теперь: evil.example", "её могли подменить")
        ask()
        d.keyboard.press("\r")                                                          # Enter по привычке — не согласие
        d.see("теперь с другого адреса")
        d.click("Отмена")
        d.see(hidden=["теперь с другого адреса"])
        ask()
        d.programs.verdict = ("DIFFERS", "host site.example\nversion 1.0.0\n")
        d.programs.gate = threading.Event()
        d.click("Проверить")
        d.see("Проверяю «Радио»", "Скачиваю программу у автора")
        d.programs.gate.set()
        d.see("«Радио»: файл не такой, как у автора", "Скачайте программу заново", "Сверено с: site.example", "Всё равно запустить")
        self.assertEqual((d.programs.started, d.programs.allowed), ([], []))
        d.click("Всё равно запустить")
        self.wait(lambda: d.programs.started == [path])
        self.assertEqual(len(d.programs.allowed), 1)                                    # служба ждёт слова человека, хотя прав программа не просит

    def test_changed_file(self) -> None:
        path = "/evo/APPS/Радио.app"
        d = self.start(disks={"evo": {"APPS": {"Радио.app": app(papers="download https://site.example/r.zip")}}}, settings={"shell_newapps": "no"})
        d.programs.doubt[path] = ("ALTERED", "https://site.example/r.zip")
        d.keyboard.press("win")
        d.click("Радио")
        d.see("«Радио» изменилась", "Версия и сборка прежние, а файл другой")
        d.click("Всё равно запустить")
        self.wait(lambda: d.programs.started == [path])
        self.assertEqual(len(d.programs.allowed), 1)

    def test_consent_and_rule_together(self) -> None:
        """Разрешение и правило сети — одно решение человека: не записалось разрешение — и правило остаётся прежним."""
        path = "/evo/APPS/Радио.app"
        d = self.start(disks={"evo": {"APPS": {"Радио.app": app(name="radio")}}}, settings={"shell_newapps": "no", "net_access_radio": "home"})
        d.programs.asks, d.programs.refuse = "net", ABI["OS_E_CHANGED"]

        def go() -> None:
            d.keyboard.press("win")
            d.click("Радио")
            d.see("Только домашняя сеть")
            d.click("Без сети")
            d.click("Запустить")
        go()
        d.see("Пока вы решали, файл программы изменился")
        self.assertEqual((d.settings.text("net.access.radio"), d.programs.started), ("home", []))
        d.keyboard.press("esc")
        d.programs.refuse = 0
        go()
        self.wait(lambda: d.programs.started == [path])
        self.assertEqual(d.settings.text("net.access.radio"), "none")

    def test_why_it_did_not_start(self) -> None:
        d = self.start(disks={"evo": {"APPS": {"Радио.app": app()}}}, settings={"shell_newapps": "no"})
        for status, why, shown in (("ABSENT", (0, b"net 9.0"), ("нужно то, чего в этой ОС нет", "Радио.app: net 9.0")), ("EXISTS", (0, b""), ("именем, которое занято самой", "Радио.app")),
                                   ("DENIED", (ABI["PROGRAMS_NEVER"], b"tls.trust"), ("просит то, чего ОС", "tls.trust")),
                                   ("DENIED", (ABI["PROGRAMS_ASKS"], b""), ("файл программы изменился",))):
            d.programs.status, d.programs.why = ABI["OS_E_" + status], why
            d.keyboard.press("win")
            d.click("Радио")
            d.see(*shown)
            d.keyboard.press("esc")
            d.see(":", hidden=[shown[0]])

    def test_verify_from_the_menu(self) -> None:
        d = self.start(disks={"evo": {"APPS": {"Радио.app": app(papers="download https://site.example/r.zip"), "Немая.app": app()}}})

        def menu(name: str) -> None:
            d.keyboard.press("win")
            d.click(name, button=2)
        menu("Немая")
        d.see("Запустить", hidden=["Проверить"])                                        # адреса нет — и сверять не с чем
        d.keyboard.press("esc")
        d.keyboard.press("esc")
        for verdict, shown in ((("SAME", "host site.example\nversion 1.0.0\n"), ("«Радио»: файл целый", "Сверено с: site.example")),
                               (("OTHER", "host site.example\nversion 1.1.0\nbuild 2\n"), ("«Радио»: у автора другая версия", "У автора — 1.1.0. На диске — 1.0.0.")),
                               (("NOTHING", "host site.example\nstatus 404\n"), ("«Радио»: сверить не с чем", "этой программы нет")),
                               (("OS_E_IO", ""), ("«Радио»: проверить не вышло", "Сервер автора не ответил")),
                               (("OS_E_NO_MEDIA", "here"), ("«Радио»: проверить не вышло", "вынули диск или убрали")),
                               (("OS_E_ABSENT", ""), ("«Радио»: проверить не вышло", "Попробуйте ещё раз"))):
            d.programs.verdict, d.programs.why = verdict, (int(verdict[1] == "here"), b"")
            menu("Радио")
            d.click("Проверить")
            d.see(*shown, "Понятно")
            d.click("Понятно")
            d.see(":", hidden=["«Радио»"])
        d.programs.gate = threading.Event()                                             # закрыли окно — ответ уже не нужен
        menu("Радио")
        d.click("Проверить")
        d.see("Проверяю «Радио»")
        d.click("Отмена")
        d.programs.gate.set()
        time.sleep(0.6)
        self.assertFalse(d.places("проверить не вышло"))
        self.assertEqual(d.programs.started, [])

    def test_commander_is_asked_about(self) -> None:
        d = self.start()
        d.keyboard.press("win")
        d.click("Wild Commander")
        d.see("Отдать Evo коммандеру", "RESET")
        d.click("Нет")
        d.see(hidden=["Отдать Evo"])
        self.assertEqual(d.commander.calls, 0)
        d.commander.status = ABI["OS_E_NOT_FOUND"]
        d.keyboard.press("win")
        d.click("Wild Commander")
        d.click("Да")
        d.see("нет файла /wc/boot.$C")
        self.assertEqual(d.commander.calls, 1)

    def test_commander_guard_after_unsaved(self) -> None:
        """Разрешение запустить WC с несохранённым диском не отменяет проверку других работ."""
        from fakes_shell import GuardedDisks
        d = self.start(real=GuardedDisks)
        d.commander.unsaved = 1 + list(d.disks.volumes).index("evo")
        d.keyboard.press("win")
        d.click("Wild Commander")
        d.click("Да")
        d.see("Не всё сохранено", "Всё равно запустить")
        d.disks.block()
        d.click("Всё равно запустить")
        d.see("console (PID 14)", "Проверка поверхности, 53%")
        d.click("Остановить")
        self.wait(lambda: d.disks.stops == [37])
        d.see("Продолжим автоматически", hidden=["Остановить"])
        self.assertEqual(d.commander.asked, [0])
        d.disks.blocker = None
        self.wait(lambda: d.commander.asked == [0, 1])
        self.assertEqual(d.disks.stops, [37])

    def test_commander_guard_changes_owner(self) -> None:
        """STOP от старого окна не должен останавливать новую работу и запускать WC."""
        from fakes_shell import GuardedDisks
        d = self.start(real=GuardedDisks)
        d.disks.block()
        d.disks.race_stop = True
        d.keyboard.press("win")
        d.click("Wild Commander")
        d.click("Да")
        d.see("console (PID 14)", "Отложить", "Остановить")
        d.click("Остановить")
        d.see("checkdisk (PID 25)", "Проверка файловой системы", "Отложить", hidden=["console (PID 14)"])
        self.assertEqual(d.disks.stops, [37])
        d.keyboard.press("\r")                                                          # после смены владельца под Enter снова «Отмена»
        d.see(hidden=["checkdisk (PID 25)"])
        d.disks.blocker = None
        self.assertEqual(d.commander.calls, 0)

    def test_commander_and_the_unsaved_disk(self) -> None:
        """Диск Evo не принял последнее записанное: Evo молча не отдаём, спрашиваем. Отказ — ничего, согласие — запуск с этим согласием."""
        d = self.start()
        d.commander.unsaved = 1 + list(d.disks.volumes).index("evo")
        for answer, calls in (("Отмена", [0]), ("Всё равно запустить", [0, 0, 1])):
            d.keyboard.press("win")
            d.click("Wild Commander")
            d.click("Да")
            d.see("Не всё сохранено", "«Карта Evo»", "пропадёт")
            d.keyboard.press("\r")                                                      # Enter здесь ничего не выбирает
            d.see("Не всё сохранено")
            d.click(answer)
            d.see(hidden=["Не всё сохранено"])
            self.wait(lambda: d.commander.asked == calls)

    def test_calendar(self) -> None:
        d = self.start()
        d.click("24.12.2026")
        d.see("четверг, 24 декабря 2026", "Декабрь 2026", "31")
        x, y = d.at("Декабрь 2026")
        for month in ("Январь 2027", "Февраль 2027"):
            d.hand.click(x + 274, y)
            d.see(month)
        self.assertFalse(any("29" in r for r in d.tang.lines()), d.tang.lines())        # в этом феврале 28 дней
        d.hand.click(700, 100)
        d.see(hidden=["Февраль"])
        d.clock.set(NOW + 86400)
        d.see("25.12.2026")

    def test_wifi(self) -> None:
        d = self.start()
        d.see("Диск ОС")
        x, y = d.at("24.12.2026")
        wifi = (x - 40, 694)                                                            # звука в этом столе нет: Wi-Fi — у самых часов
        d.hand.click(*wifi)
        d.see("Выберите свою сеть", "Дом", "Кафе", "Сосед")
        d.click("Дом")
        d.see("Пароль сети")
        d.keyboard.type("wrong\r")
        d.see("Пароль не подошёл")
        for _ in range(5):
            d.keyboard.press("\b")
        d.keyboard.type("secret")
        d.click("Подключить")
        d.see("Подключено: Дом", hidden=["Пароль сети"])
        d.click("Кафе")                                                                 # открытая: пароля не нужно
        d.see("Подключено: Кафе")
        x, y = d.at("Подключено: Кафе")
        d.hand.click(x + 316, y - 30)                                                   # выключатель
        d.see("Выключен", "Включите Wi-Fi")
        self.assertFalse(d.wifi.on)

    def test_files_on_the_network(self) -> None:
        d = self.start()
        d.keyboard.press("win")
        d.keyboard.type("smb\r")                                                        # поиском — в «Настройки», на нужную строку
        self.wait(lambda: d.apps["settings"].calls == ["share.smb"])
        x, y = d.at("24.12.2026")
        d.hand.click(x - 40, 694)
        d.see("Файлы этой ОС на ваших компьютерах", "Папки Windows (SMB)", "FTP", "Закрыто")
        switch = lambda name: (d.at(name)[0] + 300, d.at(name)[1] + 14)                 # noqa: E731
        d.hand.click(*switch("Папки Windows"))
        d.see("Придумайте имя и пароль", "Имя", "Пароль", hidden=["Открыть доступ"])
        d.keyboard.type("anna\rsecret 7")                                               # Enter — к следующей строке
        d.see("Открыть доступ", "anna", "••••••••", hidden=["secret 7"])                # пароль на экране — точками
        d.see("Язык ввода: EN", "Caps Lock: выкл", "Num Lock: вкл")                      # поэтому видно, чем его набирают
        d.keyboard.lock(ABI["INPUT_LIGHT_CAPS"])
        d.see("Caps Lock: вкл", "Num Lock: выкл")
        d.keyboard.lock(ABI["INPUT_LIGHT_NUM"])
        d.see("Caps Lock: выкл")
        d.keyboard.press("\r")
        d.see("\\\\OS31", "192.168.1.118", "Папки Windows (SMB)")                   # имя NetBIOS платы, рядом — адрес
        self.assertEqual([d.settings.text("smb." + key) for key in ("user", "password")], ["anna", "secret 7"])
        d.shares["smb"].guests = 2
        d.see("подключено: 2")
        d.hand.click(*switch("Папки Windows"))                                          # закрыть на время
        self.wait(lambda: d.settings.text("smb.open") == "no")
        d.see(hidden=["192.168.1.118"])
        d.hand.click(*switch("Папки Windows"))                                          # снова открыть: имя и пароль прежние
        d.see("\\\\OS31")
        self.assertEqual((d.settings.text("smb.open"), d.settings.text("smb.password")), (None, "secret 7"))
        d.settings.put("smb.password", None)                                            # пароля нет, осталось одно имя: спросить, а не «открыть» впустую
        d.see(hidden=["\\\\OS31"])
        d.hand.click(*switch("Папки Windows"))
        d.see("Придумайте имя и пароль", "anna")
        d.keyboard.type("secret 8\r")
        d.see("\\\\OS31")
        d.hand.click(*switch("FTP"))
        d.see("По FTP пароль идёт по сети открыто", "anna")                             # имя подставлено от соседа
        d.keyboard.type("other\r")
        d.see("ftp://192.168.1.118")
        d.net.address = ""
        d.see("Открыто, но сети нет", hidden=["192.168"])

    def test_items_of_a_window(self) -> None:
        d = self.start()
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        desk, shell, port, choice = client.open("screen"), client.open("shell"), client.port(), client.port()
        number = client.call(desk, ABI["SCREEN_OPEN"], 400, 200, ABI["SCREEN_MENUS"], data="Письмо".encode(), give=port)[0][0]
        x, y = d.at("Письмо")
        d.hand.click(x + 100, y + 80, button=2)
        code, arg = self.items(client, port)
        self.assertEqual((arg[0], arg[1] >> 16 < 200), (number, True))
        client.call(shell, ABI["SHELL_MENU"], number, 0, data="Слово\ncopy Скопировать\n-!trash Удалить".encode(), give=choice)
        d.see("Слово", "Скопировать", "Удалить", "Пуск")
        d.click("Удалить")
        event = client.receive(choice, 5000)[0]
        self.assertEqual((event.code, tuple(event.arg)[:2]), (ABI["SHELL_EV_CHOICE"], (number, 1)))
        d.see(hidden=["Скопировать"])                                                   # прежнее меню погасло: «Свернуть» и «Закрыть» есть и в нём
        d.keyboard.press("menu")                                                        # клавишей — там, где скажет окно
        self.assertEqual(self.items(client, port)[1][1], 0xFFFFFFFF)
        d.see("Свернуть", "Закрыть", "Пуск")                                            # окно промолчало — обычное меню
        with self.assertRaises(host.OsError):
            client.call(shell, ABI["SHELL_MENU"], number, 0, data="Поздно\ncopy Скопировать".encode(), give=choice)
        d.keyboard.press("esc")
        d.hand.click(x, y, button=2)                                                    # по заголовку — тоже обычное, и сразу
        d.see("Свернуть", "Закрыть")

    def test_rules_of_a_menu(self) -> None:
        """Правила у всех меню одни, что бы программа ни прислала: черта перед опасным пунктом и заголовки ставятся сами, галочка — у выбранного."""
        d = self.start()
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        desk, shell, port, choice = client.open("screen"), client.open("shell"), client.port(), client.port()
        number = client.call(desk, ABI["SCREEN_OPEN"], 400, 200, ABI["SCREEN_MENUS"], data="Письмо".encode(), give=port)[0][0]
        x, y = d.at("Письмо")
        d.hand.click(x + 100, y + 80, button=2)
        self.items(client, port)
        many = "\n".join(f"copy Пункт {n:02}\tCtrl+{n}" for n in range(17))
        client.call(shell, ABI["SHELL_MENU"], number, 0, data=f"text\tСлово\n{many}\n!trash Удалить\tDelete".encode(), give=choice)
        d.see("Слово", "Пункт 00", "Пункт 16", "Ctrl+16", "Удалить", "Delete", "Пуск", "Alt+F4")       # раньше после шестнадцатого пункты пропадали
        d.click("Удалить")
        self.assertEqual(client.receive(choice, 5000)[0].arg[1], 17)
        d.hand.click(x + 100, y + 80, button=2)                                         # галочка у самого длинного: слова целы, клавиши — ровным столбцом
        self.items(client, port)
        client.call(shell, ABI["SHELL_MENU"], number, 0, data="text\tВид\ncopy Обычный\tCtrl+9\n*copy Самый длинный пункт этого меню\tCtrl+9".encode(), give=choice)
        d.see("Обычный", "Самый длинный пункт этого меню")
        self.assertEqual(len({x for x, _ in d.places("Ctrl+9")}), 1)

    def test_menu_longer_than_the_screen(self) -> None:
        """Шестьдесят четыре пункта не помещаются в столбец: меню продолжается рядом, и каждый пункт на экране."""
        d = self.start()
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        desk, shell, port, choice = client.open("screen"), client.open("shell"), client.port(), client.port()
        number = client.call(desk, ABI["SCREEN_OPEN"], 400, 200, ABI["SCREEN_MENUS"], data="Письмо".encode(), give=port)[0][0]
        x, y = d.at("Письмо")
        d.hand.click(x + 100, y + 80, button=2)
        self.items(client, port)
        client.call(shell, ABI["SHELL_MENU"], number, 0, data=("text\tСлово\n" + "\n".join(f"copy Пункт {n:02}" for n in range(60))).encode(), give=choice)
        d.see(*(f"Пункт {n:02}" for n in range(60)))
        places = [d.at(f"Пункт {n:02}") for n in range(60)]
        self.assertTrue(all(0 < x < 1280 and 0 < y < 720 for x, y in places), places)
        self.assertEqual(len(set(places)), 60)
        d.click("Пункт 59")
        self.assertEqual(client.receive(choice, 5000)[0].arg[1], 59)

    def test_menu_closed_without_a_choice(self) -> None:
        """Меню закрыли клавишей Esc или открыли на его месте другое: окно узнаёт об этом. Иначе кнопка, под которой оно стояло, так и осталась
        бы нажатой, и следующий щелчок по ней ушёл бы впустую."""
        d = self.start()
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        desk, shell, port, choice = client.open("screen"), client.open("shell"), client.port(), client.port()
        window = client.call(desk, ABI["SCREEN_OPEN"], 500, 300, 0, data="Письмо".encode(), give=port)[0][0]
        d.see("Письмо")
        menu = lambda rows, how=ABI["SHELL_MENU_LIST"]: client.call(shell, ABI["SHELL_MENU"], window, 40 << 16 | 60, how, 32 << 16 | 200, data=rows.encode(), give=choice)[0][0]  # noqa: E731
        def event(wait: int = 5000) -> tuple | None:
            while got := client.receive(choice, wait):
                if got[0].code != ABI["OS_CODE_DISCONNECT"]:                            # прежний ответчик меню закрыт: это о связи, не о выборе
                    return (got[0].code, *got[0].arg[:2])
            return None

        first = menu("\n Кириллица\n Латиница")
        d.see("Кириллица")
        self.assertEqual(menu("\n Кириллица\n Греческий", ABI["SHELL_MENU_LIST"] | ABI["SHELL_MENU_MORE"]), first)  # строки другие, а список тот же
        d.see("Греческий")
        d.keyboard.press("esc")
        self.assertEqual(event(), (ABI["SHELL_EV_CLOSED"], window, first))
        second = menu("\n Кириллица")
        d.see("Кириллица")
        third = menu("\n Латиница")
        self.assertEqual(event(), (ABI["SHELL_EV_CLOSED"], window, second))
        d.see("Латиница", hidden=["Кириллица"])
        d.keyboard.press("down")
        d.keyboard.press("\r")
        self.assertEqual((event(), len({first, second, third})), ((ABI["SHELL_EV_CHOICE"], window, 0), 3))
        self.assertIsNone(event(300))                                  # выбрали — и больше об этом меню ни слова

    def test_list_under_a_field(self) -> None:
        """Список под полем открывает само окно, и рисует его оболочка: он под полем, а не у указателя, выбранное отмечено, «Пуска» и «Закрыть» в нём нет."""
        d = self.start()
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        desk, shell, port, choice = client.open("screen"), client.open("shell"), client.port(), client.port()
        number = client.call(desk, ABI["SCREEN_OPEN"], 500, 300, 0, data="Письмо".encode(), give=port)[0][0]
        d.see("Письмо")
        eye = host.Client("eye", host.SERVICE, "screen.shell")                          # где окно, знает только оболочка
        self.addCleanup(eye.stop)
        corner = eye.call(eye.open("screen"), ABI["SCREEN_LIST"], 0, room=64)[0][2]
        left, top = corner & 0xFFFF, corner >> 16
        LIST, MORE = ABI["SHELL_MENU_LIST"], ABI["SHELL_MENU_MORE"]

        def show(rows: str, x: int = 60, y: int = 40, how: int = LIST, wide: int = 200) -> None:
            client.call(shell, ABI["SHELL_MENU"], number, y << 16 | x, how, 32 << 16 | wide, data=rows.encode(), give=choice)

        def chosen() -> int:
            while (event := client.receive(choice, 5000)[0]).code != ABI["SHELL_EV_CHOICE"]:  # «список закрыт, выбора не было» — не выбор
                pass
            return event.arg[1]

        show("\n Кириллица\n* Латиница\n Греческий")
        d.see("Кириллица", "Латиница", "Греческий", hidden=["Пуск", "Закрыть", "Свернуть"])
        self.assertGreater(d.at("Кириллица")[1], top + 40 + 32)                         # ниже поля
        self.assertLess(abs(d.at("Кириллица")[0] - (left + 60)), 40)
        d.keyboard.press("down")                                                        # открылся на выбранном: ниже него — третий
        d.keyboard.press("\r")
        self.assertEqual(chosen(), 2)
        d.see(hidden=["Кириллица"])
        with self.assertRaises(host.OsError):                                           # закрытый список обновлением не открыть
            show("\n Кириллица", how=LIST | MORE)
        show("\n Кириллица\n* Латиница", x=10, wide=480)                                # поле шире обычного списка: список не уже его
        d.see("Кириллица")
        d.hand.click(left + 10 + 466, d.at("Кириллица")[1])
        self.assertEqual(chosen(), 0)
        many = "\n".join(f"{'*' if n == 40 else ''} Размер {n:02}\t\tвторая строка {n:02}" for n in range(50))
        show("\tРазмер\n" + many)
        d.see("Размер 40", "вторая строка 40", hidden=["Размер 00"])                    # длинный: виден кусок с выбранным
        show("\tРазмер\n" + many.replace("вторая строка 40", "другая строка"), how=LIST | MORE)
        d.see("другая строка", hidden=["вторая строка 40"])
        show("\n Кириллица\n* Латиница", x=200, y=100)                                 # другой список, пока открыт прежний: своё поле и своё начало
        d.see("Кириллица", hidden=["Размер"])
        self.assertLess(abs(d.at("Кириллица")[0] - (left + 200)), 40)
        d.hand.click(left + 5, top + 5)                                                 # мимо — закрылся, ничего не выбрано
        d.see(hidden=["Кириллица"])
        other = host.Client("other", host.PROGRAM)
        self.addCleanup(other.stop)
        other.call(other.open("screen"), ABI["SCREEN_OPEN"], 300, 100, 0, data="Другое".encode(), give=other.port())
        d.see("Другое")
        with self.assertRaises(host.OsError):                                           # окно не впереди: поверх чужого список не откроет
            show("\n Кириллица")

    def items(self, client, port):
        while True:
            event = client.receive(port, 5000)[0]
            if event.code == ABI["SCREEN_EV_ITEMS"]:
                return event.code, tuple(event.arg)

    def test_hints(self) -> None:
        """Подсказки у кнопок без слов: указатель постоял — рядом написано, что это и какими клавишами то же делается."""
        d = self.start()
        d.see("Диск ОС")
        d.hand.to(24, 694)                                                              # кнопка «Пуск»: на ней только значок
        d.see("Пуск", "Win")
        d.hand.to(600, 300)                                                             # ушли — подсказки нет
        d.see(hidden=["Win"])
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        number = client.call(client.open("screen"), ABI["SCREEN_OPEN"], 400, 200, data="Письмо".encode())[0][0]
        x, y = d.at("Письмо")
        d.hand.to(x + 381, y)                                                           # крестик окна
        d.see("Закрыть", "Alt+F4")
        d.keyboard.press("\t", ABI["INPUT_ALT"])                                        # окно ушло клавишами, а указатель стоит: подсказке здесь больше не место
        d.see("Диск ОС", hidden=["Alt+F4"])
        d.keyboard.press("\t", ABI["INPUT_ALT"])                                        # вернулось — крестик снова под указателем
        d.see("Закрыть", "Alt+F4")
        d.hand.to(600, 640)
        d.see(hidden=["Alt+F4"])
        client.call(client.open("shell"), ABI["SHELL_HINT"], number, data="Следующая песня\tPgDn".encode())
        d.see("Следующая песня", "PgDn")
        client.stop()                                                                   # программу закрыли — её подсказка уходит вместе с окном
        d.see(hidden=["Следующая песня", "PgDn"])
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        client.call(client.open("screen"), ABI["SCREEN_OPEN"], 400, 200, data="Письмо".encode())
        x, y = d.at("Письмо")
        d.hand.to(x + 381, y)
        d.see("Закрыть", "Alt+F4")
        d.settings.put("shell.hints", "no")                                             # выключили в «Настройках»
        d.see(hidden=["Alt+F4"])
        d.hand.to(600, 500)
        d.hand.to(24, 694)
        time.sleep(1.2)
        d.see(hidden=["Win"])

    def test_alt_tab_closes_a_plate(self) -> None:
        """Громкость, меню и «Пуск» открыты — Alt + Tab закрывает их и ведёт к другой программе. Программ нет — плита остаётся."""
        d = self.small()
        at, bare = self.icons(d)["sound"], (640, 300)
        tab = lambda: d.keyboard.press("\t", ABI["INPUT_ALT"])                          # noqa: E731
        d.hand.click(*at)
        d.see("PCM5102", "Без звука")
        tab()
        time.sleep(0.3)
        d.see("Без звука")                                                              # идти некуда
        d.keyboard.press("esc")
        d.see(hidden=["Без звука"])
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        desk = client.open("screen")
        port = client.port()
        numbers = [client.call(desk, ABI["SCREEN_OPEN"], 400, 200, data=title.encode(), give=port)[0][0] for title in ("Письмо", "Отчёт")]

        def front() -> int:
            """Какое окно впереди: ему и приходят клавиши. 0 — рабочий стол."""
            while client.receive(port, timeout=50): pass
            d.keyboard.press("x")
            end = time.monotonic() + 0.4
            while time.monotonic() < end:
                if (got := client.receive(port, timeout=50)) and got[0].code == ABI["SCREEN_EV_KEY"]:
                    return got[0].arg[0]
            return 0

        self.wait(lambda: front() == numbers[1])
        for opened, words, then in ((lambda: d.hand.click(*at), "PCM5102", numbers[0]), (lambda: d.hand.click(*at, button=2), "Настройки: Звук", 0),
                                    (lambda: d.keyboard.press("win"), "Начните печатать", numbers[1])):
            opened()
            d.see(words)
            tab()
            d.see(hidden=[words])
            self.wait(lambda: front() == then)
            d.keyboard.tell(ABI["INPUT_EV_KEY"], 1, ABI["INPUT_KEY_LEFT_ALT"], 0, 0)

    def test_windows_on_the_bar(self) -> None:
        d = self.start()
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        desk = client.open("screen")
        open_ = lambda title: client.call(desk, ABI["SCREEN_OPEN"], 400, 200, data=title.encode())[0][0]  # noqa: E731
        open_("Письмо"), open_("Отчёт")
        bar = lambda: [r for r in d.tang.rows() if r[0][1] > 670]                       # noqa: E731
        texts = lambda: " ".join("".join(c for _, _, c in r) for r in bar())            # noqa: E731
        self.wait(lambda: "Письмо" in texts() and "Отчёт" in texts())
        d.tang.settle()
        spot = {}
        for row in bar():
            line = "".join(c for _, _, c in row)
            for name in ("Письмо", "Отчёт"):
                if name in line:
                    spot[name] = row[line.index(name)][0] + 4
        self.assertLess(spot["Письмо"], spot["Отчёт"])                                  # в том порядке, в каком открыты
        count = lambda name: sum(name in r for r in d.tang.lines())                     # noqa: E731
        d.hand.click(spot["Отчёт"], 694)                                                # впереди — значит, спрятать
        self.wait(lambda: count("Отчёт") == 1)
        d.hand.click(spot["Отчёт"], 694)
        self.wait(lambda: count("Отчёт") == 2)
        d.hand.click(spot["Письмо"], 694, button=2)
        d.see("Свернуть", "Закрыть", "Пуск")
        d.click("Закрыть")
        self.wait(lambda: count("Письмо") == 0)
        x, y = d.at("Отчёт")
        d.hand.click(x + 100, y + 80, button=2)                                         # правая кнопка в окне — тоже меню
        d.see("Свернуть", "Пуск")

    def test_open_windows_in_start(self) -> None:
        """В «Пуске» вместо имени системы — кнопка «Открытые»: список открытых окон. Без панели других кнопок у них нет.
        Нажали на строку — окно выходит вперёд, «Пуск» закрыт; крестик в конце строки закрывает окно, и «Пуск» остаётся."""
        d = self.start()
        d.see("Диск ОС")
        d.keyboard.press("win")
        d.see("Программы", "Настройки", "Открытые", hidden=["OS31"])
        d.click("Открытые")
        d.see("Открытых приложений нет", hidden=["Wild Commander"])
        d.keyboard.press("esc")
        d.see(hidden=["Начните печатать"])
        client = host.Client("program", host.PROGRAM)
        self.addCleanup(client.stop)
        desk = client.open("screen")
        open_ = lambda title: client.call(desk, ABI["SCREEN_OPEN"], 400, 200, data=title.encode())[0][0]  # noqa: E731
        open_("Письмо"), open_("Отчёт")
        count = lambda name: sum(name in r for r in d.tang.lines())                     # noqa: E731
        self.wait(lambda: count("Письмо") == 2 and count("Отчёт") == 2)                 # кнопка на панели и само окно
        x, y = d.at("Письмо")
        d.hand.click(*[p for p in d.places("Письмо") if p[1] > 670][0], button=2)       # кнопка окна на панели: свернуть его
        d.click("Свернуть")
        self.wait(lambda: count("Письмо") == 1)
        d.hand.click(40, 400, button=2)                                                 # меню стола: есть свёрнутые — есть и дорога к ним
        d.see("Настройки стола", "Открытые приложения (2)", "Пуск")
        self.assertLess(d.at("Открытые приложения (2)")[1], max(y for _, y in d.places("Пуск") if y < 660))
        d.click("Открытые приложения (2)")
        d.see("свёрнуто", "Начните печатать", hidden=["Настройки стола"])
        d.keyboard.press("esc")
        d.see(hidden=["Начните печатать"])
        d.hand.click(24, 694, button=2)                                                 # у самой кнопки «Пуск» — та же дорога
        d.see("Открытые приложения (2)")
        d.keyboard.press("esc")
        d.see(hidden=["Открытые приложения"])
        d.keyboard.press("down", ABI["INPUT_GUI"])                                     # Win + стрелка вниз — то же клавишами: верхнее окно
        self.wait(lambda: count("Отчёт") == 1)
        d.keyboard.press("win")
        d.see("Открытые (2)")                                                             # сколько их, видно, не открывая
        d.click("Открытые (2)")
        d.see("свёрнуто", "Письмо", "Отчёт", hidden=["Wild Commander", "Открытых приложений нет"])
        d.tang.settle()
        left = d.at("Программы")[0] - 40                                                # левый край плиты «Пуска»
        row = lambda name: [p for p in d.places(name) if p[1] < 660 and abs(p[0] - (left + 72)) < 30][0]  # noqa: E731
        d.hand.click(row("Письмо")[0] + 4, row("Письмо")[1] - 4)                        # строка — окно выходит вперёд
        d.see(hidden=["Начните печатать", "свёрнуто"])                                  # и «Пуск» закрылся
        self.wait(lambda: count("Письмо") == 2)                                         # окно снова на экране
        d.keyboard.press("win")
        d.click("Открытые (2)")
        d.see("Письмо", "Отчёт", "Начните печатать", hidden=["свёрнуто"])
        d.tang.settle()
        d.hand.click(left + 638, row("Отчёт")[1] - 4)                                   # крестик в конце строки
        d.see("Открытые (1)", "Начните печатать", hidden=["Отчёт"])                       # окна нет, а «Пуск» остался
        d.keyboard.press("esc")
        self.wait(lambda: count("Отчёт") == 0 and count("Письмо") == 2)

    def test_console_opens_from_start(self) -> None:
        d = self.start(extra=("console", "terminal"))
        d.see("Диск ОС", hidden=["OS31"])                                           # сама она больше не открывается
        d.keyboard.press("win")
        d.click("Консоль")
        d.see("Консоль", "OS31", hidden=["Console"], timeout=10)                        # окно зовётся так же, как плитка; пишет консоль по-английски
        d.hand.click(640, 300, button=2)
        d.see("Скопировать экран", "Свернуть", "Закрыть")                               # меню — часть ОС: все его строки на одном языке
        d.keyboard.press("esc")
        d.see(hidden=["Свернуть"])
        d.keyboard.press("win")
        d.see("Начните печатать")
        d.keyboard.press("f4", ABI["INPUT_ALT"])                                        # Alt+F4 закрывает то, что сверху: «Пуск»; окно под ним остаётся
        d.see("Консоль", "OS31", hidden=["Начните печатать"])
        d.settings.put("shell.language", "en")
        d.see("Console", "OS31", hidden=["Консоль"], timeout=10)
        d.hand.click(640, 300, button=2)
        d.see("Copy the screen", "Minimize", "Close")
        d.keyboard.press("esc")
        d.see(hidden=["Minimize"])
        d.keyboard.press("f4", ABI["INPUT_ALT"])                                        # а без «Пуска» — само окно
        d.see(hidden=["OS31"])

    def test_changes_of_disks(self) -> None:
        d = self.start()
        d.see("Карта Evo")
        d.disks.states["evo"] = ABI["FILES_VOLUME_EMPTY"]
        d.see("Диск ОС", hidden=["Карта Evo"])
        d.disks.states["evo"] = ABI["FILES_VOLUME_READY"]
        d.see("Карта Evo")
        time.sleep(2.5)
        self.assertEqual([p for p in d.disks.lists if not p.endswith("APPS")], [])      # без нужды диск не читаем

    def test_tang_reset(self) -> None:
        d = self.start()
        d.see("Диск ОС")
        evo = d.parts[1]
        evo.reset(0)
        time.sleep(0.3)
        evo.reset(2)
        d.see("Диск ОС", "24.12.2026", timeout=12)
        d.keyboard.press("win")
        d.see("Начните печатать")

    def test_nothing_is_drawn_without_need(self) -> None:
        d = self.start()
        d.see("Диск ОС", "24.12.2026")
        d.hand.to(700, 300)
        d.tang.settle()
        before = len(d.tang.words)
        time.sleep(3)
        self.assertEqual(len(d.tang.words), before)                                     # ничего не происходит — в Tang ничего и не уходит

    def test_services_restart(self) -> None:
        """Служба упала и запустилась снова: стол по-прежнему узнаёт её новости."""
        d = self.start(more=(audio := Audio(),))
        d.see("Диск ОС", "EN")
        d.settings.stop(restart=True)
        d.settings = Settings(shell_language="ru", explorer_system="yes")
        d.parts.append(d.settings)
        self.wait(lambda: d.settings.watchers)
        d.settings.put("shell.language", "en")
        d.see("OS disk", hidden=["Диск ОС"])
        d.wifi.stop(restart=True)
        d.wifi = Wifi(("Дом", "secret", -50))
        d.clock.stop(restart=True)
        d.clock = Clock(NOW + 3600)
        audio.stop(restart=True)
        d.parts += [d.wifi, d.clock, louder := Audio()]
        d.see("14:04")
        self.wait(lambda: d.wifi.ports and d.clock.watchers and louder.ports)
        for _ in range(2):                                                              # подписок от перезапусков больше не становится
            d.settings.stop(restart=True)
            d.settings = Settings(shell_language="ru")
            d.parts.append(d.settings)
            self.wait(lambda: d.settings.watchers)
        time.sleep(0.5)
        first = len(d.settings.watchers)
        d.settings.stop(restart=True)
        d.settings = Settings(shell_language="ru", explorer_system="yes")
        d.parts.append(d.settings)
        self.wait(lambda: len(d.settings.watchers) >= first)
        time.sleep(0.5)
        self.assertEqual((len(d.settings.watchers), len(louder.ports)), (first, 1))

    def test_screen_restarts(self) -> None:
        """Упала служба screen: стол заканчивается и ждёт, что ядро запустит его снова. От закрытых окон и меню он не заканчивается."""
        d = self.start()
        module = {part.name: part for part in d.parts if isinstance(part, Module)}
        threads = lambda: host.host().host_threads(module["shell"].pointer)             # noqa: E731
        d.see("Диск ОС")
        for _ in range(3):                                                              # меню открылось и закрылось: его листов больше нет
            d.hand.click(700, 300, button=2)
            d.see("Пуск")
            d.keyboard.press("esc")
            d.see(hidden=["Пуск"])
        self.assertGreater(threads(), 0)                                                # работает: рабочие потоки приходят и уходят, а главный на месте
        module["screen"].stop(restart=True)
        d.parts.append(Module("screen"))
        self.wait(lambda: threads() == 0)
        module["shell"].stop(restart=True)                                              # дальше — то, что делает ядро
        d.parts.append(Module("shell"))
        d.see("Диск ОС", timeout=15)

    def test_languages_are_complete(self) -> None:
        keys = lambda name: {r.split(" ", 1)[0] for r in (SHELL / "words" / f"{name}.txt").read_text(encoding="utf-8").splitlines() if r and r[0] != "#"}  # noqa: E731
        for name in ("ru", "it"):
            self.assertEqual(keys("en") ^ keys(name), set(), name)


if __name__ == "__main__":
    unittest.main()
