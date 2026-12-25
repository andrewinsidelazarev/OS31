"""«Настройки»: настоящие preferences, screen и shell; службы, о которых рассказывают вкладки, — заменители (fakes_preferences)."""
import re
import time
import unittest

from test_shell import host                                                             # он же показывает, где лежат стенды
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
        d.click("Скорость двойного щелчка", button=2)
        self.wait(lambda: len(d.places("Вернуть обычное")) == 2)                        # ссылка в строке и пункт меню
        d.tang.settle()
        menu = max(d.places("Вернуть обычное"), key=lambda at: at[1])
        d.hand.click(menu[0] + 6, menu[1] - 4)
        self.becomes("screen.doubleclick", None)

    def test_language_changes_at_once(self) -> None:
        d = self.start("language")
        d.click("Italiano")
        d.see(WORDS["it"]["tab.desk"], WORDS["it"]["tab.about"])
        self.assertEqual(d.settings.text("shell.language"), "it")

    def test_error_is_said(self) -> None:
        d = self.start("time")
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
        d.click("Вернуть обычное")
        self.wait(lambda: "macos" not in str(d.settings.text("shell.garden")) or d.settings.text("screen.theme") is None)

    def test_wallpaper(self) -> None:
        d = self.start("desk", disks={"sys": {}, "evo": {"Фото": {"Море.jpg": plain((40, 90, 160)), "Письмо.txt": b"x"}}})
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

    def test_system_disk(self) -> None:
        d = self.start("disks")
        d.scroll(480)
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
        d.keyboard.press("\r")
        self.becomes("input.languages", "ru en it")
        d.see("IT")
        d.press("RU", "Убрать")
        self.becomes("input.languages", "en it")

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
        d.see("192.168.1.2")
        d.switch(WORDS["ru"]["share.smb"])
        self.becomes("smb.password", None)
        d.see("в Проводнике Windows", hidden=["имя anna"])
        d.switch(WORDS["ru"]["share.smb"])
        d.see("Отмена")

    def test_city(self) -> None:
        d = self.start("zone.city")
        d.press(WORDS["ru"]["zone.city"], "Выбрать")
        d.see("Tokyo")
        d.keyboard.type("lond")
        d.see(hidden=["Tokyo"])
        d.keyboard.press("\r")
        self.becomes("clock.zone", "London")

    def test_sync(self) -> None:
        d = self.start("time")
        d.click("Сверить сейчас")
        self.wait(lambda: d.internet.asked == 1)
        d.ask("time.hours")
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
        d.click("Очистить")
        self.wait(lambda: d.apps_service.calls == ["CLEAN"])
        d.see("3,0 МБ")

    def test_trust(self) -> None:
        d = self.start("trust")
        d.see(WORDS["ru"]["lan"])
        self.assertFalse(d.places("ABCD2345"), "код виден без спроса")

    def test_update(self) -> None:
        d = self.start("update")
        d.see("0.4.0")
        d.click(WORDS["ru"]["update.check"])
        d.see("0.5.0")

    def test_about(self) -> None:
        d = self.start("about")
        d.see("0.4.0")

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


# ---- Полнота ----

# Настройки, которые ОС ведёт для себя: человеку в них выбирать нечего.
INNER = {
    "update.code": "код приёма обновлений: его показывает вкладка «Защита»", "update.last": "чем кончилось последнее обновление", "update.trial": "идёт ли проверка новой версии", "update.told": "о какой новой версии уже сказали",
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
