"""Меню правой кнопки: его рисует настоящая оболочка, пункты даёт программа. Правила OS31: от общего к частному, всё возможное и только возможное, клавиши справа, «Свернуть», «Закрыть», «Пуск» внизу.
"""
import time
import unittest

import papers
from test_texts import Bench
from host import ABI

CTRL, SHIFT = ABI["INPUT_CTRL"], ABI["INPUT_SHIFT"]
WORD = (298, 38)                                                                        # середина слова «раз»
LINE = (700, 38)                                                                        # правее конца первой строки


class MenuTest(Bench):
    def menu(self, *place) -> None:
        self.d.tang.settle()                                                            # прежнее нарисовано: программа ответит сразу
        self.d.hand.click(*(place or LINE), button=2)
        self.d.see("Заметки.docx", "Свернуть", "Закрыть", "Пуск")

    def pick(self, text: str) -> None:
        """Нажать пункт и дождаться, пока меню уйдёт: до этого клавиши — его."""
        self.d.click(text)
        self.d.see(hidden=["Пуск"])

    def test_menu_on_whole_screen(self) -> None:
        """Ничего не выделено: документ, место курсора, общие пункты окна. Невозможного нет: ни «Вырезать», ни «Отменить»."""
        d = self.start(sheet=True)
        self.menu()
        d.see("Выделить…", "У курсора", "Оформление…", "Абзац…", "Win+↓", "Alt+F4", "Win",
              hidden=["Вырезать", "Копировать", "Удалить", "Отменить", "Вернуть", "Сохранить"])
        d.keyboard.press("esc")
        d.see(hidden=["Выделить…"])
        d.keyboard.press("x")                                                           # курсор там, куда показали: в конце первой строки
        self.menu()
        d.see("Сохранить", "Ctrl+S", "Отменить", "Ctrl+Z", hidden=["Вернуть"])
        self.pick("Сохранить")
        d.see("Сохранено")
        self.assertEqual(papers.lines(d.disks.app.get(self.path)), "раз два триx\nвторая строка\n")

    def test_menu_by_alt_gr_and_key(self) -> None:
        """Правый Alt, нажатый сам по себе, и клавиша меню — то же, что правая кнопка."""
        d = self.start(sheet=True)
        d.hand.to(*LINE)
        alt = ABI["INPUT_KEY_RIGHT_ALT"]
        d.keyboard.tell(ABI["INPUT_EV_KEY"], 1, alt | ABI["INPUT_PRESSED"], 0, 0)
        d.keyboard.tell(ABI["INPUT_EV_KEY"], 1, alt, 0, 0)
        d.see("Заметки.docx", "У курсора", "Пуск")
        d.keyboard.press("esc")
        d.see(hidden=["У курсора"])
        d.keyboard.press("menu")
        d.see("Заметки.docx", "У курсора", "Пуск")

    def test_menu_of_the_chosen(self) -> None:
        """Показали на выделенное — действия с ним; меню говорит, сколько выделено."""
        d = self.start(sheet=True)
        self.menu()
        d.click("Выделить…")
        d.see("Слово", "Абзац", "Весь текст", "Ctrl+A", hidden=["Снять выделение", "Свернуть"])
        self.pick("Весь текст")
        self.menu(*WORD)
        d.see("Выделено 5 слов", "Вырезать", "Ctrl+X", "Копировать", "Ctrl+C", "Удалить", "Delete", "Вставка…", hidden=["У курсора", "Вставить"])
        self.pick("Вырезать")
        d.see("Чистый лист")
        self.assertEqual(self.saved(), "")
        self.menu()
        d.see("Вставить", "Ctrl+V", hidden=["Выделить…"])                               # выделять в пустом документе нечего
        self.pick("Вставить")
        d.see("5 слов")
        self.assertEqual(self.saved(), "раз два три\nвторая строка\n")

    def test_menu_beside_the_chosen(self) -> None:
        """Показали мимо выделенного — выделение снимается, как от левой кнопки."""
        d = self.start(sheet=True)
        d.keyboard.press("right", CTRL | SHIFT)
        self.menu(700, 400)
        d.see("У курсора", hidden=["Вырезать"])

    def test_menu_dress(self) -> None:
        """Второе меню: включённое — с галочкой, выбранное сразу работает."""
        d = self.start(sheet=True)
        d.keyboard.press("a", CTRL)
        self.menu(*WORD)
        d.click("Оформление…")
        d.see("Жирный", "Ctrl+B", "Курсив", "Шрифт", "Ctrl+Shift+F", "Снять оформление", "Пуск", hidden=["Свернуть", "Вырезать"])
        self.pick("Жирный")
        d.see(hidden=["Ctrl+Shift+F"])
        self.menu(*WORD)
        d.see("Отменить")
        d.click("Абзац…")
        d.see("Выровнять по центру", "Ctrl+E", "Увеличить отступ", "Разрыв страницы", "Ctrl+Enter")
        self.pick("Выровнять по центру")
        d.see(hidden=["Разрыв страницы"])

    def test_menu_delete(self) -> None:
        d = self.start(sheet=True)
        d.keyboard.press("right", CTRL | SHIFT)
        self.menu(*WORD)
        d.see("Выделено 1 слово")
        self.pick("Удалить")
        d.see("4 слова")                                                                # в углу — уже без него
        self.assertEqual(self.saved(), "два три\nвторая строка\n")

    def test_menu_over_question(self) -> None:
        """Лист закрыт окном «Открыть»: пунктов документа нет, общие есть."""
        d = self.start(sheet=True)
        d.keyboard.press("o", CTRL)
        d.see("Имя файла")
        d.tang.settle()
        d.hand.click(640, 300, button=2)
        d.see("Свернуть", "Закрыть", "Пуск", hidden=["Выделить…"])

    def test_menu_closes_list(self) -> None:
        d = self.start(sheet=True)
        d.keyboard.press("p", CTRL | SHIFT)
        d.see("72")
        self.menu(700, 400)
        d.see("У курсора", hidden=["72"])

    def test_menu_in_window(self) -> None:
        d = self.start(sheet=True)
        d.keyboard.press("f11")
        d.see("Тексты")
        time.sleep(1.5)                                                                 # окно открылось заново и нарисовало лист
        d.tang.settle()
        self.menu(700, 400)
        d.see("У курсора", "Оформление…")


if __name__ == "__main__":
    unittest.main()
