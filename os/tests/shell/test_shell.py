"""Рабочий стол: настоящие службы shell и screen; Tang, Evo, мышь, клавиатура, диски и Wi-Fi — заменители."""
import re
import sys
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "terminal"), str(HERE.parent / "screen"), str(HERE)]

import host                                                                             # noqa: E402
from fakes import Clock, Settings                                                       # noqa: E402
from fakes_preferences import Audio, Bluetooth, Update                                  # noqa: E402
from fakes_shell import App, Commander, Disks, Evorun, Net, Programs, Share, Wifi  # noqa: E402
from host import ABI, Module                                                            # noqa: E402
from tang import Tang                                                                   # noqa: E402
from test_screen import Hand                                                            # noqa: E402
from test_terminal import Evo, Keyboard                                                 # noqa: E402

NOW = 1798117440 - 1798117440 % 60 + 5                                                  # 24 декабря 2026 года, секунда шестая
SHELL = host.OS_ROOT / "modules" / "shell"


class Desk:
    """Стол целиком: с ним работает и проверка, и рисовальщик картинок."""

    def __init__(self, settings: dict | None = None, disks: dict | None = None, extra=(), now: int = NOW, real=None, own: dict | None = None, more=(),
                 boot: int = ABI["EVO_SD"]) -> None:
        own = own or {}                                                                 # свои заменители вместо обычных: clock, keyboard, programs
        self.tang, self.keyboard = Tang(), own.get("keyboard") or Keyboard()
        # Диск ОС проверкам удобен: он есть и без Evo. Сама ОС его не показывает: explorer_system=None — как у человека.
        chosen = {"shell_language": "ru", "explorer_system": "yes"} | (settings or {})
        self.settings = Settings(**{key: value for key, value in chosen.items() if value is not None})
        if hasattr(self.keyboard, "settings"):
            self.keyboard.settings = self.settings                                      # раскладки она берёт из настроек, а спросят её сразу
        self.disks = (real or Disks)(**(disks if disks is not None else {"sys": {}, "evo": {"GAMES": {}}}))
        self.clock, self.programs, self.commander = own.get("clock") or Clock(now), own.get("programs") or Programs(), Commander()
        self.evorun = Evorun()
        self.evorun.disks = self.disks
        self.programs.disks = self.disks                                                # какие приложения где лежат, видно по дискам
        self.wifi = Wifi(("Дом", "secret", -50), ("Кафе", "", -70), ("Сосед", "x", -80))
        self.net, self.shares = Net(), {name: Share(name, self.settings) for name in ("smb", "ftp")}
        self.apps = {name: App(name, module) for name, module in (("files", "explorer"), ("console", "console"), ("settings", "preferences")) if module not in extra}
        width = 1280 * int((settings or {}).get("screen_size", 100)) // 100
        self.hand = Hand(self.keyboard, width, width * 9 // 16)
        self.parts = [self.tang, Evo(tang=self.tang, boot=boot), self.keyboard, self.settings, self.disks, self.clock, self.programs, self.evorun, self.commander, self.wifi, self.net, *self.shares.values(), *self.apps.values(), *more,
                      Module("screen"), Module("pictures"), Module("shell"), *map(Module, extra)]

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

    def at(self, text: str) -> tuple[int, int]:
        while True:
            self.see(text)
            self.tang.settle()
            if place := self.tang.where(text):                                          # пока экран успокаивался, текст мог и уйти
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
        self.assertTrue(top == 40 and 600 < bottom < 660, self.room(d))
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
        d.see("Свернуть", "Закрыть", "Пуск")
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
        d.see("Ничего не нашлось")
        d.keyboard.press("esc")                                                         # сначала стирает набранное, потом закрывает
        d.see("Начните печатать")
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

    def test_settings(self) -> None:
        d = self.start()
        d.keyboard.press("win")
        d.see("Программы")
        d.click("Настройки")
        d.see("Экран", "Звук", "Язык и клавиатура", "Мышь", "Bluetooth", "Сеть", "Дата и время", "Диски", "Защита", "Обновление", "О системе")
        d.click("Язык и клавиатура")
        self.wait(lambda: d.apps["settings"].calls == ["language"])
        d.see(hidden=["Язык и клавиатура"])                                             # «Пуск» своё дело сделал
        d.settings.put("shell.language", "it")
        d.see("Disco dell’OS")                                                          # язык меняется сразу
        d.keyboard.press("win")
        d.click("Impostazioni")
        d.see("Lingua", "Dischi")
        d.settings.put("shell.language", "en")
        d.see("OS disk", "Language and keys")
        d.keyboard.press("esc")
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
        return {name: (x + 48 + 44 * n, 694) for n, name in enumerate(("bluetooth", "sound", "wifi"))}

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
        self.wait(lambda: d.at("EN")[0] > before)                                       # выключен — и места не занимает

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
        d.see("Рабочий стол", "Настройки стола", "Обновить", "Пуск")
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
        d.see("Дата и время")
        d.keyboard.press("esc")
        d.see(hidden=["Дата и время"])
        d.hand.click(700, 300, button=2)
        d.click("Настройки стола")
        self.wait(lambda: d.apps["settings"].calls == ["desk"])
        d.click("24.12.2026", button=2)
        d.click("Настройки: Дата и время")
        self.wait(lambda: d.apps["settings"].calls == ["desk", "time"])

    def test_opening_icons(self) -> None:
        d = self.start(disks={"evo": {"GAMES": {}, "APPS": {"Шахматы.app": {}}, "письмо.txt": b"x"}})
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
        d.see("Не получилось", "Нет программы, которая открывает такой файл", "Понятно")
        d.click("Понятно")
        d.see(hidden=["Не получилось"])
        d.keyboard.press("win")
        d.click("Шахматы")                                                              # нашлось в /evo/APPS
        self.wait(lambda: d.programs.started == ["/evo/APPS/Шахматы.app"])

    def test_consent(self) -> None:
        d = self.start(disks={"evo": {"APPS": {"Радио.app": {}}}})
        d.programs.asks = "net files strange"
        d.keyboard.press("win")
        d.click("Радио")
        d.see("«Радио» просит разрешения", "Просит разрешить:", "выходить в сеть", "читать файлы", "strange", hidden=["Добавить в программы"])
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
        wifi = (x - 40, 694)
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
        d.see("Открыть доступ")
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
        d.keyboard.press("menu")                                                        # клавишей — там, где скажет окно
        self.assertEqual(self.items(client, port)[1][1], 0xFFFFFFFF)
        d.see("Свернуть", "Закрыть", "Пуск")                                            # окно промолчало — обычное меню
        with self.assertRaises(host.OsError):
            client.call(shell, ABI["SHELL_MENU"], number, 0, data="Поздно\ncopy Скопировать".encode(), give=choice)
        d.keyboard.press("esc")
        d.hand.click(x, y, button=2)                                                    # по заголовку — тоже обычное, и сразу
        d.see("Свернуть", "Закрыть")

    def items(self, client, port):
        while True:
            event = client.receive(port, 5000)[0]
            if event.code == ABI["SCREEN_EV_ITEMS"]:
                return event.code, tuple(event.arg)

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
        d.keyboard.press("win")
        d.see("Открытые 2")                                                             # сколько их, видно, не открывая
        d.click("Открытые 2")
        d.see("свёрнуто", "Письмо", "Отчёт", hidden=["Wild Commander", "Открытых приложений нет"])
        d.tang.settle()
        left = d.at("Программы")[0] - 40                                                # левый край плиты «Пуска»
        row = lambda name: [p for p in d.places(name) if p[1] < 660 and abs(p[0] - (left + 72)) < 30][0]  # noqa: E731
        d.hand.click(row("Письмо")[0] + 4, row("Письмо")[1] - 4)                        # строка — окно выходит вперёд
        d.see(hidden=["Начните печатать", "свёрнуто"])                                  # и «Пуск» закрылся
        self.wait(lambda: count("Письмо") == 2)                                         # окно снова на экране
        d.keyboard.press("win")
        d.click("Открытые 2")
        d.see("Письмо", "Отчёт", "Начните печатать", hidden=["свёрнуто"])
        d.tang.settle()
        d.hand.click(left + 638, row("Отчёт")[1] - 4)                                   # крестик в конце строки
        d.see("Открытые 1", "Начните печатать", hidden=["Отчёт"])                       # окна нет, а «Пуск» остался
        d.keyboard.press("esc")
        self.wait(lambda: count("Отчёт") == 0 and count("Письмо") == 2)

    def test_console_opens_from_start(self) -> None:
        d = self.start(extra=("console", "terminal"))
        d.see("Диск ОС", hidden=["OS31"])                                           # сама она больше не открывается
        d.keyboard.press("win")
        d.click("Консоль")
        d.see("Console", "OS31", timeout=10)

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
        before = threads()
        for _ in range(3):                                                              # меню открылось и закрылось: его листов больше нет
            d.hand.click(700, 300, button=2)
            d.see("Пуск")
            d.keyboard.press("esc")
            d.see(hidden=["Пуск"])
        self.assertEqual(threads(), before)
        module["screen"].stop(restart=True)
        d.parts.append(Module("screen"))
        self.wait(lambda: threads() < before)
        module["shell"].stop(restart=True)                                              # дальше — то, что делает ядро
        d.parts.append(Module("shell"))
        d.see("Диск ОС", timeout=15)

    def test_languages_are_complete(self) -> None:
        keys = lambda name: {r.split(" ", 1)[0] for r in (SHELL / "words" / f"{name}.txt").read_text(encoding="utf-8").splitlines() if r and r[0] != "#"}  # noqa: E731
        for name in ("ru", "it"):
            self.assertEqual(keys("en") ^ keys(name), set(), name)


if __name__ == "__main__":
    unittest.main()
