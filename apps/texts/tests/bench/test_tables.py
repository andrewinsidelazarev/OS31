"""Таблицы, сноски, колонтитулы, примечания и надписи — клавишами и мышью, как это делает человек. Что вышло, смотрим в сохранённом
файле: щуп (tools/probe) читает его тем же ядром и пересказывает словами, а здесь пересказ сжимается до самого нужного."""
import re
import subprocess
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import papers                                                                           # noqa: E402
from test_docs import DocsTest as Docs                                                  # noqa: E402
from test_texts import Bench                                                            # noqa: E402
from host import ABI                                                                    # noqa: E402

CTRL, SHIFT, ALT = ABI["INPUT_CTRL"], ABI["INPUT_SHIFT"], ABI["INPUT_ALT"]
PROBE = Path(__file__).resolve().parents[2] / "target/release/probe.exe"
WORK = PROBE.parents[1] / "bench"
WORK.mkdir(parents=True, exist_ok=True)
SIDE = (700, 500)                                                                       # пустое место листа под текстом


def story(data: bytes, name: str) -> list[str]:
    """Пересказ файла: абзац — его слова (* — вложение в строке, # — то, что стоит поверх листа), таблица — «ряд» и «ячейка»."""
    path = WORK / f"story_{name}"
    path.write_bytes(data)
    said = subprocess.run([PROBE, "retell", path], capture_output=True, check=True).stdout.decode().splitlines()
    out = []
    for line in said[1:]:
        line = line.strip()
        words = line.split(" ")
        match words[0]:
            case "ParaStyle":
                out.append("".join(re.findall("«(.*?)»", line)).replace("\uFFFC", "*").replace("\uFFFB", "#"))
            case "таблица":
                out.append("таблица " + re.sub(r"[\[\]]", "", line.split("[")[1].split("]")[0]))
            case "ряд":
                out.append("ряд шапка" if words[2] == "true" else "ряд")
            case "ячейка":
                out.append("продолжение" if words[1] == "false" else "ячейка" + (f" x{words[2]}" if words[2] != "1" else ""))
            case "сноска":
                out.append("концевая" if words[1] == "true" else "сноска")
            case "Frame":
                wide, high = re.search(r"width: (\d+), height: (\d+)", line).groups()
                out.append(f"надпись {wide}x{high}")
            case "[Remark":
                out += [f"примечание: {text}" for text in re.findall(r'text: "(.*?)"', line)]
            case "потери" | "[]":
                pass
            case _:
                out.append(line)
    return out


class Papers(Docs):
    """Помощники: документ, меню, вставка."""

    page = "width: 11906, height: 16838, left: 1417"                                    # лист, если в файле о нём ни слова

    def open(self, body: str = "<w:p><w:r><w:t>Начало</w:t></w:r></w:p>", name: str = "Лист.docx") -> None:
        self.paper(name, papers.rtf(body) if name.endswith("rtf") else papers.docx(body))
        # Точек экрана в твипе и где начинается текст: лист стоит посередине окна.
        zoom = next(int(line.split()[0]) for line in self.d.see(" %") if line.endswith(" %"))
        wide, left = map(int, re.search(r"width: (\d+).*? left: (\d+)", self.page).groups())
        self.scale = zoom * 96 / 1440 / 100
        self.left = (self.d.hand.limit[0] - round(wide * self.scale)) / 2 + left * self.scale
        self.d.keyboard.press("end", CTRL)

    def told(self) -> list[str]:
        return story(self.save(), self.id().rsplit(".", 1)[-1] + self.path[self.path.rfind("."):])  # проверки идут разом, файл у каждой свой

    def menu(self, *way: str, at: tuple[int, int] | None = None) -> None:
        """Меню у курсора (или там, куда показали) и путь по нему."""
        self.d.tang.settle()
        if at:
            self.d.hand.click(*at, button=2)
        else:
            self.d.keyboard.press("menu")
        self.d.see("Пуск")
        for step in way:
            self.d.click(step)
        self.d.see(hidden=["Пуск"])
        self.d.tang.settle()

    def call_menu(self, at: tuple[int, int] | None = None) -> None:
        """Открыть меню программы. На загруженном ПК она может не успеть с ответом — тогда оболочка показывает меню самого окна, и мы
        спрашиваем ещё раз."""
        for _ in range(3):
            self.d.tang.settle()
            if at:
                self.d.hand.click(*at, button=2)
            else:
                self.d.keyboard.press("menu")
            if any("Оформление…" in line for line in self.d.see("Пуск")):
                return
            self.d.keyboard.press("esc")
            self.d.see(hidden=["Пуск"])
        self.fail("программа не дала меню")

    def type(self, *texts: str) -> None:
        """Набрать; между кусками — Tab."""
        for number, text in enumerate(texts):
            if number:
                self.d.keyboard.press("\t")
            self.d.keyboard.type(text)
            self.d.tang.settle()                                                        # очередь клавиш ОС не бездонная, а человек так быстро не печатает

    def table(self, rows: int, columns: int) -> None:
        self.d.keyboard.press("t", ALT)
        self.d.see("Таблица")
        self.press("", *["right"] * (columns - 2), *["down"] * (rows - 2), "\r")
        self.d.see(hidden=["Таблица"])
        self.d.tang.settle()


class TablesTest(Papers, Bench):
    def test_table_by_keys(self) -> None:
        """Alt+T, стрелки и Enter — таблица; Tab — следующая ячейка, а за последней — новый ряд; Shift+Tab — назад."""
        self.open()
        self.table(2, 3)
        self.type("aa", "bb", "cc", "dd", "ee", "ff", "gg")
        self.d.keyboard.press("\t", SHIFT)
        self.type("ff2")                                                                # содержимое ячейки выделено: набрал — заменил
        rows = ["ряд", "ячейка", "aa", "ячейка", "bb", "ячейка", "cc", "ряд", "ячейка", "dd", "ячейка", "ee", "ячейка", "ff2", "ряд", "ячейка", "gg", "ячейка", "", "ячейка", ""]
        told = self.told()
        self.assertEqual(told[:1] + told[2:], ["Начало", *rows, ""])
        wide = [int(one) for one in told[1].split(" ", 1)[1].split(", ")]
        self.assertTrue(len(wide) == 3 and max(wide) - min(wide) <= 2, told[1])
        for _ in range(12):
            self.d.keyboard.press("z", CTRL)
        self.assertEqual(self.told(), ["Начало"])                                       # отменяется всё, до самой вставки

    def test_table_by_mouse_in_rtf(self) -> None:
        """Кнопка в столбце, клетка сетки — и та же таблица в RTF."""
        self.open("Начало\\par", "Лист.rtf")
        self.d.keyboard.press("t", ALT)
        x, y = self.d.at("Таблица")
        self.d.hand.click(x + 2 * 26 + 12, y + 2 * 26 + 36)                             # третий столбец, третий ряд
        self.d.see(hidden=["Таблица"])
        self.type("1", "2")
        told = self.told()
        self.assertEqual((told.count("ряд"), told.count("ячейка"), told[2:6]), (3, 9, ["ряд", "ячейка", "1", "ячейка"]))

    def test_rows_and_columns(self) -> None:
        """Строки и столбцы: вставить, удалить, шапка, вся таблица."""
        self.open()
        self.table(2, 2)
        self.type("a", "b", "c", "d")
        self.menu("Строки и столбцы…", "Вставить строку выше")
        self.type("x")
        self.menu("Строки и столбцы…", "Вставить столбец справа")
        self.type("y")
        cells = lambda told: [one for one in told[2:-1] if one != "ячейка"]             # noqa: E731
        told = self.told()
        self.assertEqual((told.count("ряд"), told.count("ячейка"), told.count("x"), told.count("y")), (3, 9, 1, 1))
        self.menu("Строки и столбцы…", "Удалить столбец")
        self.menu("Строки и столбцы…", "Удалить строку")
        self.assertEqual(cells(self.told()), ["ряд", "a", "b", "ряд", "c", "d"])
        self.menu("Строки и столбцы…", "Повторять до этой строки")
        told = self.told()
        self.assertEqual((told.count("ряд шапка"), told.index("ряд шапка")), (told.count("ряд шапка") or 1, 2))
        self.menu("Строки и столбцы…", "Удалить таблицу")
        self.assertEqual(self.told(), ["Начало", ""])

    def test_merge_and_split(self) -> None:
        """Выделить столбец, объединить, разделить обратно."""
        self.open()
        self.table(2, 2)
        self.type("a", "b", "c", "d")
        self.menu("Выделить ячейки…", "Столбец")
        self.d.see("Выделено 2 слова")
        self.menu("Строки и столбцы…", "Объединить ячейки")
        self.assertEqual(self.told()[2:], ["ряд", "ячейка", "a", "ячейка", "b", "d", "ряд", "ячейка", "c", "продолжение", ""])
        self.menu("Строки и столбцы…", "Разделить ячейку")
        self.assertEqual(self.told()[2:], ["ряд", "ячейка", "a", "ячейка", "b", "d", "ряд", "ячейка", "c", "ячейка", "", ""])
        self.menu("Выделить ячейки…", "Строку")
        self.menu("Строки и столбцы…", "Объединить ячейки")
        self.assertEqual(self.told()[2:], ["ряд", "ячейка x2", "a", "b", "d", "ряд", "ячейка", "c", "ячейка", "", ""])

    def test_erase_chosen_cells(self) -> None:
        """Delete на выделенных ячейках стирает слова, а таблица остаётся; вырезать и вставить — слова возвращаются."""
        self.open()
        self.table(2, 2)
        self.type("a", "b", "c", "d")
        self.menu("Выделить ячейки…", "Всю таблицу")
        self.d.see("Выделено 4 слова")
        self.d.keyboard.press("delete")
        empty = ["ряд", "ячейка", "", "ячейка", ""] * 2 + [""]
        self.assertEqual(self.told()[2:], empty)
        self.d.keyboard.press("z", CTRL)
        self.assertEqual([one for one in self.told()[2:] if len(one) == 1], ["a", "b", "c", "d"])

    def test_copy_cells(self) -> None:
        """Ctrl+C на строке таблицы и Ctrl+V за таблицей: появляется вторая — из одной этой строки; Ctrl+Z её убирает."""
        self.open()
        self.table(2, 2)
        self.type("a", "b", "c", "d")
        old = self.told()
        self.menu("Выделить ячейки…", "Строку")
        self.d.see("Выделено 2 слова")
        self.d.keyboard.press("c", CTRL)
        self.d.keyboard.press("end", CTRL)
        self.d.tang.settle()
        self.d.keyboard.press("v", CTRL)
        self.d.tang.settle()
        told = self.told()
        self.assertEqual(told[:len(old) - 1], old[:-1])
        self.assertEqual([one for one in told[len(old) - 1:] if one == "ряд" or len(one) == 1], ["ряд", "c", "d"])
        self.d.keyboard.press("z", CTRL)
        self.assertEqual(self.told(), old)

    def test_drag_the_border(self) -> None:
        """Границу столбца ведут мышью: сумма ширин та же, рядом с границей — её размер в сантиметрах."""
        self.open()
        self.table(2, 2)
        self.type("a")
        columns = lambda: [int(one) for one in self.told()[1].split(" ", 1)[1].split(", ")]  # noqa: E731
        old, d = columns(), self.d
        x, y = round(self.left + old[0] * self.scale), 72
        d.hand.to(x, y)
        d.hand.press()
        d.hand.to(x - 30, y)
        d.see(" см")
        d.hand.to(x - 60, y)
        d.hand.release()
        d.see(hidden=[" см"])
        new = columns()
        self.assertAlmostEqual(new[0], old[0] - 60 / self.scale, delta=30)
        self.assertEqual(sum(new), sum(old))
        d.keyboard.press("z", CTRL)
        self.assertEqual(columns(), old)


if __name__ == "__main__":
    unittest.main()
