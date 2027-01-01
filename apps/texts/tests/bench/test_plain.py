"""«Простой текст»: файл без оформления показан не листом, а клетками — с номерами строк, кодировкой и концами строк."""
import sys
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import papers                                                                           # noqa: E402
from test_texts import DESK, PAPER, PATH, Bench                                         # noqa: E402
from host import ABI                                                                    # noqa: E402

CTRL, SHIFT, ALT = ABI["INPUT_CTRL"], ABI["INPUT_SHIFT"], ABI["INPUT_ALT"]
LONG = " ".join(["слово"] * 60)                                                         # 359 знаков: в окно не помещается
SLOW = 60


class PlainTest(Bench):
    def bytes(self) -> bytes:
        return self.d.disks.app.get(PATH)

    def hold(self, key: str, down: bool = True) -> None:
        self.d.keyboard.tell(ABI["INPUT_EV_KEY"], 1, ABI[f"INPUT_KEY_{key}"] | (ABI["INPUT_PRESSED"] if down else 0), 0, 0)

    def pick(self, letter: str, item: str) -> None:
        """Открыть короткий список клавишей и щёлкнуть по строке."""
        self.d.keyboard.press(letter, ALT)
        self.d.see(item)
        self.d.click(item)

    def test_view(self) -> None:
        """Листа нет — бумага от края до края; в углу строка и столбец; в столбце команд нет оформления."""
        d = self.start("раз два три\n\tчетыре\n" * 30)
        d.see("Строка 1, столбец 1", "UTF-8", "LF", hidden=["Стр. 1"], timeout=SLOW)
        self.assertEqual((self.color(20, 300), self.color(1260, 300)), (PAPER, PAPER))
        d.hand.to(1, 400)
        d.see("Точек на знак", "Перенос строк", "Номера строк", "Формат файла", "Концы строк", hidden=["Абзац", "Вставка"])
        d.hand.to(700, 400)
        d.see(hidden=["Формат файла"])
        d.keyboard.press("down")
        d.keyboard.press("right")                                                       # табуляция — один знак
        d.see("Строка 2, столбец 2")
        d.keyboard.press("pgdn")                                                        # видно 42 строки, перелистнулась 41
        d.see("Строка 43, столбец 5")                                                   # курсор идёт прямо вниз: под табуляцией — пятая буква

    def test_cells(self) -> None:
        """Размер знаков: клавиши, колесо, список; дальше края — не идёт; выбор помнится, обычный — не записан."""
        d = self.start("раз два три\n" * 60)
        d.keyboard.press("=", CTRL)
        d.see("Точек на знак: 10")
        self.wait(lambda: d.settings.text("texts.cell") == "10")
        d.keyboard.press("=", CTRL)
        d.see("Точек на знак: 12")
        d.keyboard.press("=", CTRL)
        d.see("Крупнее уже нельзя")
        d.keyboard.press("0", CTRL)
        d.see("Точек на знак: 9")
        self.wait(lambda: not d.settings.text("texts.cell"))
        d.hand.to(640, 400)
        self.hold("LEFT_CTRL")
        d.keyboard.move(wheel=-1)
        self.hold("LEFT_CTRL", False)
        d.see("Точек на знак: 8")
        d.keyboard.press("z", ALT)
        d.see("12")
        d.keyboard.press("down")
        d.keyboard.press("\r")
        d.see("Точек на знак: 9")

    def test_numbers(self) -> None:
        """Номера строк: у продолжения перенесённой строки номера нет; закрепили столбец — номера и строки отодвинулись."""
        d = self.start(LONG + "\nвторая\nтретья\n")
        d.keyboard.press("n", ALT)
        d.see("1", "2", "3", "4")
        self.wait(lambda: d.settings.text("texts.numbers") == "yes")
        line = lambda text: next(y for x, y in d.places(text) if x < 60)                # noqa: E731
        self.assertGreaterEqual(line("2") - line("1"), 3 * 17 - 2)                      # первая строка заняла три ряда
        self.assertLessEqual(abs(line("3") - line("2") - 17), 1)
        d.hand.to(1, 400)
        d.see("Формат файла")
        d.hand.click(27, 27)
        d.hand.to(700, 400)
        time.sleep(1.5)
        d.see("Формат файла")
        self.wait(lambda: any(176 < x < 216 for x, _ in d.places("2")))
        d.keyboard.press("n", ALT)
        self.wait(lambda: not any(176 < x < 216 for x, _ in d.places("2")))
        self.assertFalse(d.settings.text("texts.numbers"))

    def test_long_lines(self) -> None:
        """Без переноса длинная строка уходит вправо: появляется дорожка, курсор всегда виден, файл не меняется."""
        d = self.start(LONG + "\nвторая\n")
        d.keyboard.press("w", ALT)
        d.see("Длинные строки уходят вправо")
        self.wait(lambda: d.settings.text("texts.wrap") == "no")
        d.keyboard.press("end")
        d.see("Строка 1, столбец 360")
        d.hand.to(640, 400)
        self.hold("LEFT_SHIFT")
        for _ in range(9):
            d.keyboard.move(wheel=1)
        self.hold("LEFT_SHIFT", False)
        d.hand.drag(100, 716, 900, 716)                                                 # бегунок дорожки
        d.see("Строка 1, столбец 360")                                                  # щелчок по дорожке курсор не двигает
        d.keyboard.press("w", ALT)
        d.see("Длинные строки переносятся")
        d.keyboard.press("home", CTRL)
        d.keyboard.press("x")
        self.assertEqual(self.saved(), "x" + LONG + "\nвторая\n")

    def test_read_again(self) -> None:
        """Файл прочитан не в той кодировке — прочитали заново; на диске он не менялся, строка с курсором прежняя."""
        text = "первая\r\nвторая\r\nтретья\r\n"
        d = self.start(text, "cp866")
        d.see("CRLF")
        d.keyboard.press("down")
        d.see("Строка 2")
        self.pick("e", "KOI8-R")
        d.see("Другая кодировка", "Прочитать заново", "Записать в ней")
        d.click("Прочитать заново")
        d.see("KOI8-R", "Строка 2", hidden=["Прочитать заново"])
        d.see(hidden=["Windows-1251"])
        self.pick("e", "Windows-1251")
        d.click("Отмена")
        d.see("KOI8-R", hidden=["Прочитать заново"])
        self.assertEqual(self.bytes(), text.encode("cp866"))

    def test_write_in_another(self) -> None:
        """Тот же текст записан в другой кодировке, концы строк прежние."""
        d = self.start("первая\r\nвторая\r\n", "cp866")
        self.pick("e", "Windows-1251")
        d.see("Записать в ней")
        d.click("Записать в ней")
        d.see("Сохранено", hidden=["Записать в ней"])
        self.assertEqual(self.bytes(), "первая\r\nвторая\r\n".encode("cp1251"))

    def test_only_latin(self) -> None:
        """В тексте одни латинские буквы: спрашивать не о чем — следующая русская запишется уже в выбранной кодировке."""
        d = self.start("one\n")
        self.pick("e", "Windows-1251")
        d.see(hidden=["UTF-8"])
        d.see("Windows-1251", hidden=["Другая кодировка"])
        self.encoding = "cp1251"
        d.keyboard.press("ж")
        self.assertEqual(self.saved(), "жone\n")

    def test_line_ends(self) -> None:
        """Концы строк меняются при сохранении; передумали раньше — сохранять нечего."""
        d = self.start("one\ntwo\n")
        self.pick("l", "CRLF")
        d.see("Концы строк сменятся, когда вы сохраните файл", "CRLF")
        self.assertEqual(self.bytes(), b"one\ntwo\n")
        d.hand.to(1, 400)
        d.see("Изменён")
        self.pick("l", "Unix")
        d.see("Сохранён")
        self.pick("l", "CRLF")
        d.see("Изменён")
        d.keyboard.press("s", CTRL)
        d.see("Сохранено")
        self.assertEqual(self.bytes(), b"one\r\ntwo\r\n")

    def test_card(self) -> None:
        """Кодировку и концы строк меняют и в плашке у часов: список вырастает над ней."""
        d = self.start("one\ntwo\n")
        d.see("Строка 1, столбец 1", timeout=SLOW)
        x, y = next(place for place in d.places("LF") if place[0] > 1100)
        d.hand.click(x, y)
        d.see("CRLF", "Unix")
        self.assertTrue(all(high < y - 40 for _, high in d.places("CRLF")))
        d.click("CRLF")
        d.see("CRLF", hidden=["Unix"])
        x, y = next(place for place in d.places("UTF-8") if place[0] > 1100)
        d.hand.click(x, y)
        d.see("KOI8-R", "DOS 866", hidden=["Концы строк сменятся", "Кодировка букв"])    # сообщение и подсказка строк списка не закрывают
        d.keyboard.press("esc")
        d.see(hidden=["KOI8-R"])

    def test_no_looks(self) -> None:
        """Оформлять нечего: клавиши об этом говорят, а в меню правой кнопки оформления нет."""
        d = self.start("раз два три\n")
        d.keyboard.press("a", CTRL)
        d.keyboard.press("b", CTRL)
        d.see("В простом тексте бывают только буквы")
        d.keyboard.press("home", CTRL)
        d.hand.click(300, 200, button=2)
        d.see("Перенос строк", "Номера строк", hidden=["Оформление", "Абзац"])
        d.click("Номера строк")
        self.wait(lambda: d.settings.text("texts.numbers") == "yes")
        self.assertEqual(self.bytes(), "раз два три\n".encode())

    def test_becomes_a_document(self) -> None:
        """Сохранили документом — на экране лист, и буквы остались моноширинными."""
        d = self.start("┌─┐\n│a│\n└─┘\n")
        d.keyboard.press("s", CTRL | SHIFT)
        d.see("Имя файла")
        self.choose("Простой текст", "Документ Word", "Текст с оформлением")
        d.keyboard.press("\r")
        d.see("Теперь это документ", "Страница 1 из 1", hidden=["Имя файла"], timeout=SLOW)
        self.wait(lambda: self.color(1220, 300) == DESK)
        body = papers.text(d.disks.app.get("/evo/Заметки.docx"))
        self.assertIn("Liberation Mono", body)
        self.assertIn("│a│", body)
        d.keyboard.press("a", CTRL)
        d.keyboard.press("b", CTRL)                                                     # и оформлять его можно
        d.hand.to(1, 400)
        d.see("Изменён", "Вставка")
        self.assertEqual(self.bytes(), "┌─┐\n│a│\n└─┘\n".encode())

    def test_new_is_a_document(self) -> None:
        """Новый документ — на листе, а открытый текстовый файл — снова клетками."""
        d = self.start("раз\n")
        d.see("Строка 1", timeout=SLOW)
        d.keyboard.press("n", CTRL)
        d.see("Страница 1 из 1", hidden=["Строка 1"])
        self.wait(lambda: self.color(1220, 300) == DESK)

    def test_nothing_to_paste(self) -> None:
        d = self.start("раз\n")
        d.keyboard.press("v", CTRL)
        d.see("В буфере обмена нет текста")
        d.keyboard.press("a", CTRL)
        d.keyboard.press("c", CTRL)
        d.keyboard.press("end", CTRL)
        d.keyboard.press("v", CTRL)
        self.assertEqual(self.saved(), "раз\nраз\n")


if __name__ == "__main__":
    unittest.main()
