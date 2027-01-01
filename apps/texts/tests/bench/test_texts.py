"""«Тексты» на стенде ОС: настоящая программа с настоящими службами экрана и файлов; клавиши и мышь — как у человека.

Лист программа рисует точками, поэтому прочесть с экрана буквы стенд не может. Проверяем иначе: файл, который программа
сохранила, и точки листа там, где должны быть выделение, бумага и стол.
"""
import sys
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import papers                                                                           # noqa: E402
from textdesk import TextDesk                                                           # noqa: E402
from host import ABI                                                                    # noqa: E402

PATH = "/evo/Заметки.txt"
SHEET = "/evo/Заметки.docx"
PAPER, DESK, CHOSEN = (255, 255, 255), (220, 226, 239), (218, 213, 255)


class Bench(unittest.TestCase):
    """Стол с открытым файлом: простым текстом «Заметки.txt» или, если проверке нужен лист, документом «Заметки.docx»."""

    path = PATH

    def choose(self, field: str, item: str, other: str) -> None:
        """Раскрыть поле и выбрать строку. Список ведёт ОС: ждём, пока он уйдёт, а поле покажет выбранное. other — соседняя строка списка."""
        self.d.click(field)
        self.d.see(item, other)
        self.d.click(item)
        self.d.see(item, hidden=[other])

    def start(self, text: str = "раз два три\nвторая строка\n", encoding: str = "utf-8", tree: dict | None = None, sheet: bool = False, **how) -> TextDesk:
        self.encoding, self.path = encoding, SHEET if sheet else PATH
        data = papers.sheet(text) if sheet else text.encode(encoding)
        self.d = TextDesk({self.path[5:]: data, **(tree or {})}, self.path, texts_theme="light", **how)
        self.addCleanup(self.d.stop)
        self.d.begin()
        self.wait(lambda: self.color(620, 700 if self.d.hand.limit[1] == 720 else 620) == PAPER)                                 # лист на месте: шрифты прочитаны
        self.d.tang.settle()
        return self.d

    def wait(self, what, timeout: float = 20) -> None:
        end = time.monotonic() + timeout
        while not what():
            self.assertLess(time.monotonic(), end, "не дождались")
            time.sleep(0.02)

    def color(self, x: int, y: int) -> tuple | None:
        """Цвет точки листа; видны только точки 20 + 40·n."""
        point = self.d.sheet().get((x // 40 * 40 + 20, y // 40 * 40 + 20))
        if point is None:
            return None
        wide = (point >> 11) * 255 // 31, (point >> 5 & 63) * 255 // 63, (point & 31) * 255 // 31
        return next((known for known in (PAPER, DESK, CHOSEN) if all(abs(a - b) <= 8 for a, b in zip(known, wide))), wide)

    def saved(self) -> str:
        """Ctrl+S и то, что после этого лежит на диске."""
        self.d.keyboard.press("s", ABI["INPUT_CTRL"])
        self.d.see("Сохранено")
        self.assertNotIn(self.path[5:] + ".new", self.d.disks.app.list("/evo"))         # соседнего недописанного файла не осталось
        data = self.d.disks.app.get(self.path)
        text = papers.lines(data) if self.path == SHEET else data.decode(self.encoding).replace("\r\n", "\n")
        self.d.see(hidden=["Сохранено"])                                                # следующее сохранение скажет о себе заново
        return text


class TextsTest(Bench):
    def test_typing_and_saving(self) -> None:
        d = self.start()
        for sign in "New ":
            d.keyboard.press(sign)
        d.keyboard.press("end")
        d.keyboard.press("\r")
        for sign in "line":
            d.keyboard.press(sign)
        self.assertEqual(self.saved(), "New раз два три\nline\nвторая строка\n")

    def test_encoding_stays(self) -> None:
        """Файл DOS остаётся файлом DOS: та же кодировка и те же концы строк."""
        d = self.start("первая\r\nвторая\r\n", "cp866")
        d.keyboard.press("x")
        self.saved()
        self.assertEqual(d.disks.app.get(PATH), "xпервая\r\nвторая\r\n".encode("cp866"))

    def test_select_erase_undo(self) -> None:
        d = self.start()
        d.keyboard.press("right", ABI["INPUT_CTRL"] | ABI["INPUT_SHIFT"])               # слово с пробелом за ним
        d.keyboard.press("delete")
        self.assertEqual(self.saved(), "два три\nвторая строка\n")
        d.keyboard.press("z", ABI["INPUT_CTRL"])
        self.assertEqual(self.saved(), "раз два три\nвторая строка\n")
        d.keyboard.press("y", ABI["INPUT_CTRL"])
        self.assertEqual(self.saved(), "два три\nвторая строка\n")

    def test_undo_by_words(self) -> None:
        d = self.start("")
        for sign in "one two":
            d.keyboard.press(sign)
        d.keyboard.press("z", ABI["INPUT_CTRL"])
        self.assertEqual(self.saved(), "one ")

    def test_mouse(self) -> None:
        """Щелчок ставит курсор, протяжка выделяет, двойной щелчок берёт слово."""
        d = self.start("\n".join("раз два три четыре пять шесть семь восемь девять десять" for _ in range(30)), sheet=True)
        self.assertEqual(self.color(1220, 300), DESK)                                   # справа от листа — стол
        d.hand.drag(360, 100, 700, 260)
        self.wait(lambda: self.color(460, 180) == CHOSEN)
        d.keyboard.press("esc")
        self.wait(lambda: self.color(460, 180) != CHOSEN)

    def test_everything_selected(self) -> None:
        d = self.start()
        d.keyboard.press("a", ABI["INPUT_CTRL"])
        for sign in "all":
            d.keyboard.press(sign)
        self.assertEqual(self.saved(), "all")

    # ---- Столбец команд (экран 1280×720: ряд «Жирный» — 314…352 по высоте) ----

    BOLD, CENTER, THEME = (24, 333), (56, 453), (120, 693)

    def test_tip(self) -> None:
        """Указатель постоял на кнопке — рядом слова и клавиша; ушёл — их нет. Выключенная кнопка говорит почему."""
        d = self.start(sheet=True)
        d.hand.to(*self.BOLD)
        d.see("Жирный", "Ctrl+B")
        d.hand.to(56, 125)                                                              # «Вернуть»: возвращать ещё нечего
        d.see("Возвращать нечего", "Ctrl+Y", hidden=["Ctrl+B"])
        d.hand.to(640, 400)
        d.see(hidden=["Ctrl+Y"])

    def test_buttons(self) -> None:
        d = self.start(sheet=True)
        d.see("Сохранён")
        d.keyboard.press("a", ABI["INPUT_CTRL"])
        d.hand.click(*self.BOLD)
        d.see("Изменён")
        d.hand.click(24, 125)                                                           # «Отменить»
        d.keyboard.press("z", ABI["INPUT_CTRL"])
        d.see("Отменять нечего")                                                        # оформление и было единственной правкой

    def test_column_hides_and_returns(self) -> None:
        d = self.start(sheet=True)
        d.see("Абзац", "Вставка")
        d.keyboard.press("x")
        d.see("Команды здесь", "нажмите F10", hidden=["Вставка"])                       # первая подсказка: где теперь команды
        d.hand.to(1, 400)
        d.see("Вставка", hidden=["Команды здесь"])
        d.hand.to(640, 400)
        d.see(hidden=["Вставка"])                                                       # указатель ушёл
        d.keyboard.press("y")
        time.sleep(0.6)
        d.see(hidden=["Команды здесь"])                                                 # человек уже знает: больше не подсказываем
        d.hand.to(1, 400)
        d.see("Вставка")
        d.hand.click(27, 27)                                                            # закрепили: набор столбец не прячет
        d.hand.to(640, 400)
        d.keyboard.press("z")
        time.sleep(1.0)
        d.see("Вставка")

    def test_column_by_keyboard(self) -> None:
        d = self.start(sheet=True)
        d.keyboard.press("f10")
        d.see("Новый документ")
        d.keyboard.press("down")
        d.see("Отменить")
        d.keyboard.press("esc")
        d.see(hidden=["Вставка"])
        self.assertEqual(self.saved(), "раз два три\nвторая строка\n")                    # стрелки ходили по столбцу, а не по тексту

    def test_own_theme(self) -> None:
        """Тема программы не зависит от темы ОС."""
        d = self.start(screen_theme="light", sheet=True)
        d.hand.click(*self.THEME)
        self.wait(lambda: self.color(620, 700) not in (PAPER, None))
        self.assertEqual(d.settings.text("texts.theme"), "dark")
        self.assertEqual(d.settings.text("screen.theme"), "light")

    def test_txt_keeps_no_formatting_and_says_so(self) -> None:
        d = self.start(sheet=True)
        d.keyboard.press("a", ABI["INPUT_CTRL"])
        d.keyboard.press("b", ABI["INPUT_CTRL"])
        d.keyboard.press("s", ABI["INPUT_CTRL"] | ABI["INPUT_SHIFT"])
        d.see("Имя файла")
        self.choose("Документ Word", "Простой текст", "Текст с оформлением")
        d.keyboard.press("\r")
        d.see("В TXT пропадёт: оформление", "Всё равно в TXT")
        d.click("Всё равно в TXT")
        d.see("В TXT оформления не бывает")
        d.see(hidden=["В TXT оформления не бывает"])
        self.path = PATH
        d.keyboard.press("x")
        self.assertEqual(self.saved(), "x")                                             # согласились однажды — больше не спрашиваем

    def test_no_fonts(self) -> None:
        """Шрифтов нет: программа говорит, куда их положить, и не падает от клавиш."""
        self.d = TextDesk({}, "", fonts=False)
        self.addCleanup(self.d.stop)
        self.d.begin()
        self.d.see("Положите файлы .ttf в папку SYSTEM31/FONTS")                         # крупный заголовок над ней стенд читает с разрывами
        self.d.keyboard.press("a")
        self.d.keyboard.press("\r")
        self.d.see("SYSTEM31/FONTS")


if __name__ == "__main__":
    unittest.main()
