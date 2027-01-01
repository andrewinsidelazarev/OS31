"""Окна «Открыть» и «Сохранить как», вопросы о замене, потере букв и несохранённом — на стенде ОС, клавишами и мышью."""
import sys
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_texts import PATH, Bench                                                      # noqa: E402
from host import ABI, OsError                                                           # noqa: E402

CTRL, SHIFT, ALT = ABI["INPUT_CTRL"], ABI["INPUT_SHIFT"], ABI["INPUT_ALT"]
TREE = {"Письма": {"Дача.txt": "Ключ под ковриком\n".encode("cp866"), "Мороз.txt": b"-20\n", "Старое": {}},
        "Мотор.elf": b"\x7fELF\0\0\0\0", "фото.txt": b"\x89PNG\0\0\0", "Договор.rtf": b"{\\rtf1 x}"}


class FilesTest(Bench):
    def desk(self, text: str = "раз два три\n", **how):
        return self.start(text, tree=TREE, **how)

    def press(self, keys: str, *more) -> None:
        """Нажать подряд, как очень быстрый человек: двадцать нажатий в один миг переполнили бы очередь событий окна."""
        for key in [*keys, *more]:
            self.d.keyboard.press(key)
            time.sleep(0.02)

    def open(self) -> None:
        self.d.keyboard.press("o", CTRL)
        self.d.see("Имя файла", "Письма", self.path[5:])

    def save_as(self) -> None:
        self.d.keyboard.press("s", CTRL | SHIFT)
        self.d.see("Имя файла", "Сохранить как", "Письма")

    def file(self, path: str) -> bytes | None:
        try:
            return self.d.disks.app.get(path)
        except OsError:
            return None

    def row(self, name: str) -> tuple[int, int]:
        """Где имя в списке: то же имя бывает и в заголовке программы, и в поле."""
        self.d.see(name)
        self.d.tang.settle()
        places = [p for p in self.d.places(name) if p[0] > 460 and 220 < p[1] < 430]
        self.assertTrue(places, f"нет строки {name}: {self.d.tang.lines()}")
        return places[0][0] + 4, places[0][1] - 4

    def test_open_with_the_mouse(self) -> None:
        d = self.desk()
        self.open()
        self.assertFalse(any("Мотор" in line for line in d.tang.lines()))               # программам среди текстов не место
        x, y = self.row("Письма")
        d.hand.click(x, y); d.hand.click(x, y)
        d.see("Дача.txt", "Мороз.txt", hidden=["фото.txt"])
        d.hand.click(*self.row("Дача.txt"))
        d.tang.settle()
        x, y = [p for p in d.places("Открыть") if p[1] > 500][0][:2]
        d.hand.click(x + 4, y - 4); d.hand.click(x + 4, y - 4)                          # второй щелчок в текст не проваливается
        d.see("Дача.txt", hidden=["Имя файла"])
        d.keyboard.press("x")
        d.keyboard.press("s", CTRL)
        d.see("Сохранено")
        self.assertEqual(self.file("/evo/Письма/Дача.txt"), "xКлюч под ковриком\n".encode("cp866"))  # кодировка узнана и осталась
        self.assertEqual(self.file(PATH), "раз два три\n".encode())

    def test_open_with_the_keyboard(self) -> None:
        d = self.desk()
        self.open()
        self.press("", "down", "down", "\r")                                            # SYSTEM31, за ней «Письма»
        d.see("Дача.txt")
        d.keyboard.press("up", ALT)                                                     # выше — и выбрана папка, из которой вышли
        d.see("Заметки.txt", hidden=["Дача.txt"])
        d.tang.settle()
        self.press("", "\r")
        d.see("Мороз.txt")
        self.press("", "end", "\r")
        d.see("Мороз.txt", hidden=["Имя файла"])
        self.press("", "x")
        d.keyboard.press("s", CTRL)
        d.see("Сохранено")
        self.assertEqual(self.file("/evo/Письма/Мороз.txt"), b"x-20\n")
        self.assertEqual(d.settings.text("texts.folder"), "/evo/Письма")

    def test_escape_changes_nothing(self) -> None:
        d = self.desk()
        self.open()
        self.press("", "esc")
        d.see(hidden=["Имя файла"])
        d.tang.settle()
        self.press("x")
        self.assertEqual(self.saved(), "xраз два три\n")

    def test_what_is_not_text(self) -> None:
        d = self.desk()
        self.open()
        d.hand.click(*self.row("фото.txt"))
        self.press("", "\r")
        d.see("Это не текст", "Имя файла")
        self.assertFalse(any("Мотор" in line for line in d.tang.lines()))
        self.choose("Документы и тексты", "Все файлы", "Документы и тексты")
        d.see("Мотор.elf")                                                              # теперь видны и чужие — но открыть их нельзя
        d.hand.click(*self.row("Мотор.elf"))
        self.press("", "\r")
        d.see("Это не текст", "Имя файла")
        d.keyboard.press("\t")                                                          # поле имени: в нём «Мотор.elf»
        self.press("", *["\b"] * 9)
        self.press("nothing", "\r")
        d.see("Файла с таким именем", hidden=["Это не текст"])
        self.press("", "esc")
        d.see(hidden=["Имя файла"])
        self.press("x")
        self.assertEqual(self.saved(), "xраз два три\n")                                  # прежний документ на месте

    def test_open_in_another_encoding(self) -> None:
        d = self.desk()
        self.open()
        self.choose("Кодировка: авто", "KOI8-R", "DOS 866")
        d.hand.click(*self.row("Заметки.txt"))
        self.press("", "\r")
        d.see(hidden=["Имя файла"])
        self.press("x")
        d.keyboard.press("s", CTRL)
        d.see("Сохранено")
        self.assertEqual(self.file(PATH), b"x" + "раз два три\n".encode())              # прочитан чужой кодировкой и записан ею же: байты те же

    def test_save_under_another_name(self) -> None:
        d = self.desk()
        self.save_as()
        self.press("Copy")                                                              # предложенное имя заменяется, расширение остаётся
        d.see("Copy.txt")
        self.choose("UTF-8", "DOS 866", "KOI8-R")
        self.press("", "\r")
        d.see("Сохранено", hidden=["Имя файла"])
        self.assertEqual(self.file("/evo/Copy.txt"), "раз два три\n".encode("cp866"))
        self.assertEqual(self.file(PATH), "раз два три\n".encode())
        d.hand.to(1, 400)
        d.see("Copy.txt")                                                               # имя — в столбце команд
        d.see(hidden=["Сохранено"])
        self.press("x")                                                                 # дальше пишем уже в новый файл
        d.keyboard.press("s", CTRL)
        d.see("Сохранено")
        self.assertEqual(self.file("/evo/Copy.txt"), "xраз два три\n".encode("cp866"))

    def test_bad_names(self) -> None:
        d = self.desk()
        self.save_as()
        self.press("a:b", "\r")
        d.see("В имени не должно быть")
        self.press("", "home", "delete", "delete", "delete", *["delete"] * 4, "\r")
        d.see("Напишите имя файла")
        self.press("30.12", "\r")                                                       # «12» — не расширение
        d.see("Сохранено", hidden=["Имя файла"])
        self.assertEqual(self.file("/evo/30.12.txt"), "раз два три\n".encode())

    def test_replace_is_asked(self) -> None:
        d = self.desk()
        self.save_as()
        x, y = self.row("Письма")
        d.hand.click(x, y); d.hand.click(x, y)
        d.hand.click(*self.row("Мороз.txt"))
        self.press("", "\r")
        d.see("«Мороз.txt» уже существует")                                             # крупные заголовки стенд читает с разрывами
        self.press("", "\r")                                                            # Enter без выбора — «Отмена»
        d.see("Имя файла", hidden=["уже существует"])
        self.assertEqual(self.file("/evo/Письма/Мороз.txt"), b"-20\n")
        self.press("", "\r")
        d.see("«Мороз.txt» уже существует")
        d.tang.settle()
        x, y = max(d.places("Заменить"), key=lambda p: p[1])[:2]
        d.hand.click(x + 4, y - 4)
        d.see("Сохранено", hidden=["Имя файла"])
        self.assertEqual(self.file("/evo/Письма/Мороз.txt"), "раз два три\n".encode())

    def test_new_folder(self) -> None:
        d = self.desk()
        self.save_as()
        d.keyboard.press("n", CTRL | SHIFT)
        d.see("Новая папка", "Создать")
        self.press("Trip", "\r")
        d.see("Trip", "Здесь нет подходящих файлов", hidden=["Создать"])
        self.press("day", "\r")
        d.see("Сохранено", hidden=["Имя файла"])
        self.assertEqual(self.file("/evo/Trip/day.txt"), "раз два три\n".encode())

    def test_first_save_of_a_new_document(self) -> None:
        d = self.desk()
        d.keyboard.press("n", CTRL)
        d.see("Новый до…")                                                              # в столбце имя с многоточием
        self.press("Hello, world: 1", "\r")
        d.keyboard.press("s", CTRL)
        d.see("Сохранить как", "Hello, world 1.txt")                                    # имя — первая строка без запретных знаков
        self.press("", "\r")
        d.see("Сохранено", hidden=["Имя файла"])
        self.assertEqual(self.file("/evo/Hello, world 1.txt"), b"Hello, world: 1\r\n")

    def test_letters_that_do_not_fit(self) -> None:
        d = self.desk("Цена 5 € и 7 €\n", encoding="cp1251")
        self.save_as()
        self.choose("Windows-1251", "DOS 866", "KOI8-R")
        self.press("dos", "\r")
        d.see("кодировке DOS 866: 2")
        self.press("", "esc")
        d.see("Имя файла", hidden=["кодировке DOS 866"])
        self.assertIsNone(self.file("/evo/dos.txt"))
        self.press("", "\r")
        d.click("Записать в UTF-8")
        d.see("Сохранено", hidden=["Имя файла"])
        self.assertEqual(self.file("/evo/dos.txt"), "Цена 5 € и 7 €\n".encode())

    def test_undone_is_saved(self) -> None:
        """Отменили правку — в файле снова то же, что на экране: спрашивать о сохранении не о чем. А отменили то, что уже записано, — есть о чём."""
        d = self.desk()
        asks = lambda: (d.keyboard.press("f4", ALT), d.see("Сохранить изменения?"), self.press("", "esc"), d.see(hidden=["Сохранить изменения?"]))  # noqa: E731
        self.press("x")
        asks()
        d.keyboard.press("z", CTRL)
        d.keyboard.press("y", CTRL)                                                     # вернули отменённое — правка снова есть
        asks()
        d.keyboard.press("s", CTRL)
        d.see("Сохранено")
        self.assertEqual(self.file(PATH), "xраз два три\n".encode())
        d.keyboard.press("z", CTRL)                                                     # в файле «x» есть, а на экране уже нет
        asks()
        d.keyboard.press("y", CTRL)
        d.keyboard.press("f4", ALT)
        d.see("Карта Evo", hidden=["Сохранить изменения?", "Страница 1 из 1"])          # закрылась без вопросов

    def test_save_through_a_shortcut(self) -> None:
        """Открыли документ через ярлык и сохранили — новый текст в самом документе, а ярлык остался ярлыком."""
        d = self.desk()
        d.disks.app.link("/evo/Письма/Ярлык.txt", PATH)
        self.open()
        x, y = self.row("Письма")
        d.hand.click(x, y); d.hand.click(x, y)
        d.hand.click(*self.row("Ярлык.txt"))
        self.press("", "\r")
        d.see("Ярлык.txt", hidden=["Имя файла"])
        self.press("x")
        d.keyboard.press("s", CTRL)
        d.see("Сохранено")
        self.assertEqual(self.file(PATH), "xраз два три\n".encode())
        self.assertEqual(d.disks.app.real("/evo/Письма/Ярлык.txt"), PATH)

    def test_unsaved(self) -> None:
        d = self.desk()
        self.press("x")
        d.keyboard.press("f4", ALT)
        d.see("Сохранить изменения?", "«Заметки.txt»")
        self.press("", "esc")
        d.see(hidden=["Сохранить изменения?"])
        self.open()
        d.hand.click(*self.row("фото.txt"))
        self.press("", "esc")
        d.see(hidden=["Имя файла"])
        d.keyboard.press("n", CTRL)
        d.click("Не сохранять")
        d.see("Новый до…", "Абзац", hidden=["Сохранить изменения?"])                    # новый документ — и столбец команд снова на виду
        self.assertEqual(self.file(PATH), "раз два три\n".encode())
        self.press("y")
        d.keyboard.press("f4", ALT)
        d.see("Сохранить изменения?", "«Новый документ»")
        row = [d.at(name)[0] for name in ("Сохранить", "Не сохранять", "Отмена")]       # порядок кнопок во всей ОС один
        self.assertEqual(row, sorted(row))
        self.press("", "\t", "\r")                                                      # выбрана «Отмена», следующая по кругу — «Сохранить»
        d.see("Сохранить как", "y.txt")
        self.press("", "\r")
        d.see("Карта Evo", hidden=["Имя файла", "Сохранение", "Абзац"])                 # сохранено — и программа закрылась
        self.wait(lambda: self.file("/evo/y.txt") is not None)
        self.assertEqual(self.file("/evo/y.txt"), b"y")

    def test_all_keys(self) -> None:
        """F1 — список клавиш: с листа, из вопроса и из окна файлов. Под ним всё остаётся, как было. Того, чего программа не умеет, в списке нет."""
        d = self.desk(sheet=True)
        self.press("x")
        d.keyboard.press("f1")
        d.see("Снять оформление", "Ctrl+N", "Новый документ", "Ctrl+B / I / U", "Закрыть то, что открыто сверху", "Правый Alt / ПКМ", hidden=["Найти"])
        self.press("", "esc")
        d.see(hidden=["Снять оформление"])
        d.keyboard.press("f4", ALT)
        d.see("Сохранить изменения?")
        d.keyboard.press("f1")
        d.see("Снять оформление")
        self.press("", "esc")                                                           # закрылся список, а вопрос ждёт ответа
        d.see("Сохранить изменения?", hidden=["Снять оформление"])
        self.press("", "esc")
        d.see(hidden=["Сохранить изменения?"])
        self.open()
        d.keyboard.press("f1")
        d.see("Снять оформление")
        d.keyboard.press("f1")
        d.see("Имя файла", hidden=["Снять оформление"])

    def test_read_only_disk(self) -> None:
        d = self.desk(flags=ABI["BLOCK_FLAG_READ_ONLY"])
        self.press("x")
        d.keyboard.press("s", CTRL)
        d.see("Сохранить как", "На этот диск писать нельзя")
        self.press("", "\r")
        d.see("Имя файла", "На этот диск писать нельзя")

    def test_disk_is_taken_out(self) -> None:
        d = self.desk()
        self.open()
        d.disks.detach("evo")
        d.see("Нет ни одного диска", hidden=["Письма"])
        self.press("", "esc")
        d.see(hidden=["Имя файла"])

    def test_tips(self) -> None:
        d = self.desk()
        self.open()
        at = (1280 - 820) // 2, (720 - 518) // 2
        d.hand.to(at[0] + 46, at[1] + 90)
        d.see("Папка выше", "Alt+↑")
        d.hand.to(at[0] + 772, at[1] + 90)
        d.see("Новая папка", "Ctrl+Shift+N", hidden=["Папка выше"])
        d.hand.to(at[0] + 780, at[1] + 38)
        d.see("Esc", hidden=["Новая папка"])

    def words_fit(self, language: str, name: str, question: str, lose: str, drop: str) -> None:
        """Слова других языков длиннее: в окнах не должно остаться ни одного обрезанного."""
        d = self.desk("Он сказал: «да» — и ушёл на берег.\n", encoding="cp1251", shell_language=language)

        def whole() -> None:
            d.tang.settle()
            cut = [line for line in d.tang.lines(232, 1048) if "…" in line]
            self.assertEqual(cut, [])

        d.keyboard.press("s", CTRL | SHIFT)
        d.see(name, "Письма")
        whole()
        self.press("", "\t", " ")                                                       # «Вид файла»
        d.see(".docx")
        whole()
        self.press("", "esc", "\t")
        d.see(hidden=[".docx"])
        self.press("", " ")                                                             # список открывает ОС: клавиши — его, когда он уже виден
        d.see("KOI8-R")
        self.press("", "down", "\r")                                                    # Windows-1251 → DOS 866
        d.see("DOS 866", hidden=["KOI8-R"])
        self.press("", "\r")
        d.see(lose)
        whole()
        self.press("", "esc", "esc")
        d.see(hidden=[name])
        self.press("x")
        d.keyboard.press("f4", ALT)
        d.see(question, drop)
        whole()

    def test_words_fit_english(self) -> None:
        self.words_fit("en", "File name", "has been changed", "Write anyway", "Don’t save")

    def test_words_fit_italian(self) -> None:
        self.words_fit("it", "Nome del file", "è stato modificato", "Scrivi comunque", "Non salvare")


if __name__ == "__main__":
    unittest.main()
