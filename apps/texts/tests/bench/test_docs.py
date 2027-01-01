"""Документы RTF и DOCX в программе: открыть, показать, предупредить о непоказанном, сохранить — на стенде ОС, клавишами и мышью."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import papers                                                                           # noqa: E402
from test_files import FilesTest as Files                                               # noqa: E402
from test_texts import PAPER, Bench                                                     # noqa: E402
from textdesk import TextDesk                                                           # noqa: E402
from host import ABI                                                                    # noqa: E402

CTRL, SHIFT = ABI["INPUT_CTRL"], ABI["INPUT_SHIFT"]
RED = (200, 40, 40)
PLAIN = "<w:p><w:r><w:t xml:space=\"preserve\">Обычные слова, </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>жирные слова</w:t></w:r></w:p>"
FORMULA = '<w:p><m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x=1</m:t></m:r></m:oMath></w:p>'  # этого программа не показывает


class DocsTest(Bench):
    press, file = Files.press, Files.file

    def paper(self, name: str, data: bytes, **how) -> TextDesk:
        """Стол с этим документом."""
        self.path = "/evo/" + name
        self.d = TextDesk({name: data}, self.path, texts_theme="light", texts_fonts_skip="Times New Roman", **how)
        self.addCleanup(self.d.stop)
        self.d.begin()
        self.wait(lambda: self.color(620, 660) == PAPER)
        self.d.tang.settle()
        return self.d

    def save(self) -> bytes:
        self.d.keyboard.press("s", CTRL)
        self.d.see("Сохранено", hidden=["Имя файла"])
        self.d.see(hidden=["Сохранено"])
        return self.file(self.path)

    def button(self, name: str) -> None:
        """Кнопка вопроса — самая нижняя из таких надписей."""
        self.d.see(name)
        self.d.tang.settle()
        x, y = max(self.d.places(name), key=lambda p: p[1])
        self.d.hand.click(x + 4, y - 4)

    # ---- Открыть и сохранить ----

    def test_rtf_stays_rtf(self) -> None:
        d = self.paper("Письмо.rtf", papers.rtf("Обычные слова, {\\b жирные слова}\\par Вторая строка"))
        d.see("Письмо.rtf", "6 слов")
        self.press("x")
        text = self.save().decode("ascii")
        self.assertTrue(text.startswith("{\\rtf1"))
        self.assertIn("x\\'ce", text)                                                   # «xО» в кодировке Windows
        self.assertIn("\\b", text)

    def test_keys_of_small_letters(self) -> None:
        """Индексы и масштаб: клавиши делают то, что о них сказано в подсказках и в меню."""
        d = self.paper("Письмо.rtf", papers.rtf("Вода"))
        self.assertEqual([sign in self.save() for sign in (b"\\super", b"\\sub")], [False, False])
        d.keyboard.press("a", CTRL)
        d.keyboard.press(".", CTRL)
        self.assertEqual([sign in self.save() for sign in (b"\\super", b"\\sub")], [True, False])
        d.keyboard.press(",", CTRL)
        self.assertEqual([sign in self.save() for sign in (b"\\super", b"\\sub")], [False, True])
        d.keyboard.press("=", CTRL)
        d.see("125 %")
        d.keyboard.press("-", CTRL)
        d.see("117 %")

    def test_docx_stays_docx(self) -> None:
        d = self.paper("Письмо.docx", papers.docx(PLAIN))
        d.see("Пись….docx", "4 слова", hidden=["Понятно"])                             # всё взято — и говорить не о чем
        self.press("x")
        text = papers.text(self.save())
        self.assertIn("xОбычные слова, ", text)
        self.assertRegex(text, r"<w:b/>.*жирные слова")
        d.keyboard.press("z", CTRL)
        self.assertNotIn("xОбычные", papers.text(self.save()))

    def test_named_wrong(self) -> None:
        """Вид узнаём по содержимому, а не по имени: RTF, названный .doc, — обычное дело."""
        d = self.paper("Договор.doc", papers.rtf("Стороны договорились"))
        d.see("Договор.doc", "2 слова")

    def test_bad_documents(self) -> None:
        whole = papers.docx(PLAIN)
        bad = {"битый.docx": whole[: len(whole) // 2], "старый.doc": papers.compound("WordDocument"), "закрытый.docx": papers.compound("EncryptedPackage"), "таблица.xlsx": whole.replace(b"word/", b"xl__/")}
        d = self.start("раз два три\n", tree={"Плохие": bad})
        d.keyboard.press("o", CTRL)
        d.see("Имя файла")
        self.choose("Документы и тексты", "Все файлы", "Документы и тексты")
        x, y = d.at("Плохие")
        d.hand.click(x, y); d.hand.click(x, y)
        d.see("битый.docx")
        for name, words in (("битый.docx", "Файл испорчен"), ("старый.doc", "старый документ Word"), ("закрытый.docx", "закрыт паролем"), ("таблица.xlsx", "Такой файл программа не умеет")):
            self.d.tang.settle()
            place = next(p for p in d.places(name) if 460 < p[0] and 220 < p[1] < 460)
            d.hand.click(place[0] + 4, place[1] - 4)
            self.press("", "\r")
            d.see(words, "Имя файла")
        self.press("", "esc")
        d.see(hidden=["Имя файла"])
        self.press("x")
        self.assertEqual(self.saved(), "xраз два три\n")                                # прежний документ на месте

    def test_slow_card(self) -> None:
        """Карта медленная, а файл большой: видно, сколько прочитано и записано, и после этого плашка не остаётся."""
        d = self.start("раз два три\n", tree={"Том.txt": ("Съешь же ещё этих мягких булок.\n" * 4000).encode()})
        d.keyboard.press("o", CTRL)
        d.see("Том.txt")
        d.tang.settle()
        place = next(p for p in d.places("Том.txt") if 460 < p[0] and 220 < p[1] < 460)
        d.hand.click(place[0] + 4, place[1] - 4)
        d.tang.settle()
        d.disks.disks["evo"][0].set(delay_ms=20)
        self.press("", "\r")
        d.see("Читаю файл… ", " %", timeout=30)
        d.see("Строка 1, столбец 1", hidden=["Читаю файл…", "Имя файла"], timeout=30)
        d.disks.disks["evo"][0].set(delay_ms=4)                                         # запись — это ещё и правка таблиц диска: обращений куда больше
        self.press("x")
        d.keyboard.press("s", CTRL)
        d.see("Сохраняю… ", timeout=30)
        d.see("Сохранено", hidden=["Сохраняю…"], timeout=30)

    # ---- Чего программа не показывает ----

    def test_notice_and_question(self) -> None:
        d = self.paper("Отчёт.docx", papers.docx(PLAIN + FORMULA))
        d.see("Понятно", "формулы")
        self.press("x")                                                                 # печатать плашка не мешает
        d.see("Понятно")
        self.press("", "esc")                                                           # Esc убирает её, а не выделение
        d.see(hidden=["Понятно"])
        d.keyboard.press("s", CTRL)
        d.see("чего программа", "формулы", "Всё равно заменить")
        self.press("", "\r")                                                            # Enter — «Отмена»
        d.see(hidden=["Всё равно заменить"])
        self.assertIn("oMath", papers.text(self.file(self.path)))
        d.keyboard.press("s", CTRL)
        self.button("Всё равно заменить")
        d.see("Сохранено", hidden=["Всё равно заменить"])
        self.assertNotIn("oMath", papers.text(self.file(self.path)))
        d.see(hidden=["Сохранено"])
        self.press("y")
        self.assertIn("xyОбычные", papers.text(self.save()))                            # терять больше нечего — и вопроса нет

    def test_save_the_rest_elsewhere(self) -> None:
        """«Сохранить как…» из вопроса о прежнем файле: он остаётся целым, а рядом ложится новый."""
        d = self.paper("Отчёт.docx", papers.docx(PLAIN + FORMULA))
        d.click("Понятно")
        d.see(hidden=["Понятно"])
        self.press("x")
        d.keyboard.press("s", CTRL)
        self.button("Сохранить как…")
        d.see("Имя файла", "Отчёт.docx", hidden=["Всё равно заменить", "UTF-8"])
        self.press("New", "\r")
        d.see("Сохранено", hidden=["Имя файла"])
        self.assertIn("oMath", papers.text(self.file(self.path)))
        self.assertIn("xОбычные", papers.text(self.file("/evo/New.docx")))

    # ---- Простой текст и документ ----

    def test_plain_text_is_asked(self) -> None:
        d = self.paper("Письмо.rtf", papers.rtf("Обычные слова, {\\b жирные слова}"))
        d.keyboard.press("s", CTRL | SHIFT)
        d.see("Имя файла", "Письмо.rtf", hidden=["UTF-8"])
        self.choose("Текст с оформлением", "Простой текст", "Документ Word")
        d.see("Письмо.txt", "UTF-8")
        self.press("", "\r")
        d.see("В TXT пропадёт: оформление")
        self.button("Сохранить как документ")
        d.see("Письмо.docx", hidden=["В TXT пропадёт", "UTF-8"])
        self.press("", "\r")
        d.see("Сохранено", "Пись….docx", hidden=["Имя файла"])
        self.assertIn("жирные слова", papers.text(self.file("/evo/Письмо.docx")))
        self.assertIsNone(self.file("/evo/Письмо.txt"))
        d.see(hidden=["Сохранено"])
        d.keyboard.press("s", CTRL | SHIFT)
        d.see("Имя файла")
        self.choose("Документ Word", "Простой текст", "Текст с оформлением")
        self.press("", "\r")
        self.button("Всё равно в TXT")
        d.see("В TXT оформления не бывает", hidden=["Имя файла"])
        self.assertEqual(self.file("/evo/Письмо.txt").decode(), "Обычные слова, жирные слова")

    def test_new_document_with_looks(self) -> None:
        """Новый документ с оформлением предлагаем сохранить так, чтобы оно не пропало."""
        d = self.start("раз\n")
        d.keyboard.press("n", CTRL)
        d.see("Новый до…")
        d.keyboard.press("b", CTRL)
        self.press("Bold")
        d.keyboard.press("s", CTRL)
        d.see("Сохранить как", "Bold.docx")
        self.press("", "\r")
        d.see("Сохранено", hidden=["Имя файла"])
        self.assertRegex(papers.text(self.file("/evo/Bold.docx")), r"<w:b/>.*Bold")

    # ---- Картинки ----

    def test_picture(self) -> None:
        d = self.paper("Фото.docx", papers.docx(papers.PICTURE + PLAIN, picture=("1.png", papers.png(64, 32, RED))), pictures=("png",))
        self.wait(lambda: all(abs(a - b) <= 10 for a, b in zip(self.color(500, 220) or PAPER, RED)))
        d.keyboard.press("end", CTRL)
        self.press("x")
        data = self.save()
        self.assertIn("жирные словаx", papers.text(data).replace("</w:t></w:r><w:r><w:t>", ""))
        pack = papers.unpack(data)
        kept = [name for name in pack.namelist() if name.endswith(".png")]
        self.assertEqual(pack.read(kept[0]), papers.png(64, 32, RED))                   # картинка — байт в байт прежняя

    def test_picture_nobody_can_show(self) -> None:
        d = self.paper("Схема.docx", papers.docx(papers.PICTURE + PLAIN, picture=("1.wmf", b"\xd7\xcd\xc6\x9a" + bytes(60))), pictures=("png",))
        d.see("Такую картинку показать нельзя")


if __name__ == "__main__":
    unittest.main()
