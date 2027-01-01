"""Шрифты: наш разбор TrueType и наш растеризатор против FreeType (он внутри Pillow).

FreeType подгоняет контуры под сетку точек (хинтинг), мы — нет, поэтому точного совпадения не будет. На крупном кегле
подгонка двигает край меньше чем на точку, и картинки должны совпадать почти целиком.

Одно исключение — старые шрифты Microsoft (Times New Roman, Arial): акценты в них ставит на место не число в файле, а
программа хинтинга. Без неё точки над «ё» стоят на 3 % кегля выше, чем задумано. У Liberation, Noto, DejaVu и PT такого
нет: там место акцента записано числом. Поэтому Times проверяется без букв с акцентами.
"""
import struct
import unittest

import numpy as np
from PIL import ImageFont

from bench import FONTS, WORK, probe

TEXT = "AVgjQ@&Жщфйё§ßçÅéñ€№«»…—%08;"
FILES = ["LiberationSans-Regular.ttf", "LiberationSerif-Italic.ttf", "LiberationMono-Bold.ttf", "NotoSans-Regular.ttf", "DejaVuSans.ttf", "times.ttf"]


def ours(file: str, size: int, text: str, *more: str) -> list:
    """Что нарисовало ядро: по записи на знак."""
    out = WORK / "glyphs.bin"
    probe("glyphs", str(FONTS / file), str(size), text, str(out), *more)
    data, at, rows = out.read_bytes(), 0, []
    while at < len(data):
        code, glyph, advance, kern, left, top, width, height = struct.unpack_from("<IHHhhhhh", data, at)
        at += 18
        if width < 0:
            rows.append((chr(code), glyph, advance, kern, None))
            continue
        alpha = np.frombuffer(data, np.uint8, width * height, at).reshape(height, width)
        at += width * height
        rows.append((chr(code), glyph, advance, kern, (left, top, alpha)))
    return rows


class FontTest(unittest.TestCase):
    def test_same_as_freetype(self) -> None:
        """Каждый знак: та же ширина шага и та же картинка, что у FreeType."""
        size = 640
        for file in FILES:
            font = ImageFont.truetype(str(FONTS / file), size, layout_engine=ImageFont.Layout.BASIC)
            units = int(probe("face", str(FONTS / file)).split("units ")[1].split()[0])
            text = "".join(sign for sign in TEXT if sign not in "йёçÅéñ") if file == "times.ttf" else TEXT
            for sign, glyph, advance, _, picture in ours(file, size, text):
                with self.subTest(font=file, sign=sign):
                    self.assertGreater(glyph, 0, "знака нет в шрифте")
                    self.assertAlmostEqual(advance * size / units, font.getlength(sign), delta=1.0)
                    left, top, alpha = picture
                    x0, y0, x1, y1 = font.getbbox(sign, anchor="ls")
                    mask = font.getmask(sign)
                    theirs = np.asarray(mask, np.uint8).reshape(mask.size[1], mask.size[0])
                    # Обе картинки — на общий лист: у каждой свой сдвиг от пера и базовой линии.
                    ax, ay, bx, by = min(left, x0), min(-top, y0), max(left + alpha.shape[1], x1), max(-top + alpha.shape[0], y1)
                    sheet = np.zeros((2, by - ay, bx - ax), np.float32)
                    sheet[0, -top - ay:-top - ay + alpha.shape[0], left - ax:left - ax + alpha.shape[1]] = alpha
                    sheet[1, y0 - ay:y0 - ay + theirs.shape[0], x0 - ax:x0 - ax + theirs.shape[1]] = theirs
                    ink = sheet.sum(axis=(1, 2))
                    self.assertAlmostEqual(ink[0] / ink[1], 1.0, delta=0.03, msg="площадь буквы")
                    # Мелкие части (точки над «ё», тильду) подгонка FreeType сдвигает на целую точку. Чтобы такой сдвиг не
                    # считался другой формой, обе картинки сначала размываются квадратом 5×5.
                    soft = sum(np.roll(sheet_padded, (dy, dx), axis=(1, 2)) for sheet_padded in [np.pad(sheet, ((0, 0), (2, 2), (2, 2)))]
                               for dy in range(-2, 3) for dx in range(-2, 3)) / 25
                    self.assertLess(np.abs(soft[0] - soft[1]).sum() / np.maximum(soft[0], soft[1]).sum(), 0.04, "форма буквы")

    def test_pairs(self) -> None:
        """Кернинг: пары, у которых расстояние меньше обычного."""
        rows = ours("LiberationSans-Regular.ttf", 20, "AVToAA")
        self.assertLess(rows[1][3], -100)        # «AV» сдвигаются
        self.assertLess(rows[3][3], -100)        # «To»
        self.assertEqual(rows[5][3], 0)          # «AA» — нет

    def test_missing_sign(self) -> None:
        """Знака нет в шрифте — глиф 0, «пустой квадратик», и он рисуется."""
        sign, glyph, advance, _, picture = ours("LiberationSans-Regular.ttf", 40, "\u4e2d")[0]
        self.assertEqual(glyph, 0)
        self.assertGreater(advance, 0)
        self.assertGreater(picture[2].sum(), 0)

    def test_space_is_empty(self) -> None:
        _, glyph, advance, _, picture = ours("LiberationSans-Regular.ttf", 40, " ")[0]
        self.assertGreater(glyph, 0)
        self.assertGreater(advance, 0)
        self.assertEqual(picture[2].size, 0)

    def test_made_styles(self) -> None:
        """Наклон и утолщение для шрифтов без своих файлов курсива и жирного: буква становится шире и темнее."""
        plain = ours("LiberationSans-Regular.ttf", 40, "H")[0][4][2]
        slant = ours("LiberationSans-Regular.ttf", 40, "H", "slant")[0][4][2]
        bold = ours("LiberationSans-Regular.ttf", 40, "H", "bold", "1.5")[0][4][2]
        self.assertGreater(slant.shape[1], plain.shape[1] + 3)
        self.assertEqual(slant.shape[0], plain.shape[0])
        self.assertAlmostEqual(float(slant.sum()) / float(plain.sum()), 1.0, delta=0.02)
        self.assertEqual(bold.shape[1], plain.shape[1] + 2)
        self.assertGreater(float(bold.sum()), float(plain.sum()) * 1.2)


if __name__ == "__main__":
    unittest.main()
