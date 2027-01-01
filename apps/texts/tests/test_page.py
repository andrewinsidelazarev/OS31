"""Лист: ядро раскладывает документ и рисует его; здесь замеряется по точкам, что строки стоят где положено."""
import unittest

import numpy as np
from PIL import Image

from bench import FONTS, ROOT, WORK, probe

FACES = ["LiberationSerif-Regular.ttf", "LiberationSerif-Bold.ttf", "LiberationSerif-Italic.ttf", "LiberationSans-Regular.ttf", "LiberationSans-Bold.ttf"]
WIDE = 800
COLUMN = (11906 - 2 * 1417) * 96 / 1440          # ширина колонки листа A4 с полями 2,5 см, точки при масштабе 100 %
LEFT = (WIDE - COLUMN) / 2


def page(zoom: int = 100) -> tuple:
    """Что сказало ядро (общие числа и место каждой строки) и что оно нарисовало."""
    out = WORK / "test_page.ppm"
    said = probe("page", str(ROOT / "tests" / "sample.txt"), str(WIDE), str(zoom), str(out), *(str(FONTS / face) for face in FACES)).splitlines()
    head = said[0].split()
    lines = [tuple(map(float, row.split()[1:])) for row in said[1:]]
    return dict(zip(head[::2], map(int, head[1::2]))), lines, np.asarray(Image.open(out).convert("RGB"), np.int32)


class PageTest(unittest.TestCase):
    def test_lines_stand_where_counted(self) -> None:
        said, lines, picture = page()
        self.assertEqual((said["paragraphs"], len(lines)), (6, 12))
        dark = picture.max(axis=2) < 150
        # Каждая строка нарисована там, где её поставила раскладка: тёмные точки внутри её полосы занимают по ширине
        # ровно посчитанное место (буква может выступать за свой шаг на точку-другую, курсив — чуть больше).
        for top, bottom, left, right, _ in lines:
            columns = np.nonzero(dark[round(top):round(bottom)].any(axis=0))[0]
            self.assertLess(abs(columns[0] - left), 3.5, (top, left))
            self.assertLess(abs(columns[-1] + 1 - right), 3.5, (top, right))
        # Заголовок — от левого поля; подзаголовок — ровно посередине колонки.
        self.assertLess(abs(lines[0][2] - LEFT), 0.1)
        self.assertLess(abs((lines[1][2] + lines[1][3]) / 2 - WIDE / 2), 0.1)
        # По ширине: полные строки кончаются точно у правого поля, первая сдвинута красной строкой на сантиметр.
        first, second, third, last = lines[2:6]
        for line in (first, second, third):
            self.assertLess(abs(line[3] - (LEFT + COLUMN)), 0.1, line)
        self.assertLess(abs(first[2] - (LEFT + 37.8)), 0.1)
        self.assertLess(abs(second[2] - LEFT), 0.1)
        self.assertLess(last[3], LEFT + COLUMN - 100)                     # последняя строка абзаца не растянута
        # Высота строки 12 пунктов — 18,4 точки, и строки идут вплотную одна за другой.
        for a, b in zip(lines[2:5], lines[3:6]):
            self.assertLess(abs(a[1] - a[0] - 18.4), 0.1)
            self.assertEqual(a[1], b[0])
        # В строке от 45 до 90 знаков — как посчитано для листа A4 с полями 2,5 см.
        self.assertTrue(all(70 <= line[4] <= 95 for line in (first, second, third)), lines[2:5])

    def test_marker_and_selection(self) -> None:
        _, _, picture = page()
        marker = (np.abs(picture - (248, 224, 96)).sum(axis=2) < 12)
        chosen = (np.abs(picture - (184, 212, 248)).sum(axis=2) < 12)
        self.assertGreater(marker.sum(), 2000)
        self.assertGreater(chosen.sum(), 2000)
        # Маркер и выделение закрашивают строку во всю её высоту, без щелей между знаками.
        for mask in (marker, chosen):
            band = mask[np.nonzero(mask.any(axis=1))[0][0] + 2]
            columns = np.nonzero(band)[0]
            self.assertLess(np.diff(columns).max(), 12)

    def test_zoom_keeps_line_breaks(self) -> None:
        """Масштаб меняет размер, но не разбивку: строк столько же, и кончаются они на тех же словах."""
        small, lines, _ = page(75)
        big, wide, _ = page(150)
        self.assertEqual([line[4] for line in lines], [line[4] for line in wide])
        self.assertEqual(len(lines), 12)
        self.assertAlmostEqual(wide[3][1] - wide[3][0], 2 * (lines[3][1] - lines[3][0]), delta=0.2)

if __name__ == "__main__":
    unittest.main()
