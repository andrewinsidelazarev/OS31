"""Плитки в правом нижнем углу и предложение скачать шрифты документа — на стенде ОС."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import papers                                                                           # noqa: E402
from test_docs import DocsTest as Docs                                                  # noqa: E402
from test_lists import ListsTest as Lists                                               # noqa: E402
from test_texts import Bench                                                            # noqa: E402
from host import ABI                                                                    # noqa: E402

from fakes_preferences import Audio, Input, Weather                                                   # noqa: E402

CTRL, SHIFT = ABI["INPUT_CTRL"], ABI["INPUT_SHIFT"]


class CornerTest(Bench):
    def corner(self) -> list[str]:
        self.d.tang.settle()
        return self.d.tang.lines(1280 - 170, 1280)

    def test_words_and_page(self) -> None:
        d = self.start("раз два три\n" * 700, sheet=True)
        d.see("24 декабря 2026", "Страница 1 из", "2 100 слов")
        self.assertFalse(any("чт" in line for line in self.corner()), self.corner())    # день недели места не занимает
        d.keyboard.press("end", CTRL)
        d.see("Стр. 15 из 15", hidden=["Страница 1 из"])                               # «Страница 15 из 15» не помещается
        d.keyboard.press("home", CTRL)
        d.keyboard.press("right", CTRL | SHIFT)
        d.see("Выделено 1 слово", hidden=["2 100"])
        d.keyboard.press("a", CTRL)
        d.see("2 100 слов")                                                           # «Выделено 2 100 слов» не помещается целиком — остаётся число

    def test_blank(self) -> None:
        d = self.start("", sheet=True)
        d.see("Чистый лист", "Страница 1 из 1")
        d.keyboard.press("a")
        d.see("1 слово", hidden=["Чистый лист"])

    def test_big_sheet_makes_it_small(self) -> None:
        """Лист заходит под виджет — тот становится ниже: без числа, страница и слова в одну строку."""
        d = self.start("раз два три\n", sheet=True)
        d.see("декабря")
        for _ in range(2):
            d.keyboard.press("=", CTRL | SHIFT)                                         # 125 %, 150 %
        self.assertTrue(any("Стр. 1 из 1" in line and "3 слова" in line for line in self.corner()), self.corner())
        d.see(hidden=["декабря"])

    def test_order(self) -> None:
        """Сверху вниз: страница и слова, время и число, погода, а в самом низу — язык, громкость и Wi-Fi."""
        d = self.start("раз два\n", weather=Weather(), audio=Audio(), weather_place="Рим", input_languages="ru en", sheet=True)
        d.see("3°", "Рим", "EN")
        d.tang.settle()
        rows = [next(y for x, y in d.places(text) if x > 1100) for text in ("Страница", "2 слова", "13:04", "24 декабря", "3°", "Рим", "EN")]
        self.assertEqual(rows, sorted(rows))
        self.assertLess(rows[-1], 712)

    def test_weather(self) -> None:
        """Погода — из прогноза ОС. Прогноз старше трёх часов — уже неправда: плитки нет, пока не придёт новый."""
        weather = Weather()
        weather.now["temperature"] = -12
        d = self.start("раз\n", weather=weather, weather_place="Рим", sheet=True)
        d.see("–12°", "Рим", "24 декабря")
        moment = 1798117400 + 3 * 3600
        d.clock.set(moment - 60)
        d.see("–12°", hidden=["13:04"])
        d.clock.set(moment + 60)
        d.see("24 декабря", hidden=["–12°", "Рим"])

    def test_no_weather(self) -> None:
        d = self.start("раз\n", weather=Weather(), sheet=True)
        d.see("24 декабря", "1 слово", hidden=["°"])

    def test_language(self) -> None:
        """Язык крупный, щелчок ставит следующий. Подсказка называет и клавиши, а курсор в документе от щелчка не двигается."""
        d = self.start("раз\n", input_languages="ru en", sheet=True)
        d.see("EN")
        d.keyboard.press("end")
        d.hand.to(*d.at("EN"))
        d.see("Язык ввода", "Ctrl+Shift")
        d.hand.click(*d.at("EN"))
        d.see("RU", hidden=["EN"])
        self.assertEqual(d.keyboard.language, 1)
        for _ in range(3):
            d.keyboard.press("\b")                                                      # курсор в конце: стирается всё слово
        d.see("Чистый лист")

    def test_menu_of_the_language(self) -> None:
        """Правая кнопка на языке — его системное меню, а не меню документа."""
        d = self.start("раз\n", own={"keyboard": Input()}, input_languages="en ru", sheet=True)
        d.see("EN")
        d.hand.click(*d.at("EN"), button=2)
        d.see("English", "Русский", hidden=["Вставить", "Выделить"])
        d.click("Русский")
        d.see("RU", hidden=["EN", "English"])

    def test_sound_panel(self) -> None:
        """Щелчок по громкости открывает системный ползунок у нашей плитки; закрыли — печатаем дальше."""
        audio = Audio()
        d = self.start("раз\n", audio=audio, own={"keyboard": Input()}, input_languages="en", sheet=True)
        d.see("24 декабря")
        d.tang.settle()
        d.hand.click(1113 + 158 // 4, 712 - 24)
        d.see("PCM5102", "70 %", "Без звука")
        self.assertGreater(d.at("Без звука")[0], 800)                                   # панель стоит у плитки, а не посреди листа
        d.keyboard.press("right")
        self.wait(lambda: audio.outputs[1][2] == 75)
        d.keyboard.press("esc")
        d.see(hidden=["Без звука"])
        d.see("1 слово")
        d.keyboard.type("a ")
        d.see("2 слова")

    def test_menus_of_sound_and_network(self) -> None:
        """Правая кнопка на громкости и на Wi-Fi — их системные меню, а не меню документа."""
        d = self.start("раз\n", audio=Audio(), own={"keyboard": Input()}, input_languages="en", sheet=True)
        d.see("24 декабря")
        d.tang.settle()
        for x, words in ((1113 + 158 // 4, "Настройки: Звук"), (1113 + 158 * 3 // 4, "Wi-Fi")):
            with self.subTest(words=words):
                d.hand.click(x, 688, button=2)
                d.see(words, "Настройки:", hidden=["Вставить", "Абзац целиком"])
                d.keyboard.press("esc")
                d.see(hidden=["Настройки:"])

    def test_network_panel(self) -> None:
        d = self.start("раз\n", own={"keyboard": Input()}, input_languages="en", sheet=True)
        d.see("24 декабря")
        d.tang.settle()
        d.hand.click(1192, 688)                                                         # звука на стенде нет: Wi-Fi один, посередине
        d.see("Дом", "Кафе")
        d.keyboard.press("esc")
        d.see(hidden=["Кафе"])

    def test_one_language(self) -> None:
        """Язык один — выбирать не из чего: кнопки нет, как и на рабочем столе."""
        self.start("раз\n", own={"keyboard": Input()}, input_languages="en", sheet=True)
        self.d.see("24 декабря", hidden=["EN"])

    def test_sound(self) -> None:
        """Громкость видна сразу, как её сменили: на рабочем столе, клавишами или в другой программе."""
        audio = Audio()
        d = self.start("раз\n", audio=audio, own={"keyboard": Input()}, input_languages="en", sheet=True)
        d.see("24 декабря")
        d.tang.settle()
        place = 1113 + 158 // 4, 712 - 24                                              # клеток две: громкость и Wi-Fi
        d.hand.to(*place)
        d.see("Громкость: 70 %")
        audio.outputs[1][1] |= ABI["AUDIO_MUTED"]
        audio.tell()
        d.see("Звук выключен")                                                         # указатель стоит на месте, а подсказка новая
        d.hand.to(1000, 300)
        d.see(hidden=["Звук выключен"])

    def test_wifi(self) -> None:
        """Подсказка называет сеть и меняется вместе с ней, даже пока указатель стоит на месте."""
        d = self.start("раз\n", own={"keyboard": Input()}, input_languages="en", sheet=True)
        d.see("24 декабря")
        d.tang.settle()
        d.hand.to(1192, 688)                                                         # звука на стенде нет: Wi-Fi один, посередине
        d.see("Wi-Fi: сети нет")
        d.wifi.current = "Дом"
        d.wifi.tell()
        d.see("Wi-Fi: Дом")

    def test_other_languages(self) -> None:
        d = self.start("раз два три\n" * 700, shell_language="it", sheet=True)
        d.see("24 dicembre 2026", "Pagina 1 di", "2.100 parole")


class OffersTest(Bench):
    """Документ написан шрифтом, которого здесь нет."""
    shop, file, button = Lists.shop, Docs.file, Docs.button

    def paper(self):
        self.text = papers.rtf("{\\f1 Дорогая бабушка!}")
        return self.shop(self.text.decode("ascii"))

    def test_offer(self) -> None:
        d = self.paper()
        d.see("шрифт Georgia", "Liberation Serif", "Скачать,")
        self.assertEqual(self.server.asked, [])                                         # без спроса ничего не качаем
        self.button("Скачать")
        d.see("Georgia готов", hidden=["шрифт Georgia"])
        d.keyboard.press("z", CTRL)                                                     # документ от этого не изменился: отменять нечего
        d.tang.settle()
        self.assertEqual(self.file("/evo/Заметки.txt"), self.text)

    def test_refused_once(self) -> None:
        d = self.paper()
        d.see("шрифт Georgia")
        d.click("Не надо")
        d.see(hidden=["шрифт Georgia"])
        self.wait(lambda: d.settings.text("texts.fonts.skip") == "Georgia")
        self.assertEqual(self.server.asked, [])


if __name__ == "__main__":
    unittest.main()
