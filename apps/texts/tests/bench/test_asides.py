"""Сноски, колонтитулы, номера страниц, примечания и надписи: вставить, набрать, вернуться в текст, убрать — и что вышло в файле."""
import re
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import papers                                                                           # noqa: E402
from test_tables import Papers                                                          # noqa: E402
from test_texts import Bench                                                            # noqa: E402
from host import ABI                                                                    # noqa: E402

CTRL, SHIFT = ABI["INPUT_CTRL"], ABI["INPUT_SHIFT"]
RTF = ("Начало\\par", "Лист.rtf")


class AsidesTest(Papers, Bench):
    def back(self) -> None:
        self.d.keyboard.press("esc")
        self.d.tang.settle()

    def test_note(self) -> None:
        """Сноска: знак встаёт у курсора, курсор — в её текст; Esc возвращает; убрать сноску — уходят и знак, и текст."""
        self.open()
        self.menu("Вставка…", "Сноска внизу страницы")
        self.type("note")
        self.back()
        self.type("!")
        self.assertEqual(self.told(), ["Начало*!", "сноска", "* note", "номер"])
        self.d.see("1 слово")                                                           # слова сносок в счёт не идут
        self.d.keyboard.press("left")
        self.menu("Вставка…", "Сноска в конце документа")
        self.type("end")
        self.assertEqual(self.told(), ["Начало**!", "сноска", "* note", "номер", "концевая", "* end", "номер"])
        self.menu("Убрать сноску")
        self.assertEqual(self.told(), ["Начало*!", "сноска", "* note", "номер"])
        self.d.keyboard.press("z", CTRL)
        self.assertEqual(self.told()[4:], ["концевая", "* end", "номер"])

    def test_note_in_rtf(self) -> None:
        self.open(*RTF)
        self.menu("Вставка…", "Сноска внизу страницы")
        self.type("note")
        self.back()
        self.assertEqual(self.told()[:4], ["Начало*", "сноска", "* note", "номер"])

    def test_heads(self) -> None:
        """Верхний и нижний колонтитулы и номера страниц в них."""
        self.open()
        self.menu("Вставка…", "Верхний колонтитул")
        self.type("top ")
        self.menu("Вставка…", "Номер страницы")
        self.back()
        self.type("!")
        self.menu("Вставка…", "Нижний колонтитул")
        self.type("of ")
        self.menu("Вставка…", "Число страниц")
        self.assertEqual(self.told(), ["Начало!", "колонтитул 0", "top *", "Page", "колонтитул 3", "of *", "Pages"])
        self.menu("Убрать колонтитул")
        self.assertEqual(self.told(), ["Начало!", "колонтитул 0", "top *", "Page"])
        self.menu("Вставка…", "Верхний колонтитул")                                     # второй раз — в тот же, а не ещё один
        self.type("+")
        self.assertEqual([one for one in self.told() if "+" in one or "колонтитул" in one], ["колонтитул 0", self.told()[2]])

    def test_what_txt_loses(self) -> None:
        """Перед сохранением в TXT названо всё, что пропадёт, — и только это."""
        self.open()
        self.menu("Вставка…", "Верхний колонтитул")
        self.type("top")
        self.back()
        self.d.keyboard.press("s", CTRL | SHIFT)
        self.d.see("Имя файла", "Сохранить как")
        self.choose("Документ Word", "Простой текст", "Текст с оформлением")
        self.press("", "\r")
        self.d.see("В TXT пропадёт: оформление,", "колонтитулы", "Всё равно в TXT", hidden=["картинки", "примечания", "сетка"])

    def test_heads_in_rtf(self) -> None:
        self.open(*RTF)
        self.menu("Вставка…", "Нижний колонтитул")
        self.menu("Вставка…", "Номер страницы")
        told = self.told()
        self.assertEqual(told[told.index("колонтитул 3"):], ["колонтитул 3", "*", "Page"])

    def test_head_of_a_file(self) -> None:
        """Колонтитул из чужого файла виден, правится щелчком и остаётся после сохранения; предупреждать не о чем."""
        self.paper("Лист.docx", papers.docx("<w:p><w:r><w:t>Начало</w:t></w:r></w:p>", header="Фирма"))
        self.d.see("Лист.docx", hidden=["Понятно"])
        self.press("x")
        self.assertEqual(self.told(), ["xНачало", "колонтитул 0", "Фирма"])

    def test_remark(self) -> None:
        """Примечание к слову у курсора: написать, прочитать под указателем, изменить, убрать."""
        self.open()
        d = self.d
        self.menu_open("Вставка…", "Примечание")
        d.see("Готово")
        d.keyboard.type("why")
        d.keyboard.press("\r")
        d.see(hidden=["Готово"])
        self.assertEqual(self.told(), ["Начало", "примечание: why"])
        d.hand.to(round(self.left) + 20, 40)
        d.see("why", "Примечание, ")                                                    # подсказка: чьё, когда и что
        d.hand.to(1000, 600)
        d.see(hidden=["why"])
        self.menu_open("Изменить примечание")
        d.see("Готово", "why")
        self.press("", "end", *" not", "\r")
        d.see(hidden=["Готово"])
        self.assertEqual(self.told(), ["Начало", "примечание: why not"])
        self.menu("Убрать примечание")
        self.assertEqual(self.told(), ["Начало"])

    def menu_open(self, *way: str) -> None:
        """Пункты, после которых открывается вопрос."""
        self.call_menu()
        for step in way:
            self.d.click(step)

    def test_frame(self) -> None:
        """Надпись: вставить, набрать, выбрать щелчком по краю, растянуть за угол, удалить клавишей и из меню."""
        self.open()
        d = self.d
        self.menu("Вставка…", "Надпись")
        self.type("box")
        told = self.told()
        self.assertEqual((told[0], told[1][:12], told[2]), ("Начало#", "надпись 3402", "box"))
        # Надпись стоит у правого края текста: левый нижний угол — в 3402 твипах левее.
        right = self.left + 9072 * self.scale
        x = round(right - 3402 * self.scale)
        # Пока в надписи пишут, квадратиков нет. Щелчок по краю выбирает её целиком и в документе ничего не меняет.
        d.hand.to(x, 50)
        d.hand.press()
        d.hand.release()
        self.assertEqual(self.told(), told)
        d.hand.to(x, 60)
        d.hand.press()
        d.hand.to(x - 20, 60)
        d.see(" × ", " см")
        d.hand.release()
        d.see(hidden=[" см"])
        self.assertNotEqual(self.told(), told)
        d.keyboard.press("z", CTRL)
        self.assertEqual(self.told(), told)
        # Esc снимает выбор, а курсор остаётся внутри: буква ложится в надпись.
        d.keyboard.press("esc")
        self.type("!")
        self.assertEqual(self.told()[2], "box!")
        d.keyboard.press("z", CTRL)
        # Выбранную целиком удаляет Delete, а любую — меню.
        d.hand.to(x, 50)
        d.hand.press()
        d.hand.release()
        d.keyboard.press("delete")
        self.assertEqual(self.told(), ["Начало"])
        d.keyboard.press("z", CTRL)
        self.assertEqual(self.told(), told)
        # Отмена ставит курсор туда, где надпись стоит в тексте. Щелчок внутри — и пункт меню на месте.
        d.hand.to(x + 60, 40)
        d.hand.press()
        d.hand.release()
        self.menu("Удалить надпись")
        self.assertEqual(self.told(), ["Начало"])

    def test_frame_in_rtf(self) -> None:
        self.open(*RTF)
        self.menu("Вставка…", "Надпись")
        self.type("box")
        told = self.told()
        self.assertEqual((told[0], told[1][:12], told[2]), ("Начало#", "надпись 3402", "box"))

    def test_only_possible(self) -> None:
        """Чего здесь не бывает, того в меню нет: сноска в сноске, колонтитул в колонтитуле."""
        self.open()
        self.menu("Вставка…", "Сноска внизу страницы")
        self.menu_open("Вставка…")
        self.d.see("Вставить таблицу", "Номер страницы", hidden=["Сноска внизу страницы", "Надпись", "Примечание", "Верхний колонтитул", "Разрыв страницы"])
        self.back()
        self.d.see(hidden=["Пуск"])
        self.menu_open()
        self.d.see("Вернуться в текст", "Esc", "Убрать сноску")
        self.back()


if __name__ == "__main__":
    unittest.main()
