"""«Настройки»: настоящие preferences, screen и shell; службы, о которых рассказывают вкладки, — заменители (fakes_preferences)."""
import re
import time
import unittest

from test_shell import host                                                             # он же показывает, где лежат стенды
from disks import RealDisks
from fakes_shell import GuardedDisks
from host import ABI, Module, OsError
from prefs import ROOT, ROWS, TABS, Prefs
from test_wall import plain

CTRL, SHIFT, PRESSED = ABI["INPUT_CTRL"], ABI["INPUT_SHIFT"], ABI["INPUT_PRESSED"]
KEYS = {"lctrl": 224, "lshift": 225, "lalt": 226, "rctrl": 228, "space": 44, "f": 9, "f9": 66, "esc": 41}
MARKS = {"lctrl": CTRL, "rctrl": CTRL, "lshift": SHIFT, "lalt": ABI["INPUT_ALT"]}
WORDS = {mark: dict(line.split(" ", 1) for line in (ROOT / f"common/options/{mark}.txt").read_text(encoding="utf-8").splitlines() if " " in line and not line.startswith("#")) for mark in ("en", "ru", "it")}


class PreferencesTest(unittest.TestCase):
    def start(self, tab: str = "desk", **how) -> Prefs:
        self.d = Prefs(**how)
        self.addCleanup(self.d.stop)
        if tab:
            self.d.show(tab)
        return self.d

    def wait(self, what, timeout: float = 6) -> None:
        end = time.monotonic() + timeout
        while not what():
            self.assertLess(time.monotonic(), end, self.d.tang.lines())
            time.sleep(0.01)

    def becomes(self, key: str, value: str | None) -> None:
        self.wait(lambda: self.d.settings.text(key) == value)

    def chord(self, *names: str, win: bool = False) -> None:
        """Нажать клавиши одну за другой и отпустить в обратном порядке."""
        marks = ABI["INPUT_GUI"] if win else 0
        for name in names:
            marks |= MARKS.get(name, 0)
            self.d.input.tell(ABI["INPUT_EV_KEY"], 1, KEYS[name] | PRESSED | marks, 0, 0)
        for name in reversed(names):
            marks &= ~MARKS.get(name, 0)
            self.d.input.tell(ABI["INPUT_EV_KEY"], 1, KEYS[name] | marks, 0, 0)


class WindowTest(PreferencesTest):
    def test_every_tab(self) -> None:
        d = self.start()
        titles = [WORDS["ru"]["tab." + tab] for tab in TABS]
        self.assertEqual(len(titles), 13)
        d.see(*titles)
        for title in titles:
            x, y = [at for at in d.places(title) if at[0] < 320][0]
            d.hand.click(x + 6, y - 4)
            self.wait(lambda t=title: d.title() == t.replace(" ", ""))
        self.assertIsNone(d.tang.failure or None)

    def test_margins(self) -> None:
        """Столбец разделов: до рамки окна слева и до черты справа поровну. Рамка того же цвета, что и столбец, — её семь точек тоже поле."""
        d = self.start()
        boxes = [box for box in d.tang.boxes(1120, 600) if box[2] < 250 and box[2] - box[0] > 200]
        self.assertTrue(boxes)
        self.assertEqual({(7 + box[0], 249 - box[2]) for box in boxes}, {(15, 15)})

    def heights(self, language: str) -> None:
        """Слово пользователя: кнопки одной высоты и между ними хотя бы точка — при любом размере картинки и на любом языке."""
        self.assertIn("pitch - 4", (ROOT / "preferences/src/lib.rs").read_text(encoding="utf-8"))
        words = WORDS[language]
        d = self.start("", settings={"shell_language": language})
        d.see("14:04")
        d.ask("desk")
        for size in ("100", "95", "90"):
            with self.subTest(size=size):
                if size != "100":
                    d.settings.put("screen.size", size)
                rows = []

                def found() -> bool:
                    d.tang.settle()
                    rows[:] = [min(place)[1] for tab in TABS if (place := [at for at in d.places(words["tab." + tab]) if at[0] < 320])]
                    return len(rows) == len(TABS) and len({b - a for a, b in zip(rows, rows[1:])}) == 1
                self.wait(found, 10)                                                    # слова не обрезаны и не разбиты на две строки
                self.assertGreaterEqual(rows[1] - rows[0], 33)

    def test_tabs_have_one_height_in_russian(self) -> None:
        self.heights("ru")

    def test_tabs_have_one_height_in_english(self) -> None:
        self.heights("en")

    def test_tabs_have_one_height_in_italian(self) -> None:
        self.heights("it")

    def access(self, **settings) -> Prefs:
        """Вкладка «Сеть»: одна программа ОС, две с диска — у одной есть ярлык — и служба, у каждой свои дела в сети."""
        disks = {"sys": {"SYSTEM31": {"APPS": {"Music.app": {"program.elf": b""}, "Viewer.app": {"program.elf": b""}}}}, "evo": {}}
        link = {"shell_app_1": "\n".join(("/evo/APPS/chess.app", "games", b"c".hex() * 32, "", ""))}
        d = self.start("", disks=disks, settings=link | settings)
        d.apps_service.papers |= {
            "/sys/SYSTEM31/APPS/Music.app": ("music", "files net sound", "theme media\ntitle Music\ntitle.ru Музыка"),
            "/sys/SYSTEM31/APPS/Viewer.app": ("viewer", "files", "theme media\ntitle.ru Просмотр"),
            "/evo/APPS/chess.app": ("chess", "net", "theme games\ntitle Chess\ntitle.ru Шахматы"),
        }
        d.apps_service.consents = {b"c" * 32: ("chess", "net"), b"r" * 32: ("Radio", "net programs"), b"q" * 32: ("Radio", "net"), b"n" * 32: ("notes", "files")}
        d.net.talk("chess", "chess.example.org")
        d.net.talk("chess", "", (192, 168, 1, 9), state="CONNECTS")
        d.net.talk("smb", "", (192, 168, 1, 23), came=True)
        d.net.talk("weather", "", (0, 0, 0, 0), state="OPEN")
        d.show("access.apps")
        return d

    def test_who_may_use_the_network(self) -> None:
        d = self.access(net_access_viewer="none")
        d.see("Доступ программ", "Кому можно в интернет", "Шахматы", "Сейчас: chess.example.org и ещё 1", "Музыка", "Сейчас не в сети", "Radio")
        rows = [min(y for x, y in d.places(name) if x > d.left()) for name in ("Шахматы", "Музыка", "Radio", "viewer")]
        self.assertEqual(rows, sorted(rows))                                            # кто в сети сейчас — первым; правило без программы — в конце
        self.assertEqual(len([at for at in d.places("Radio") if at[0] > d.left()]), 1)  # разрешений два, правило одно
        self.assertFalse(d.places("notes"))                                             # сеть ей не нужна
        d.scroll(240)
        d.see("Службы OS31", "Погода", "Проверка программ")
        d.scroll(480)
        d.see("Консоль", "Подключён: 192.168.1.23", "только домашняя сеть", "Нет подключений", "Клавиатура и мышь по сети")

    def test_access_is_changed_in_the_list(self) -> None:
        d = self.access()
        d.press("Radio", "Интернет и домашняя сеть")
        d.see("Без сети")
        d.click("Только домашняя сеть")
        self.becomes("net.access..radio", "home")
        d.press("Radio", "Только домашняя сеть")
        d.see("Без сети")
        d.click("Без сети")
        self.becomes("net.access..radio", "none")
        d.press("Radio", "Без сети")
        d.see("Только домашняя сеть")
        x, y = d.at("Только домашняя сеть")                                             # первый пункт списка — строкой выше второго: слова те же, что и в строках окна
        self.d.hand.click(x, y - 38)
        self.becomes("net.access..radio", None)

    def test_connections_come_and_go_in_the_list(self) -> None:
        d = self.access()
        d.see("Сейчас: chess.example.org и ещё 1")
        d.net.talks.clear()
        d.net.talk("music", "radio.example.org")
        d.see("Сейчас: radio.example.org", hidden=["chess.example.org"])
        rows = [min(y for x, y in d.places(name) if x > d.left()) for name in ("Шахматы", "Музыка")]
        self.assertEqual(rows, sorted(rows))                                            # строки под рукой не прыгают

    def test_open_at_row(self) -> None:
        d = self.start("proxy.on")
        d.see("Прокси-сервер", "Сеть")
        d.ask("mouse")
        d.see("Скорость указателя", hidden=["Прокси-сервер"])
        with self.assertRaises(OsError) as error:
            d.ask("no.such.row")
        self.assertEqual(error.exception.status, ABI["OS_E_NOT_FOUND"])

    def test_close_and_open_again(self) -> None:
        d = self.start()
        d.hand.click(1190, 30)
        d.see("Диск ОС", hidden=["Рабочий стол"])
        d.window.stop()                                                                 # на плате её память освобождает ядро, а новый вызов запускает заново
        d.parts.append(Module("preferences"))

        def opens() -> bool:
            try:
                d.ask("mouse")
            except OsError:
                return False
            return True
        self.wait(opens)
        d.see("Скорость указателя")

    def rows(self, tabs: list) -> None:
        """Каждая строка из общей таблицы (по ней ищет и «Пуск») есть на своей вкладке и оказывается на виду."""
        d = self.start()
        for tab in tabs:
            for row in ROWS[tab]:
                with self.subTest(row=row):
                    d.ask(row)
                    title = WORDS["ru"][row]
                    self.wait(lambda: any(at[0] > d.left() and at[1] > 105 for at in d.places(title)), 4)

    def test_rows_of_the_first_tabs(self) -> None:
        self.rows(TABS[:4])

    def test_rows_of_the_middle_tabs(self) -> None:
        self.rows(TABS[4:8])

    def test_rows_of_the_last_tabs(self) -> None:
        self.rows(TABS[8:])

    def test_search(self) -> None:
        d = self.start()
        d.keyboard.type("прокси")
        d.see("Найдено", "Прокси-сервер")
        d.keyboard.press("\r")
        d.see("Прокси-сервер", "Ходить через прокси", hidden=["Найдено"])
        d.keyboard.type("ъъъ")
        d.see("Ничего не нашлось")
        d.keyboard.press("esc")
        d.see(hidden=["Ничего не нашлось"])

    def test_search_field_shows_the_input(self) -> None:
        """Щёлкнули по полю поиска — видно, что ввод начался, ещё до первой буквы: справа в поле язык ввода."""
        d = self.start()
        d.see("Искать")
        d.tang.settle()
        x, y = d.at("Искать")
        mark = lambda text: any(x + 100 < at[0] < x + 260 and abs(at[1] - y) < 12 for at in d.places(text))
        self.assertFalse(mark("EN"))
        for leave in (lambda: d.keyboard.press("esc"), lambda: d.hand.click(x + 500, y - 4)):
            d.hand.click(x + 40, y - 4)
            self.wait(lambda: mark("EN"))
            leave()
            self.wait(lambda: not mark("EN"))
        d.hand.click(x + 40, y - 4)
        self.wait(lambda: mark("EN"))
        d.keyboard.speak(1)                                                             # сменили язык — поле говорит сразу
        self.wait(lambda: mark("RU"))
        d.keyboard.type("прокси")
        d.see("Найдено", "Прокси-сервер")
        self.assertTrue(mark("RU"))
        d.settings.put("input.languages", "ru")                                         # язык остался один: писать о нём нечего
        d.keyboard.speak(1)
        self.wait(lambda: not mark("RU"))

    def test_keys(self) -> None:
        d = self.start("mouse")
        d.keyboard.press("\t")                                                          # первое управление вкладки — ползунок
        d.see("Изменить")
        d.keyboard.press("right")
        self.becomes("screen.mouse", "6")
        d.keyboard.press("left")
        d.keyboard.press("left")
        self.becomes("screen.mouse", "4")
        d.keyboard.press("\t")
        d.see("Нажать")
        d.keyboard.press("\r")                                                          # «Вернуть обычное» или выключатель — нажимается
        self.wait(lambda: d.settings.text("screen.mouse") is None or d.settings.text("screen.mouse.accel") == "no")

    def test_right_button(self) -> None:
        d = self.start("mouse", settings={"screen_doubleclick": "900"})
        press = d.at("Скорость двойного щелчка")
        d.hand.click(*press, button=2)
        # Меню — у указателя: пункт стоит рядом с местом щелчка, а такая же ссылка в строке — далеко справа или уже под меню.
        near = lambda: [at for at in d.places("Вернуть обычное") if abs(at[0] - press[0]) < 150]
        self.wait(near)
        d.tang.settle()
        menu, = near()
        d.hand.click(menu[0] + 6, menu[1] - 4)
        self.becomes("screen.doubleclick", None)

    def test_language_changes_at_once(self) -> None:
        d = self.start("language")
        d.click("Italiano")
        d.see(WORDS["it"]["tab.desk"], WORDS["it"]["tab.about"], WORDS["it"]["settings"], hidden=[WORDS["ru"]["settings"]])  # и заголовок окна
        self.assertEqual(d.settings.text("shell.language"), "it")

    def test_error_is_said(self) -> None:
        d = self.start("internet.sync")                                                 # строка ниже погоды: окно само прокрутится к ней
        d.internet.status = ABI["OS_E_IO"]
        d.click("Сверить сейчас")
        d.see("Хорошо")
        d.keyboard.press("esc")
        d.see(hidden=["Хорошо"])


class LooksTest(PreferencesTest):
    def test_desk(self) -> None:
        d = self.start("desk")
        d.click("macOS")
        self.becomes("shell.garden", "macos")
        d.see("Вернуть обычное")                                                        # эта строка появилась и сдвинула остальные
        d.click("Светлая")
        self.becomes("screen.theme", "light")
        self.wait(lambda: len(d.places("Вернуть обычное")) == 2)                        # и вторая — тоже: щёлкать, пока строки едут, рано
        d.tang.settle()
        d.click("Вернуть обычное")
        self.wait(lambda: "macos" not in str(d.settings.text("shell.garden")) or d.settings.text("screen.theme") is None)

    def test_wallpaper(self) -> None:
        d = self.start("desk", disks={"sys": {}, "evo": {"Фото": {"Море.jpg": plain((40, 90, 160)), "Письмо.txt": b"x"}}}, pictures=True)   # обои — картинка: нужны модули форматов
        d.press("Обои", "Выбрать")
        d.see("Карта Evo")
        x, y = max(d.places("Карта Evo"))
        d.hand.click(x + 6, y - 4)
        d.see("Фото")
        d.click("Фото")
        d.see("Море.jpg", hidden=["Письмо.txt"])                                        # видны только картинки
        d.click("Море.jpg")
        self.becomes("shell.wallpaper", "/evo/Фото/Море.jpg")
        d.see("/evo/Фото/Море.jpg")
        d.click("Убрать")
        self.becomes("shell.wallpaper", None)

    def test_evo_disks(self) -> None:
        d = self.start("disks", disks={"sys": {}, "evo": {}, "evo_sd1": {}, "evo_nemo2": {}}, boot=ABI["EVO_NEMO_MASTER"])
        d.see("Nemo HDD Master", "Nemo HDD Slave", "Карта Evo", "/evo-nemo2", "/evo-sd1")
        d.see("Запись на диски Evo")
        d.ask("desk")
        d.press("Обои", "Выбрать")
        self.wait(lambda: len([at for at in d.places("Nemo HDD Master") if at[0] > d.left()]) == 1)

    def test_absent_card(self) -> None:
        """Карты в гнезде нет — так и сказано, а не просто пустая строка."""
        d = self.start(None, disks={"sys": {}, "evo": {}, "evo_sd1": {}, "usb": {}})
        d.disks.states |= {"evo-sd1": ABI["FILES_VOLUME_EMPTY"], "usb": ABI["FILES_VOLUME_STRANGE"]}
        d.show("disks")
        d.see("/evo-sd1 · не вставлена или не отвечает", "/usb · не удалось прочитать", "/evo · свободно")

    def test_system_disk(self) -> None:
        d = self.start("disks")
        d.see("свободно")                                                               # список дисков прочитан: больше страница не вырастет
        at = d.places("Показывать диск ОС")
        d.scroll(480)
        self.wait(lambda: d.places("Показывать диск ОС") not in ([], at))               # строка была видна и до прокрутки: щёлкаем, когда она доехала
        d.switch("Показывать диск ОС")
        self.becomes("explorer.system", "no")
        d.ask("desk")
        d.press("Обои", "Выбрать")
        d.see("Карта Evo")
        self.assertEqual([at for at in d.places("Диск ОС") if at[0] > d.left()], [])    # картинку там не ищут

    def test_settings_are_saved_to_system_disk(self) -> None:
        d = self.start("about", settings={"explorer_system": "no"})
        d.press("Сохранить в файл", "Сохранить")
        d.see("Диск ОС")                                                                # другого места для записи может и не быть

    def test_widgets(self) -> None:
        d = self.start("w.clock")
        d.switch("Часы")
        self.becomes("shell.hide", "clock")
        d.switch("Часы")
        self.becomes("shell.hide", None)
        d.press("Часы", "Поверх")
        self.becomes("shell.over", "clock")

    def test_risky_goes_back(self) -> None:
        d = self.start("screen")
        d.click("50 Гц")
        self.becomes("screen.hz", "50")
        d.see("Вернётся само через")
        host.advance(16000)
        self.becomes("screen.hz", None)
        d.see(hidden=["Вернётся само через"])

    def test_risky_is_not_forgotten(self) -> None:
        """Картинка пропала, и Evo выключили, не дождавшись: прежнее вернётся при следующем запуске, а не останется навсегда."""
        d = self.start("screen", settings={"screen_hz": "50", "screen_size": "90", "preferences_trial_0": "screen.hz", "preferences_trial_1": "screen.size\n95"})
        self.becomes("screen.hz", None)
        self.becomes("screen.size", "95")
        self.wait(lambda: not any(key.startswith("preferences.trial.") for key in d.settings.values))
        d.see("50 Гц")
        d.tang.settle()                                                                 # размер картинки сменился, и страница сложилась заново
        for _ in range(40):                                                             # и указатель стоит уже не там, где его помнит рука: в угол, а оттуда — счёт
            d.input.move(-100, -100)
        d.hand.at, d.hand.rest = [0, 0], [0, 0]
        d.click("50 Гц")
        d.see("Вернётся само через")
        self.assertEqual(d.settings.text("preferences.trial.0"), "screen.hz")           # записано до того, как сменилось
        self.assertLess(d.settings.log.index("preferences.trial.0"), d.settings.log.index("screen.hz"))
        d.click("Оставить")
        self.becomes("preferences.trial.0", None)
        self.assertEqual(d.settings.text("screen.hz"), "50")

    def test_risky_not_saved(self) -> None:
        d = self.start("screen")
        for refused in ("screen.hz", "preferences.trial.0"):
            d.settings.refused = refused
            d.click("50 Гц")
            d.reads(WORDS["ru"]["error.setting"])
            d.see(hidden=["Вернётся само через"])
            self.assertIsNone(d.settings.text("screen.hz"))
            self.assertIsNone(d.settings.text("preferences.trial.0"))
            d.keyboard.press("esc")
            d.see(hidden=[WORDS["ru"]["error.setting"]])

    def test_risky_kept(self) -> None:
        d = self.start("screen")
        d.click("50 Гц")
        d.see("Вернётся само через")
        d.click("Оставить")
        d.see(hidden=["Вернётся само через"])
        host.advance(16000)
        time.sleep(0.4)
        self.assertEqual(d.settings.text("screen.hz"), "50")

    def test_slider(self) -> None:
        d = self.start("light")
        _, y = d.at("Светодиод на плате")
        d.hand.to(1040, y + 8)
        d.input.move(buttons=1)
        time.sleep(0.05)
        self.assertIsNone(d.settings.text("light.brightness"))                          # пока тащат, на диск не пишется
        d.input.move(buttons=0)
        self.wait(lambda: int(d.settings.text("light.brightness") or 0) > 80)

    def test_sound(self) -> None:
        d = self.start("sound")
        d.see("PCM5102", "WH-1000XM5", "70 %")
        d.press("WH-1000XM5", "Сюда")
        self.wait(lambda: any(call[:2] == ("CHOOSE", 2) for call in d.audio.calls))
        d.switch("Без звука")
        self.wait(lambda: any(call[0] == "VOLUME" and call[3] == 1 for call in d.audio.calls))
        d.scroll(600)
        d.see("Vangelis — Pulstar", "player", "80 %")

    def test_no_sound(self) -> None:
        d = self.start("sound", without=("audio",))
        d.see(WORDS["ru"]["sound.none"])


class PeopleTest(PreferencesTest):
    def test_input_languages(self) -> None:
        d = self.start("language")
        d.see("RU", "EN", "С него начинаем")
        d.click("Добавить язык")
        d.see("Українська")
        d.keyboard.type("ital")
        d.see(hidden=["Українська"])
        d.keyboard.type("ццц")                                                          # такого языка нет: клавиши списка ничего не делают
        for key in ("down", "up", "\t", "end", "home", "pgdn", "pgup", "\r"):
            d.keyboard.press(key)
        for _ in "ццц":
            d.keyboard.press("\b")
        d.see("Italiano")
        d.keyboard.press("\r")
        self.becomes("input.languages", "ru en it")
        d.see("IT")
        d.press("RU", "Убрать")
        self.becomes("input.languages", "en it")
        d.see("EN", "IT", hidden=["RU"])
        d.tang.settle()
        x, y = [at for at in d.places("Убрать") if at[0] > d.left()][0]                 # в первой строке — только стрелка «вниз», слева от «Убрать»
        d.hand.to(x - 41, y + 6)
        d.see("Ниже в списке")                                                          # кнопка без слов говорит о себе подсказкой

    def test_ready_keys(self) -> None:
        d = self.start("language")
        self.assertNotIn("Caps Lock", " ".join(d.see("Своё…")))                         # слово пользователя
        d.click("Shift + Alt")
        self.becomes("input.switch", "alt-shift")

    def test_own_keys(self) -> None:
        d = self.start("language")
        d.click("Своё…")
        d.see("Отмена")
        self.chord("lshift", "f")                                                       # этим печатают
        d.see("Добавьте к ним")
        self.assertIsNone(d.settings.text("input.switch"))
        self.chord("rctrl", "space")
        self.becomes("input.switch", "ctrl-space")
        d.see("Ctrl + пробел", hidden=["Отмена"])
        d.click("Ctrl + пробел")                                                        # снова — выбрать другое
        d.see("Отмена")
        self.chord("rctrl")
        self.becomes("input.switch", "rctrl")
        d.see("правый Ctrl", hidden=["Отмена"])
        d.click("правый Ctrl")
        d.see("Отмена")
        self.chord("lctrl", "lalt")
        self.becomes("input.switch", "ctrl-alt")
        d.see("Ctrl + Alt", hidden=["Отмена"])
        d.click("Ctrl + Alt")
        d.see("Отмена")
        self.chord("f9")
        self.becomes("input.switch", "key66")
        d.see("F9", hidden=["Отмена"])
        d.click("F9")
        d.see("Отмена")
        self.chord("space", win=True)
        self.becomes("input.switch", "gui-space")                                       # а это — одно из готовых
        d.see("Своё…", hidden=["Отмена"])
        d.click("Своё…")
        d.see("Отмена")
        self.chord("esc")
        d.see(hidden=["Отмена"])
        self.assertEqual(d.settings.text("input.switch"), "gui-space")

    def test_mouse(self) -> None:
        d = self.start("pointer.color")
        d.click("Чёрный")
        self.becomes("screen.pointer", "black")
        d.ask("mouse.list")
        d.see("MX Master 3S")

    def test_double_click(self) -> None:
        d = self.start("mouse.try")
        x, y = d.at(WORDS["ru"]["mouse.here"])
        d.hand.click(x, y)
        d.hand.click(x, y)
        d.see(WORDS["ru"]["mouse.good"])

    def test_bluetooth(self) -> None:
        d = self.start("bluetooth")
        d.see("WH-1000XM5", "заряд 80 %", "MX Master 3S")
        d.press("WH-1000XM5", WORDS["ru"]["air.part"])
        self.wait(lambda: ("CONNECT", 0, 0, "01") in d.air.calls)
        d.press("MX Master 3S", "Забыть")
        d.see("Нет")
        d.click("Нет")
        d.see(hidden=["Нет"])
        self.assertIn("MX Master 3S", d.air.devices)
        d.press("MX Master 3S", "Забыть")
        d.yes()
        self.wait(lambda: "MX Master 3S" not in d.air.devices)

    def test_pairing(self) -> None:
        d = self.start("air.search")
        d.press("Найти рядом", "Искать")
        d.see("Pixel 9")
        d.press("Pixel 9", WORDS["ru"]["air.pair"])
        self.wait(lambda: ("PAIR", 0, 0, "03") in d.air.calls)
        d.air.question, d.air.code = ABI["BLUETOOTH_CONFIRM"], 42
        d.air.tell()
        d.see("000042")
        d.yes()
        self.wait(lambda: ("ANSWER", 1, 0, "") in d.air.calls)
        d.air.tell("PAIRED", ABI["BLUETOOTH_WHY_SILENT"])
        d.see(WORDS["ru"]["air.failed"])

    def test_no_bluetooth(self) -> None:
        d = self.start("bluetooth", without=("air",))
        d.see(WORDS["ru"]["air.absent"])


class OutsideTest(PreferencesTest):
    def test_join(self) -> None:
        d = self.start("network")
        d.see("Дом", "Кафе", "Сосед")
        d.press("Дом", "Подключиться")
        d.see("Пароль")
        d.keyboard.type("wrong pass")
        self.assertFalse(d.places("wrong"))                                             # пароль — точками
        d.keyboard.press("\r")
        d.see("ароль не подош")
        for _ in "wrong pass":
            d.keyboard.press("\b")
        d.see(hidden=["•"])
        d.keyboard.type("secret78")
        d.wifi.networks = (("Дом", "secret78", -50), *d.wifi.networks[1:])
        d.keyboard.press("\r")
        d.see(WORDS["ru"]["wifi.here"], hidden=["Пароль"])
        self.assertEqual(d.wifi.current, "Дом")
        d.press("Дом", "Забыть")
        d.yes()
        self.wait(lambda: d.wifi.known == [])

    def test_wifi_switch(self) -> None:
        d = self.start("network")
        d.switch("Wi-Fi")
        self.wait(lambda: not d.wifi.on)
        d.see(hidden=["Кафе"])

    def test_address(self) -> None:
        d = self.start("net.way")
        d.click(WORDS["ru"]["net.hand"])
        d.see("Отмена", "192.168.1.118/")
        for _ in range(20):
            d.keyboard.press("\b")
        d.keyboard.type("192.168.1.300/24")
        for _ in range(3):
            d.keyboard.press("\r")
        self.assertIsNone(d.settings.text("net.wifi.address"))                          # такого адреса не бывает
        d.see("Отмена")

    def test_proxy(self) -> None:
        d = self.start("proxy.on")
        d.switch("Ходить через прокси")
        self.becomes("net.proxy.on", "yes")

    def test_shares(self) -> None:
        d = self.start("share.smb")
        d.shares["smb"].guests = 1
        d.see(r"\\OS31 · 192.168.1.118 · имя anna", "192.168.1.2")                       # по имени папку и открывают; адрес — запасной
        d.gear(WORDS["ru"]["share.smb"])                                              # шестерёнка слева от выключателя: сменить, не закрывая доступ
        d.see("Отмена", "Пароль", "Язык ввода:", "Caps Lock: выкл", "Num Lock: вкл")       # пароль скрыт — видно, чем его набирают
        d.keyboard.press("esc")
        d.see(hidden=["Отмена"])
        self.assertEqual(d.settings.text("smb.password"), "x")                         # передумали — всё как было
        d.switch(WORDS["ru"]["share.smb"])                                            # закрыть: имя и пароль остаются
        self.becomes("smb.open", "no")
        d.see(WORDS["ru"]["share.kept"], "anna", hidden=["имя anna", "192.168.1.2"])
        self.assertEqual((d.settings.text("smb.user"), d.settings.text("smb.password")), ("anna", "x"))
        d.switch(WORDS["ru"]["share.smb"])                                            # открыть — сразу, без вопросов
        self.becomes("smb.open", None)
        d.see("имя anna", hidden=["Отмена"])
        d.settings.put("smb.open", "no")                                                # закрыли на плашке сети — видно и здесь
        d.see(WORDS["ru"]["share.kept"])
        d.click(WORDS["ru"]["forget"])
        d.see(WORDS["ru"]["ask.share"])
        d.yes()
        self.wait(lambda: not [key for key in d.settings.values if key.startswith("smb.")])
        d.see(hidden=[WORDS["ru"]["ask.share"]])
        d.see(hidden=[WORDS["ru"]["share.kept"]])
        d.tang.settle()
        d.switch(WORDS["ru"]["share.smb"])                                            # теперь их снова спросят
        d.see("Отмена", "Пароль")

    def test_hints_at_icons(self) -> None:
        """Кнопка без слов говорит о себе подсказкой: шестерёнка доступа."""
        d = self.start("share.smb")
        d.see("имя anna")
        d.tang.settle()
        _, y = [at for at in d.places(WORDS["ru"]["share.smb"]) if at[0] > d.left()][-1]
        gear = (d.edge() - 88, y + 6)                                                   # там же, куда нажимает d.gear
        d.hand.to(*gear)
        d.see("Сменить имя и пароль")
        d.hand.to(gear[0] - 300, gear[1])
        d.see(hidden=["Сменить имя и пароль"])
        d.settings.put("shell.hints", "no")                                             # подсказки выключены в «Настройках»
        d.hand.to(*gear)
        time.sleep(1.2)
        self.assertFalse(any("Сменить имя и пароль" in line for line in d.tang.lines()))

    def test_city(self) -> None:
        d = self.start("zone.city")
        d.press(WORDS["ru"]["zone.city"], "Выбрать")
        d.see("Tokyo", "EN")                                                            # справа от заголовка — язык ввода
        mark, row = d.tang.where("EN"), d.tang.where("Tokyo")
        self.assertGreater(mark[0], row[0] + 300)                                       # справа
        self.assertLess(mark[1], row[1])                                                # и выше списка, на уровне заголовка
        d.keyboard.speak(1)                                                             # язык сменили — надпись меняется сразу
        d.see("RU", hidden=["EN"])
        d.keyboard.speak(0)
        d.see("EN", hidden=["RU"])
        d.keyboard.type("lond")
        d.see(hidden=["Tokyo"])
        d.keyboard.press("\r")
        self.becomes("clock.zone", "London")

    def test_weather(self) -> None:
        """Место для погоды ищут по названию в интернете; рядом выбирают службу погоды."""
        d = self.start("weather.place")
        d.see("Погода", "Место", "Служба погоды", "Open-Meteo", "wttr.in", hidden=["Сейчас"])    # места нет — нет и «сейчас»
        d.press("Место", "Выбрать")
        d.see("Наберите название", "EN")                                                # что делать, написано в самом окне
        d.keyboard.type("тр")
        d.keyboard.type("ен")
        d.see("Тренто", "Трентино-Альто-Адидже, Италия", "Трентола-Дучента", "Кампания, Италия")
        self.assertEqual(d.weather.asked[-1], ("трен", "ru"))                            # ответ — на языке системы
        self.assertLessEqual(len(d.weather.asked), 2)                                   # спрашивают не на каждую букву
        d.keyboard.press("\r")
        for key, value in (("weather.place", "Тренто"), ("weather.at", "46.07,11.12"), ("weather.country", "IT")):
            self.becomes(key, value)                                                    # координаты — до сотых: около километра
        d.see("Тренто, IT", "Сейчас", "+3°, пасмурно", hidden=["Трентола"])
        d.click("wttr.in")
        self.becomes("weather.source", "wttr.in")
        d.click("Обновить")
        self.wait(lambda: d.weather.refreshed == 1)
        d.weather.now.update(state=ABI["WEATHER_SILENT"])                                # служба погоды не ответила — прежнее видно
        d.see("+3°, пасмурно · Служба погоды не ответила")
        d.press("Место", "Выбрать")                                                     # чего нет в справочнике — координатами
        d.keyboard.type("45.5, ")
        d.keyboard.type("-73.55")
        d.see("45.50, -73.55", "точка с этими координатами")
        d.keyboard.press("\r")
        self.becomes("weather.at", "45.50,-73.55")
        self.becomes("weather.place", "45.50, -73.55")
        self.becomes("weather.country", None)
        d.press("Место", "Выбрать")
        d.keyboard.type("qqq")
        d.see("Ничего не нашлось")
        d.weather.silent = True                                                         # справочник молчит — так и сказано
        d.keyboard.type("w")
        d.see("Справочник мест не ответил")
        d.keyboard.press("esc")
        d.see(hidden=["Справочник мест"])

    def test_weather_enter_is_not_too_early(self) -> None:
        """Дописали название и сразу нажали Enter: в списке ещё ответ на прежние буквы, и выбирать из него нельзя."""
        d = self.start("weather.place")
        d.press("Место", "Выбрать")
        d.see("Наберите название")
        d.keyboard.type("тр")
        d.see("Тренто", "Трентола-Дучента")
        d.keyboard.type("ентол")
        d.keyboard.press("\r")
        d.see("Трентола-Дучента", hidden=["Трентино-Альто-Адидже, Италия"])
        self.assertIsNone(d.settings.text("weather.place"))
        d.keyboard.press("\r")
        self.becomes("weather.place", "Трентола-Дучента")

    def test_weather_place_is_whole(self) -> None:
        """Место — это координаты, страна и название. Название не записалось — и остальное прежнее: погода не станет чужой."""
        d = self.start("weather.place", settings={"weather.place": "Рим", "weather.at": "41.89,12.48"})
        d.settings.refused = "weather.place"
        d.press("Место", "Выбрать")
        d.see("Наберите название")
        d.keyboard.type("трен")
        d.see("Тренто")
        d.keyboard.press("\r")
        self.wait(lambda: d.settings.log.count("weather.at") == 2)
        self.becomes("weather.at", "41.89,12.48")
        self.becomes("weather.place", "Рим")
        self.becomes("weather.country", None)

    def test_every_switch_can_be_found(self) -> None:
        """Каждый переключатель и выбор на вкладках стоит в общей таблице: иначе поиск настроек и «Пуск» его не знают."""
        import re
        shown = {name for file in (ROOT / "preferences/src/tabs").glob("*.rs")
                 for name in re.findall(r'\bp\.(?:yes|choice|number|switch)\(\s*"([a-z.]+)"', file.read_text(encoding="utf-8"))}
        # Эти видны не всегда: вид прокси — когда он включён, выбор выхода самой ОС — когда выходов несколько.
        self.assertEqual(shown - {row for rows in ROWS.values() for row in rows}, {"proxy.kind", "sound.auto"})

    def test_sync(self) -> None:
        d = self.start("internet.sync")                                                 # строка ниже погоды: окно само прокрутится к ней
        d.click("Сверить сейчас")
        self.wait(lambda: d.internet.asked == 1)
        d.ask("time.hours")
        d.see("Неделя начинается")                                                      # окно прокрутилось до конца вкладки
        d.click("12 часов")
        self.becomes("clock.hours", "12")

    def test_time_by_hand(self) -> None:
        d = self.start("time")
        d.click("Поставить вручную")
        d.see("Отмена")
        for _ in range(8):
            d.keyboard.press("\b")
        d.keyboard.type("25:00")
        d.keyboard.press("\r")
        d.keyboard.press("\r")
        d.see(WORDS["ru"]["form.time"])
        self.assertEqual(d.time.sets, [])


class SystemTest(PreferencesTest):
    def test_new_applications(self) -> None:
        d = self.start("apps.new")
        d.click("Не добавлять")
        self.wait(lambda: d.settings.text("shell.newapps") == "no")
        d.click("Спросить")
        self.wait(lambda: d.settings.text("shell.newapps") in (None, "ask"))

    def test_apps(self) -> None:
        d = self.start("apps")
        d.see("Радио")
        d.see("выходить в сеть")
        d.press("Радио", WORDS["ru"]["stop"])
        d.see("Закрыть приложение?")
        d.yes()
        self.wait(lambda: not d.apps_service.working)

    def test_cache(self) -> None:
        d = self.start("cache.clean")
        d.see("Карта Tang, папка SYSTEM31/CACHE: 5 МБ · программ: 4")                   # где он и сколько занимает
        d.click("Очистить")
        self.wait(lambda: d.apps_service.calls == ["CLEAN"])
        d.see("3 МБ", "Карта Tang, папка SYSTEM31/CACHE: пусто")

    def test_nowhere_for_the_cache(self) -> None:
        d = self.start(None)
        d.apps_service.cache = []
        d.show("cache.clean")
        d.see("Держать их негде: нужна карта памяти в Tang.")

    def test_where_the_cache_lives(self) -> None:
        """Быстрых дисков больше одного — человек выбирает, на каком кэш. Есть что переносить — ОС спрашивает, брать ли копии с собой."""
        home = ABI["PROGRAMS_CACHE_HOME"]
        d = self.start(None)
        d.show("cache.clean")
        d.see("Карта Tang, папка SYSTEM31/CACHE", hidden=["Где хранить"])               # диск один: выбирать не из чего
        cache = d.apps_service.cache = [["/fast/SYSTEM31/CACHE", 0, 0, 0, 0], ["/tang/SYSTEM31/CACHE", 5120, 4, home, 0]]
        d.ask("cache.clean")
        d.see("Где хранить", "Карта Tang, папка SYSTEM31/CACHE: 5 МБ · программ: 4")
        d.click("fast")
        d.see("Скопировать кэш", "с прежнего диска?", "С прежнего диска кэш уберётся в любом")
        for back in (lambda: d.keyboard.press("esc"), lambda: d.click("Отмена")):       # передумал: всё осталось как было
            d.see("Отмена")
            back()
            d.see("Освободить место", hidden=["Отмена"])
            self.assertEqual(d.apps_service.calls, [])
            d.click("fast")
        d.yes()
        self.wait(lambda: d.apps_service.calls == [("fast", 1)])
        d.see("fast, папка SYSTEM31/CACHE: пусто")
        cache[0][1:3] = 700, 2                                                          # теперь копии там, и вопрос тот же
        d.ask("cache.clean")
        d.click("Карта Tang")
        d.see("с прежнего диска?")
        d.click("Нет  ")                                                               # кнопка: в самом вопросе есть такое же слово, но в кавычках
        self.wait(lambda: d.apps_service.calls[1:] == [("tang", 0)])

    def test_cache_on_its_way(self) -> None:
        """Копии переносятся — видно, сколько осталось, и число меняется само. Выбранного диска нет — и это сказано."""
        home, away = ABI["PROGRAMS_CACHE_HOME"], ABI["PROGRAMS_CACHE_AWAY"]
        d = self.start(None)
        cache = d.apps_service.cache = [["/fast/SYSTEM31/CACHE", 0, 0, home, 3], ["/tang/SYSTEM31/CACHE", 5120, 4, 0, 0]]
        d.show("cache.clean")
        d.see("fast, папка SYSTEM31/CACHE: переношу копии, осталось 3")
        cache[0][1:] = 5120, 4, home, 0
        d.see("fast, папка SYSTEM31/CACHE: 5 МБ · программ: 4")
        d.apps_service.cache = [["/tang/SYSTEM31/CACHE", 0, 0, 0, 0], ["/fast/SYSTEM31/CACHE", 0, 0, home | away, 0]]
        d.ask("cache.clean")
        d.see("этого диска сейчас нет")
        d.click("Карта Tang")                                                           # копий там не достать: вопроса нет
        self.wait(lambda: d.apps_service.calls == [("tang", 0)])

    def test_trust(self) -> None:
        d = self.start("trust")
        d.see(WORDS["ru"]["lan"])
        self.assertFalse(d.places("ABCD2345"), "код виден без спроса")

    # ---- Настройки в файле ----

    def disks(self, tree: dict, row: str = "settings.save", **settings) -> Prefs:
        """Настоящие диски и настоящие права: на диск ОС пишет только тот, кому это разрешено."""
        self.d = Prefs(settings, disks={"evo": tree}, real=lambda **trees: RealDisks(**trees))
        self.addCleanup(self.d.stop)
        self.d.show(row)
        return self.d

    def take(self, d: Prefs, row: str, *path: str) -> None:
        d.press(WORDS["ru"][row], WORDS["ru"]["file"])
        for name in path:
            d.see(name)
            d.tang.settle()
            x, y = max(d.places(name), key=lambda at: at[0])                            # на столе под окном те же диски: нужен список, он правее
            d.hand.click(x + 6, y - 4)

    def test_saved_and_returned(self) -> None:
        """Возвращается состояние: что с тех пор сменили — прежнее, чего тогда не было — того снова нет, а пароли и сети не тронуты."""
        d = self.disks({}, screen_theme="light", input_own="имя\n\\nовая C:\\new", explorer_two="yes", explorer_system="yes")
        d.press(WORDS["ru"]["settings.save"], WORDS["ru"]["save"])
        d.see("Диск ОС")
        d.tang.settle()
        x, y = max(d.places("Диск ОС"), key=lambda at: at[0])
        d.hand.click(x + 6, y - 4)
        d.see(WORDS["ru"]["this.folder"])
        d.click(WORDS["ru"]["this.folder"])
        d.reads(WORDS["ru"]["save.done"])
        d.see("/sys/os-settings.txt")
        saved = d.disks.app.get("/sys/os-settings.txt")
        before = dict(d.settings.values)
        lines = saved.decode().splitlines()
        self.assertEqual(lines[0], f"# OS31 settings: {len(lines) - 1}")
        self.assertNotIn(b"smb.", saved)
        d.keyboard.press("esc")
        for key, value in (("screen.theme", "dark"), ("input.own", None), ("explorer.two", None), ("shell.hints", "no"), ("smb.user", "Пётр"), ("net.access.game", "none")):
            d.settings.put(key, value)
        self.take(d, "settings.restore", "Диск ОС", "os-settings.txt")
        d.reads(WORDS["ru"]["restore.done"])
        self.assertEqual(d.settings.values, before | {"smb.user": ("Пётр".encode(), 0), "net.access.game": (b"none", 0)})
        d.keyboard.press("esc")
        self.take(d, "settings.restore", "Диск ОС", "os-settings.txt")
        d.reads(WORDS["ru"]["restore.same.done"])

    def test_returned_whole_or_not_at_all(self) -> None:
        good = "# OS31 settings: 2\nexplorer.two = yes\nshell.hints = no\n"
        d = self.disks({"cut.txt": good[:-1].encode(), "lost.txt": good.replace("shell.hints = no\n", "").encode(), "note.txt": b"hello\n", "old.txt": b"# OS31 settings\nshell.hints = no\n",
                        "none.txt": b"# OS31 settings: 1\nshell.language = ru\n", "good.txt": good.encode()}, "settings.restore", explorer_sort="size")
        before = dict(d.settings.values)
        for name, why in (("cut.txt", "restore.cut"), ("lost.txt", "restore.cut"), ("note.txt", "restore.bad")):
            with self.subTest(name):
                self.take(d, "settings.restore", "Карта Evo", name)
                d.reads(WORDS["ru"][why])
                self.assertEqual(d.settings.values, before)
                d.keyboard.press("esc")
                d.reads(WORDS["ru"][why], shown=False)
        d.settings.refused = "shell.hints"                                              # вторая не записалась — возвращается и первая
        self.take(d, "settings.restore", "Карта Evo", "good.txt")
        d.reads(WORDS["ru"]["restore.failed"])
        self.assertIn("explorer.two", d.settings.log)
        self.assertEqual(d.settings.values, before)
        d.settings.refused = None
        d.keyboard.press("esc")
        self.take(d, "settings.restore", "Карта Evo", "old.txt")                        # прежние файлы только добавляют
        d.reads(WORDS["ru"]["restore.done"])
        self.assertEqual(d.settings.values, before | {"shell.hints": (b"no", 0)})
        d.keyboard.press("esc")
        self.take(d, "settings.restore", "Карта Evo", "none.txt")                       # сохранили, когда всё было обычным: таким и станет
        d.reads(WORDS["ru"]["restore.done"])
        self.assertIsNone(d.settings.text("explorer.sort"))
        self.assertEqual(d.settings.text("smb.user"), "anna")

    def test_returned_risky(self) -> None:
        """В файле другой размер экрана или адрес: спросить «Оставить так?», а не ответили — вернуть всё, что взято из файла."""
        d = self.disks({"new.txt": b"# OS31 settings\nscreen.hz = 50\nshell.hints = no\nnet.wifi.address = 10.0.0.5/24\n"}, "settings.restore")
        before = dict(d.settings.values)
        self.take(d, "settings.restore", "Карта Evo", "new.txt")
        d.reads(WORDS["ru"]["keep"])
        d.see(WORDS["ru"]["keep.left"])
        self.assertEqual([d.settings.text(key) for key in ("screen.hz", "shell.hints", "net.wifi.address")], ["50", "no", "10.0.0.5/24"])
        host.advance(16000)
        self.wait(lambda: d.settings.values == before)
        d.see(hidden=[WORDS["ru"]["keep.left"]])

    def test_returned_by_half_is_not_returned(self) -> None:
        """Последняя настройка из файла не записалась: возвращаются и те, что уже сменились, а о неудаче сказано."""
        d = self.disks({"new.txt": b"# OS31 settings\nscreen.hz = 50\nshell.hints = no\nnet.wifi.address = 10.0.0.5/24\n"}, "settings.restore")
        before = dict(d.settings.values)
        d.settings.refused = "screen.hz"
        self.take(d, "settings.restore", "Карта Evo", "new.txt")
        d.reads(WORDS["ru"]["error.setting"])
        self.wait(lambda: d.settings.values == before)
        d.see(hidden=[WORDS["ru"]["keep.left"]])

    # ---- Сертификаты ----

    def test_certificate_from_a_file(self) -> None:
        d = self.disks({"nas.pem": b"cert", "letter.crt": b"bad"}, "cert.add")
        own = lambda: [one for one in d.tls.certificates.values() if one[0] & ABI["TLS_OWN"]]  # noqa: E731
        self.take(d, "cert.add", "Карта Evo", "letter.crt")
        d.reads(WORDS["ru"]["trust.bad"])
        d.keyboard.press("esc")
        self.take(d, "cert.add", "Карта Evo", "nas.pem")
        d.reads(WORDS["ru"]["ask.certificate"])
        d.see("nas.lan", WORDS["ru"]["cert.leaf"][:40])
        d.keyboard.press("\r")                                                         # подписывать других он не может: без имени сервера нельзя
        d.see(WORDS["ru"]["form.empty"])
        self.assertEqual(own(), [])
        d.keyboard.type("nas.lan\r")
        d.reads(WORDS["ru"]["ask.certificate"], shown=False)
        d.see("nas.lan", WORDS["ru"]["cert.for"])  # и строка в списке появилась сама
        self.assertEqual([one[2] for one in own()], ["nas.lan"])
        d.press("nas.lan", WORDS["ru"]["forget"])
        button = d.places(WORDS["ru"]["file"])
        d.yes()
        self.wait(lambda: d.places(WORDS["ru"]["file"]) not in ([], button))            # строка ушла, и кнопки под ней поднялись
        d.tls.flags = ABI["TLS_CENTER"]
        self.take(d, "cert.add", "Карта Evo", "nas.pem")
        d.see(WORDS["ru"]["cert.center"][:40])
        d.keyboard.press("\r")                                                         # центру можно верить и без имени
        self.wait(lambda: [one[2] for one in own()] == [""])

    def test_update(self) -> None:
        d = self.start("update")
        d.see("0.4.0")
        d.click(WORDS["ru"]["update.check"])
        d.see("0.5.0", "новее вашей", "Поставить")
        # «Не новее» — это три разных случая, и о каждом сказано прямо. Назад версию не ставят: у старой кнопки нет.
        for offer, fresh, said, button in ((("0.3.9", 7), 0, "старее вашей", False), (("0.4.0", d.update.build), 0, "та же, что у вас", True),
                                           (("0.4.0", 7), 0, "та же версия, другая сборка", True), (("0.10.0", 7), 1, "новее вашей", True)):
            d.update.offer, d.update.fresh = offer, fresh
            d.click(WORDS["ru"]["update.check"])
            d.see(f"{offer[0]} · {said}")
            d.tang.settle()
            # Сама кнопка «Поставить», а не строка «Поставить из файла» ниже.
            self.assertEqual(any(line.rstrip().endswith("Поставить") for line in d.tang.lines()), button, (offer, d.tang.lines()))
        d.click("Поставить")                                                            # ставят ту сборку, на которую согласились, а не ту, что окажется на сервере потом
        d.yes()
        self.wait(lambda: d.update.calls == [("INSTALL", "", 7)])

    def test_core_in_tang(self) -> None:
        """Какое ядро в Tang: то же — просто сказано, другое — можно записать, неизвестно — строки нет."""
        d = self.start("update")
        d.see("Ядро в Tang", "то, что пришло с этой версией ОС", hidden=["Записать"])
        for state in ("OTHER", "KEPT"):
            d.update.tang = ABI["UPDATE_TANG_" + state]
            d.see("другое: с этой версией ОС пришло своё", "Записать")
        d.click("Записать")
        d.see("Записать это ядро в Tang?", "Экран погаснет на полминуты")
        self.assertEqual(d.update.calls, [])
        d.yes()
        self.wait(lambda: d.update.calls == [("TANG", ABI["UPDATE_TANG_WRITE"])])
        d.update.phase = ABI["UPDATE_CORE"]
        d.see("Пишу ядро в Tang", "другое: с этой", hidden=["Записать", "Поставить из файла"])
        d.update.phase, d.update.tang = ABI["UPDATE_IDLE"], ABI["UPDATE_TANG_UNKNOWN"]
        d.see("Поставить из файла", hidden=["Ядро в Tang"])

    def test_why_not_installed(self) -> None:
        d = self.start("update")
        d.see("0.4.0", hidden=["не вышло"])
        d.update.fail, d.update.why = "this is not an OS release, or it is damaged", ABI["UPDATE_E_NOT_RELEASE"]
        d.see("Поставить не вышло: this is not an OS release, or it is damaged")
        d.update.fail, d.update.why = "the server does not accept connections", ABI["NET_E_REFUSED"]
        d.see("Поставить не вышло: the server does not accept connections")
        d.update.placed = 0
        d.see("0.4.0", hidden=["не вышло"])                                               # только спрашивали сервер: это не о том, что стоит

    def test_about(self) -> None:
        d = self.start("about")
        d.see("0.4.0")
        # Память показана обеими частями: что отдано программам и что ядро держит себе, — в сумме вся память платы.
        lines = " ".join(d.see("Программам: свободно", "Ядру и драйверам: свободно", "Flash-память", "Диск ОС: свободно 14,8 МБ из 15,9 МБ", "Сама ОС, две копии для обновления: 16,1 МБ"))
        self.assertRegex(lines, r"Программам: свободно \S+ (КБ|МБ) из \S+ (КБ|МБ)")

    def test_temperature(self) -> None:
        """Температура микросхемы — теми же градусами, что у погоды, и меняется на глазах."""
        d = self.start("about")
        d.see("Температура", "Микросхема ESP32-S31: +47 °C")
        d.degrees = 605
        d.see("Микросхема ESP32-S31: +61 °C", timeout=10)
        d.degrees = -34
        d.see("Микросхема ESP32-S31: –3 °C", timeout=10)

    def test_no_thermometer(self) -> None:
        d = self.start("about", without=("thermometer",))
        d.see("Программам: свободно", "Работает", hidden=["Температура"])

    def test_restart_asks(self) -> None:
        d = self.start("about")
        d.click(WORDS["ru"]["restart"])
        d.see("Нет")
        d.keyboard.press("\r")                                                          # под клавишей Enter — безопасный ответ
        d.see(hidden=["Нет"])
        self.assertEqual(d.slots.calls, [])
        d.click(WORDS["ru"]["restart"])
        d.see("Нет")
        d.keyboard.press("\t")
        d.keyboard.press("\r")
        self.wait(lambda: ABI["SLOTS_RESTART"] in d.slots.calls)

    def test_restart_with_the_mouse(self) -> None:
        d = self.start("about")
        d.click(WORDS["ru"]["restart"])
        d.yes()
        self.wait(lambda: ABI["SLOTS_RESTART"] in d.slots.calls)

    def test_restart_real_guard(self) -> None:
        """Прекращение ожидания не трогает диск. После явной остановки проверки можно перезапускать."""
        from fakes import Serial
        d = self.start("about", real=RealDisks, disks={"evo": {}, "evo-nemo1": {}})
        serial = Serial()
        d.parts.append(serial)
        d.parts.append(Module("console"))
        serial.wait("os31> ")
        disk, _ = d.disks.disks["evo-nemo1"]
        writes = disk.counts()["writes"]
        disk.set(delay_ms=45)
        serial.type("surface /evo-nemo1\r")
        serial.wait("KiB read")
        d.click(WORDS["ru"]["restart"])
        d.yes()
        d.see("console (PID ", "/evo-nemo1", "Проверка поверхности,", "Остановить")
        d.click("Отложить")
        d.see("Продолжим автоматически")
        d.keyboard.press("esc")
        d.see(hidden=["Продолжим автоматически"])
        self.assertEqual(d.slots.calls, [])
        self.assertNotIn("Cancelled", serial.screen)
        d.click(WORDS["ru"]["restart"])
        d.yes()
        d.click("Остановить")
        self.assertIn("Cancelled", serial.wait("os31> ", 6))
        self.wait(lambda: d.slots.calls == [ABI["SLOTS_RESTART"]])
        self.assertEqual(disk.counts()["writes"], writes)
        disk.set(delay_ms=0)

    def test_restart_waits_for_guard(self) -> None:
        """Первая проверка проходит, но непосредственно перед перезапуском диск успели занять."""
        d = self.start("about", real=GuardedDisks)
        d.disks.race_take = True
        d.click(WORDS["ru"]["restart"])
        d.see("Нет", hidden=["Отложить"])
        self.assertEqual(d.disks.guard_calls, [])
        d.yes()
        d.see("console (PID 14)", "/evo-nemo1", "Проверка поверхности, 53%", "Отложить", "Остановить", "Отмена")
        d.keyboard.press("\t")                                                          # с безопасной кнопки «Отмена» на «Отложить»
        d.keyboard.press("\r")
        d.see("Продолжим автоматически")
        self.assertEqual(d.slots.calls, [])
        d.disks.blocker = None
        self.wait(lambda: (ABI["FILES_GUARD_DROP"], 0) in d.disks.guard_calls)
        self.assertEqual(d.slots.calls, [ABI["SLOTS_RESTART"]])
        self.assertEqual(d.disks.stops, [])
        taken = [reason for code, reason in d.disks.guard_calls if code == ABI["FILES_GUARD_TAKE"]]
        self.assertEqual(taken, [ABI["FILES_BUSY_RESTART"]] * 2)

    def test_restart_escape_cancels_wait(self) -> None:
        """Форматирование нельзя прервать, а отложенный перезапуск можно отменить."""
        d = self.start("about", real=GuardedDisks)
        d.disks.block("FORMAT", count=2)
        d.click(WORDS["ru"]["restart"])
        d.yes()
        d.see("Форматирование, 53%", "Активных операций 2", "Безопасно остановить", hidden=["Остановить"])
        d.click("Отложить")
        d.see("Продолжим автоматически", hidden=["Остановить"])
        d.keyboard.press("esc")
        d.see(hidden=["Продолжим автоматически"])
        d.disks.blocker = None
        host.advance(2000)
        d.click(WORDS["ru"]["restart"])
        d.see("Нет")
        d.keyboard.press("\r")
        d.see(hidden=["Нет"])
        self.assertEqual(d.slots.calls, [])
        self.assertEqual(d.disks.stops, [])
        self.assertFalse(any(code == ABI["FILES_GUARD_TAKE"] for code, _ in d.disks.guard_calls))

    def test_update_waits_for_same_build(self) -> None:
        d = self.start("update", real=GuardedDisks)
        d.disks.block("WRITE", owner=b"smb")
        d.click(WORDS["ru"]["update.check"])
        d.see("0.5.0", "новее вашей")
        d.click("Поставить")
        d.yes()
        d.see("smb (PID 14)", "Файл открыт для записи", hidden=["Остановить"])
        d.click("Отложить")
        d.see("Продолжим автоматически")
        self.assertEqual(d.update.calls, [])
        d.update.offer = ("0.6.0", 2)
        d.disks.blocker = None
        self.wait(lambda: d.update.calls == [("INSTALL", "", 1)])

    def test_restart_closing_settings_cancels_wait(self) -> None:
        d = self.start("about", real=GuardedDisks)
        d.disks.block()
        d.click(WORDS["ru"]["restart"])
        d.yes()
        d.click("Отложить")
        d.see("Продолжим автоматически")
        d.hand.click(1190, 30)                                                          # закрыть сами «Настройки», оставив запрос без хозяина
        d.see("Диск ОС", hidden=["Рабочий стол", "Продолжим автоматически"])
        d.disks.blocker = None
        host.advance(2000)
        d.keyboard.press("win")
        d.see("Начните печатать")
        self.assertEqual(d.slots.calls, [])
        self.assertFalse(any(code == ABI["FILES_GUARD_TAKE"] for code, _ in d.disks.guard_calls))


# ---- Полнота ----

# Настройки, которые ОС ведёт для себя: человеку в них выбирать нечего.
INNER = {
    "update.code": "код приёма обновлений: его показывает вкладка «Защита»", "update.last": "чем кончилось последнее обновление", "update.trial": "идёт ли проверка новой версии", "update.told": "о какой новой версии уже сказали",
    "update.tang.in": "какое ядро записали в Tang", "update.tang.kept": "какое ядро для Tang человек решил не ставить",
    "wifi.last": "в какой сети были", "bluetooth.on": "меняет служба bluetooth", "wifi.on": "меняет служба wifi", "audio.output": "меняет служба audio",
    "zifi.done": "какие перемены уже записаны в zifi.ini",
    "shell.last": "какие программы запускали последними", "shell.folded": "какие группы «Пуска» свёрнуты", "shell.pins": "какие группы стоят на панели",
}


class WholeTest(unittest.TestCase):
    """Каждая настройка ОС видна человеку: её ключ есть в «Настройках» или в списке внутренних."""

    def keys(self, text: str) -> set:
        return set(re.findall(r'"((?:shell|screen|explorer|bluetooth|audio|clock|nettime|evoclock|net|wifi|smb|ftp|light|evodisk|update|input|zifi)\.[a-z][a-z0-9.]*[a-z0-9])"', text))

    def test_every_setting_is_shown(self) -> None:
        used: dict = {}
        for file in [*ROOT.glob("*/src/**/*.rs"), *ROOT.glob("*/*.cpp"), *ROOT.glob("*/*.hpp"), *(host.OS_ROOT / "modules/common").glob("*.rs")]:
            if file.parts[len(ROOT.parts)] in ("preferences", "console"):
                continue
            text = file.read_text(encoding="utf-8")
            for key in self.keys(text):
                used.setdefault(key, set()).add(file.parts[len(ROOT.parts)])
        shown = set()
        for file in (ROOT / "preferences/src").rglob("*.rs"):
            shown |= self.keys(file.read_text(encoding="utf-8"))
        other = set()                                                                   # имена интерфейсов, права и ключи слов — не настройки
        for file in ROOT.glob("*/module.txt"):
            other |= {line.split()[1] for line in file.read_text(encoding="utf-8").splitlines() if line.startswith(("provides ", "right "))}
        for file in ROOT.glob("*/words/en.txt"):
            other |= {line.split(" ", 1)[0] for line in file.read_text(encoding="utf-8").splitlines()}
        other.add("input.language")                                                     # это право спрашивает сама служба ввода
        lost = {key: sorted(where) for key, where in used.items() if key not in shown and key not in INNER and key not in other and not key.endswith(".hpp")}
        self.assertEqual(lost, {})

    def test_words(self) -> None:
        for mark in ("ru", "it"):
            self.assertEqual(WORDS[mark].keys() ^ WORDS["en"].keys(), set(), mark)


if __name__ == "__main__":
    unittest.main()
