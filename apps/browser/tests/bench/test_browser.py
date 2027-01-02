"""Программа целиком на стенде: настоящие службы ОС и сайт из папки tests/pages/site.

Запуск: python -m unittest test_browser (посредник tools/webcache.py уже работает). Где человек был, программа пишет в свои данные —
по этой записи проверка и узнаёт, какая страница открыта.
"""
import ctypes
import os
import time
import unittest
from pathlib import Path

from webdesk import DATA, WebDesk, host

ctypes.windll.winmm.timeBeginPeriod(1)                                                  # иначе Windows спит не меньше 15 мс, и стенд ползёт
A = host.ABI
CTRL, SHIFT, ALT = A["INPUT_CTRL"], A["INPUT_SHIFT"], A["INPUT_ALT"]
LEFT_ALT, LEFT_SHIFT, LEFT = A["INPUT_KEY_LEFT_ALT"], A["INPUT_KEY_LEFT_SHIFT"], A["INPUT_KEY_LEFT"]
SITE = "http://test/site/"
SHOTS = Path(__file__).resolve().parents[2] / "target/shots"                                         # сюда — картинка экрана, если проверка не прошла


class BrowserTest(unittest.TestCase):
    def start(self, address: str = SITE + "index.html", **settings) -> None:
        self.desk = WebDesk(address, **settings)
        self.addCleanup(self.desk.stop)
        self.desk.begin()

    def record(self, name: str) -> list[list[str]]:
        try:
            text = self.desk.disks.app.get(f"{DATA}/{name}").decode()
        except host.OsError:
            return []
        return [line.split("\t") for line in text.splitlines()]

    def until(self, ready, what: str, timeout: float = 40):
        end = time.monotonic() + timeout
        while not (found := ready()):
            if time.monotonic() >= end:
                self.desk.shot(SHOTS, f"fail-{self._testMethodName}-{os.getpid()}")
                self.fail(f"{what}; был: {self.record('history')[:3]}")
            time.sleep(0.1)
        return found

    def opened(self, address: str, title: str) -> None:
        self.until(lambda: self.record("history")[:1] == [[SITE + address, title]], f"ждали {address}")
        self.desk.quiet(0.4)

    def key(self, key: str, mods: int = 0) -> None:
        self.desk.keyboard.press(key, mods)

    def hold(self, *codes: int) -> None:
        """Нажать клавиши по очереди, не отпуская, и отпустить в обратном порядке — как жмут сочетание."""
        signs, held = {LEFT_ALT: ALT, LEFT_SHIFT: SHIFT}, 0
        for code in codes:
            held |= signs.get(code, 0)
            self.desk.keyboard.tell(A["INPUT_EV_KEY"], 1, code | held | A["INPUT_PRESSED"], 0, 0)
        for code in reversed(codes):
            held &= ~signs.get(code, 0)
            self.desk.keyboard.tell(A["INPUT_EV_KEY"], 1, code | held, 0, 0)

    def type(self, text: str) -> None:
        for letter in text:
            self.key(letter)

    def address(self, address: str) -> None:
        self.key("l", CTRL)
        time.sleep(0.4)
        self.type(address + "\r")

    # ---- Переходы ----

    def test_link_and_back(self) -> None:
        self.start()
        self.opened("index.html", "Первая")
        self.desk.hand.click(150, 215)
        self.opened("second.html", "Вторая")
        self.key("left", ALT)
        self.opened("index.html", "Первая")
        self.key("right", ALT)
        self.opened("second.html", "Вторая")
        # То же кнопкой: угол экрана, выехали кнопки, щелчок по «назад».
        self.desk.hand.to(1, 1)
        time.sleep(0.8)
        self.desk.hand.click(30, 28)
        self.opened("index.html", "Первая")

    def test_new_window_opens_here(self) -> None:
        self.start()
        self.opened("index.html", "Первая")
        self.desk.hand.click(150, 575)
        self.opened("second.html", "Вторая")

    def test_address(self) -> None:
        self.start()
        self.opened("index.html", "Первая")
        self.key("l", CTRL)
        time.sleep(0.4)
        self.type(SITE + "second.html\r")
        self.opened("second.html", "Вторая")
        # Подсказка: место, где уже были, — первой строкой.
        self.key("f6")
        time.sleep(0.4)
        self.type("index")
        self.desk.see("Первая")
        self.key("down")
        self.key("\r")
        self.opened("index.html", "Первая")

    def bar(self, shown: bool = True, page: tuple = (255, 255, 255)) -> None:
        """Дождаться строки адреса — или пока её не станет. `page` — цвет страницы под ней."""
        # Смотрим на черту возле глобуса, а не на поле: оно того же цвета, что наши собственные страницы в тёмной теме.
        self.until(lambda: (self.desk.tang.color(236, 20) != page) == shown, "строка адреса " + ("видна" if shown else "убрана"), 10)

    def test_alt_calls_the_address(self) -> None:
        """Alt сам по себе — строка адреса, ещё раз — она уезжает. В сочетаниях с другими клавишами он её не трогает."""
        self.start()
        self.opened("index.html", "Первая")
        self.bar(False)
        self.hold(LEFT_ALT)
        self.bar()
        self.until(lambda: self.desk.tang.color(1180, 20) != (255, 255, 255), "строка доехала до конца", 10)
        self.hold(LEFT_ALT)
        self.bar(False)
        for codes in ((LEFT_ALT, LEFT), (LEFT_SHIFT, LEFT_ALT), (LEFT_ALT, LEFT_SHIFT)):
            self.hold(*codes)
            time.sleep(1)
            self.bar(False)
        self.hold(LEFT_ALT)
        self.bar()
        self.type(SITE + "second.html\r")
        self.opened("second.html", "Вторая")

    # ---- Свои страницы ----

    def kept(self, home: str = "", search: str = "", folder: str = "") -> None:
        expected = [["home", home], ["search", search], ["folder", folder]]
        self.until(lambda: self.record("settings") == expected, f"настройки в {DATA}/settings")
        self.assertEqual([key for key in self.desk.settings.log if key.startswith("browser.")], [])
        self.desk.quiet(0.4)

    def restart(self) -> None:
        self.desk.browser.stop()
        self.desk.browser = None
        self.desk.open()

    def own(self, address: str) -> None:
        self.address(address)
        self.ready()

    def ready(self) -> None:
        """Наша страница открылась и стоит на месте. Пока новая не готова, на экране неподвижна прежняя, поэтому сначала просто ждём."""
        time.sleep(4)
        self.desk.quiet(1.0)

    def test_six_favorites(self) -> None:
        """Редактируем одну плитку, перезапускаем программу, щёлкаем именно по ней."""
        self.start("about:home")
        self.ready()
        self.assertEqual(self.record("favorites"), [])
        self.desk.hand.click(425, 343)
        self.ready()
        self.key("a", CTRL)
        self.type("Home")
        self.key("\t")
        self.key("a", CTRL)
        self.type(SITE + "second.html\r")
        self.until(lambda: len(self.record("favorites")) == 6, "ждали шесть плиток")
        self.assertEqual(self.record("favorites"), [
            [SITE + "second.html", "Home"],
            ["https://zxart.ee/", "ZX-Art"],
            ["https://vtrd.in/", "Virtual TR-DOS"],
            ["https://worldofspectrum.org/", "World of Spectrum"],
            ["https://zxpress.ru/", "ZX Press"],
            ["https://zxaaa.net/", "ZXAAA"],
        ])
        self.ready()
        self.restart()
        self.ready()
        self.desk.hand.click(232, 391)
        self.opened("second.html", "Вторая")

    def test_settings(self) -> None:
        """Настройки формы живут в TSafari.app и сохраняются после перезапуска."""
        home, search = SITE + "second.html", SITE + "second.html?q={query}"
        old, folder = SITE + "index.html", "/evo/Мои файлы"
        self.start("", browser_home=old, browser_folder=folder)
        self.opened("index.html", "Первая")
        self.own("about:settings")
        self.key("a", CTRL)
        self.type(home + "\r")
        self.kept(home, folder=folder)
        self.key("home", ALT)
        self.opened("second.html", "Вторая")
        self.own("about:settings")
        self.key("\t")
        self.key("a", CTRL)
        self.type("http://test/find\r")
        self.ready()
        self.kept(home, folder=folder)  # без {query} новый адрес не принимается
        self.key("\t")
        self.key("a", CTRL)
        self.type(search + "\r")
        self.kept(home, search, folder)
        self.assertEqual(self.desk.settings.text("browser.home"), old)
        self.assertIsNone(self.desk.settings.text("browser.search"))
        self.own("about:home")
        self.type("umbra lux\r")
        self.opened("second.html?q=umbra+lux", "Вторая")
        self.restart()
        self.opened("second.html", "Вторая")
        self.kept(home, search, folder)

    def test_import_settings(self) -> None:
        """Старые ключи ОС переносятся при первом запуске до выбора начальной страницы."""
        home, search, folder = SITE + "index.html", SITE + "second.html?old={query}", "/evo/Из сети"
        self.start("", browser_home=home, browser_search=search, browser_folder=folder)
        self.opened("index.html", "Первая")
        self.kept(home, search, folder)
        self.download(folder)
        self.address("sample words")
        self.opened("second.html?old=sample+words", "Вторая")

    def test_local_settings(self) -> None:
        """Программу принесли с другой карты. Читаем её настройки без повторного импорта."""
        home, search, folder = SITE + "index.html", SITE + "second.html?new={query}", "/evo/С карты"
        local = f"home\t{home}\nsearch\t{search}\nfolder\t{folder}\n".encode()
        self.start("", data={"settings": local}, browser_home=SITE + "second.html",
                   browser_search=SITE + "index.html?old={query}", browser_folder="/evo/Старые")
        self.opened("index.html", "Первая")
        self.download(folder)
        self.address("sample words")
        self.opened("second.html?new=sample+words", "Вторая")
        self.assertEqual(self.desk.disks.app.get(f"{DATA}/settings"), local)
        self.assertFalse({"browser.home", "browser.search", "browser.folder"}.intersection(self.desk.settings.asked))

    def test_reset_settings(self) -> None:
        """Пустые поля после сброса не должны вернуть старые настройки ОС."""
        old, search = SITE + "index.html", SITE + "second.html?q={query}"
        self.start("about:settings", browser_home=old, browser_search=search)
        self.ready()
        self.key("a", CTRL)
        self.key("\b")
        self.key("\r")
        self.kept(search=search)
        self.own("about:settings")
        self.key("\t")
        self.key("a", CTRL)
        self.key("\b")
        self.key("\r")
        self.kept()
        self.desk.address = ""
        self.restart()
        self.ready()
        self.kept()
        self.assertEqual(self.record("history"), [])
        self.assertEqual(self.desk.settings.text("browser.home"), old)

    def test_site_cannot_change_settings(self) -> None:
        """Сайт дал ссылку на настройки с готовыми значениями: страница откроется, но ничего не изменит."""
        self.start("about:settings?home=http://evil/&search=http://evil/{query}&key=0")
        self.desk.quiet(1.5)
        self.own("about:settings?home=http://evil/&search=http://evil/{query}&key=1")
        self.assertEqual([key for key in self.desk.settings.log if key.startswith("browser.")], [])
        self.assertIsNone(self.desk.disks.find(f"{DATA}/settings"))

    def test_form_and_list(self) -> None:
        self.start()
        self.opened("index.html", "Первая")
        self.desk.hand.click(150, 400)
        self.type("umbra\r")
        self.opened("second.html?q=umbra", "Вторая")
        self.key("left", ALT)
        self.opened("index.html", "Первая")
        self.desk.hand.click(150, 340)
        self.desk.click("Синий")
        self.opened("second.html?c", "Вторая")

    def test_hung_page_lets_go(self) -> None:
        self.start()
        self.opened("index.html", "Первая")
        self.desk.hand.click(150, 460)
        time.sleep(0.5)
        self.key("l", CTRL)
        time.sleep(0.5)
        self.type(SITE + "second.html\r")
        self.opened("second.html", "Вторая")

    def test_no_such_site(self) -> None:
        self.start()
        self.opened("index.html", "Первая")
        self.desk.hand.to(150, 515)
        time.sleep(1)
        before = self.desk.look()
        self.desk.hand.click(150, 515)
        self.until(lambda: self.desk.look() != before, "страница об ошибке")
        self.ready()
        page = self.desk.tang.color(236, 20)
        self.key("\t")
        self.key("\r")                                                                  # первая кнопка — «Исправить адрес»
        self.bar(True, page)
        self.key("esc")
        self.bar(False, page)
        self.key("\t")
        self.key("\r")                                                                  # за ней — «Назад»
        self.opened("index.html", "Первая")

    def test_page_too_big(self) -> None:
        """Страница забирает память без конца. Программа жива и говорит об этом, а соседняя страница открывается."""
        for number, name in enumerate(("hungry.html", "hungry.html?nodes")):
            with self.subTest(name):
                if not number:
                    self.start()
                    self.desk.browser.room(24 << 20)
                self.opened("index.html", "Первая")
                self.address(SITE + name)
                self.until(lambda: self.record("history")[0][1] == "Страница слишком большая", "объяснение")
                self.address(SITE + "index.html")
        self.opened("index.html", "Первая")

    # ---- Меню, закладки, скачивание, окно ----

    def test_menu_of_link(self) -> None:
        self.start()
        self.opened("index.html", "Первая")
        self.desk.hand.click(150, 215, button=2)
        self.desk.see("Открыть ссылку", "Копировать адрес ссылки", "Скачать по ссылке", "Обновить", "Справка", "Пуск")
        self.desk.click("Открыть ссылку")
        self.opened("second.html", "Вторая")
        self.desk.hand.click(900, 300, button=2)
        self.desk.see("Назад", "Закладка", hidden=("Открыть ссылку",))
        self.desk.click("Закладка")
        self.until(lambda: self.record("bookmarks") == [[SITE + "second.html", "Вторая"]], "закладка")
        self.key("d", CTRL)
        self.until(lambda: self.record("bookmarks") == [], "закладку убрали")

    def download(self, folder: str) -> None:
        self.desk.hand.click(150, 275)
        path = f"{folder}/pack.zip"
        file = self.until(lambda: self.desk.disks.find(path), path)
        self.assertEqual(file[:4], b"PK\5\6")
        self.desk.see("pack.zip")
        self.assertEqual(self.record("history")[0], [SITE + "index.html", "Первая"])

    def test_download(self) -> None:
        self.start()
        self.opened("index.html", "Первая")
        self.download("/evo/Downloads")

    def test_window_and_back_to_full(self) -> None:
        self.start()
        self.opened("index.html", "Первая")
        self.key("f11")
        self.desk.reads("Первая")                                                       # в заголовке окна — название страницы
        self.key("f11")
        time.sleep(0.5)
        self.desk.quiet(0.5)
        self.desk.hand.click(150, 215)
        self.opened("second.html", "Вторая")


if __name__ == "__main__":
    unittest.main()
