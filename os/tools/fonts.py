#!/usr/bin/env python3
"""Шрифты экрана ОС: modules/screen/src/fonts.rs.

    python tools/fonts.py [папка со шрифтами]

Знаки двух шрифтов Liberation (лицензия SIL OFL 1.1) рисуются со сглаживанием в один атлас: Mono — для консоли, Sans разных кеглей —
для заголовков и надписей. Букв хватает на все языки с латиницей и кириллицей; в списке они стоят по порядку кодов, поэтому
служба находит букву делением пополам. Атлас — байт прозрачности на точку; к нему таблица ускорителя: где знак в атласе, его размер, сдвиг от
пера и на сколько перо идёт дальше (1/256 точки). Служба screen при запуске выгружает то и другое в память Tang.

У Mono ширина всех знаков одна и целая: строки консоли стоят ровными столбцами. Нужен Pillow; на диск C: ничего не пишется.
"""
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

HERE = Path(__file__).resolve().parent
OUT = HERE.parent / "modules" / "screen" / "src"
FAKE = HERE.parent / "tests" / "tang" / "fake" / "tangfake"  # модель Tang для проверок на плате: ей нужны только сами буквы
WIDTH = 1024                                                # точек в строке атласа
CHARS = sorted({*map(chr, range(0x20, 0x7F)), *map(chr, range(0xC0, 0x180)), *map(chr, range(0x400, 0x460)), *"ҐґȘșȚț¡¿ªº«»‹›‘’‚“”„—–…·•×°±≤≥№€£§©←↑→↓"})
#        имя      файл                          кегль  ширина знака (0 — своя у каждого), высота строки
FONTS = [("mono", "LiberationMono-Regular.ttf", 18, 11, 21),      # порядок — номера SCREEN_MONO, SCREEN_SANS… из abi/screen.h
         ("sans18", "LiberationSans-Regular.ttf", 18, 0, 22),
         ("sans14", "LiberationSans-Regular.ttf", 14, 0, 18),
         ("sans16", "LiberationSans-Regular.ttf", 16, 0, 20),
         ("sans24", "LiberationSans-Regular.ttf", 24, 0, 30)]


def glyphs(file: Path, size: int, width: int):
    font = ImageFont.truetype(str(file), size)
    missing = bytes(font.getmask("\uFFFF"))
    out = []
    for char in CHARS:
        if char != " " and bytes(font.getmask(char)) == missing:
            raise SystemExit(f"в {file.name} нет знака {char!r}")
        x0, y0, x1, y1 = font.getbbox(char, anchor="ls")
        advance = width * 256 if width else round(font.getlength(char) * 256)
        if x1 <= x0 or y1 <= y0:
            out.append((None, 0, 0, advance))
            continue
        image = Image.new("L", (x1 - x0, y1 - y0), 0)
        ImageDraw.Draw(image).text((-x0, -y0), char, font=font, fill=255, anchor="ls")
        out.append((image, x0, -y0, advance))
    return out, font.getmetrics()


def main() -> None:
    folder = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(r"C:\Windows\Fonts")
    made = [glyphs(folder / file, size, width) for _, file, size, width, _ in FONTS]
    x = y = shelf = 0                                       # полки: слева направо, строка кончилась — новая полка
    places = []
    for images, _ in made:
        place = []
        for image, *_ in images:
            if image is None:
                place.append((0, 0))
                continue
            if x + image.width > WIDTH:
                x, y, shelf = 0, y + shelf + 1, 0
            place.append((x, y))
            x, shelf = x + image.width + 1, max(shelf, image.height)
        places.append(place)
    height = (y + shelf + 8) // 8 * 8
    atlas = Image.new("L", (WIDTH, height), 0)
    for (images, _), place in zip(made, places):
        for (image, *_), at in zip(images, place):
            if image is not None:
                atlas.paste(image, at)

    def words(name: str, about: str, values, kind: str = "u32") -> str:
        values = [f"0x{v & 0xFFFFFFFF:x}" for v in values]
        rows = "".join("    " + ", ".join(values[i:i + 12]) + ",\n" for i in range(0, len(values), 12))
        return f"/// {about}\npub static {name}: [{kind}; {len(values)}] = [\n{rows}];\n"

    note = "Создано tools/fonts.py — не править руками. Шрифты Liberation Mono и Liberation Sans, лицензия SIL OFL 1.1."
    raw = atlas.tobytes()
    out = [f"//! {note}\n\n",
           "/// Шрифт. У каждого знака в таблице четыре слова: место в атласе, размер, сдвиг от пера, на сколько перо идёт дальше.\n"
           "pub struct Font {\n    pub line: i32,\n    /// От верха строки до базовой линии.\n    pub ascent: i32,\n    /// Ширина знака; 0 — у каждого своя.\n    pub glyph: i32,\n"
           "    pub table: &'static [[u32; 4]; CHARS.len()],\n}\n",
           f"pub const ATLAS_SIZE: (i32, i32) = ({WIDTH}, {height});\n",
           words("CHARS", "Какие буквы есть: коды Unicode по порядку.", map(ord, CHARS)),
           words("ATLAS", "Непрозрачность точек, по четыре в слове, левая — младшая.", (int.from_bytes(raw[i:i + 4], "little") for i in range(0, len(raw), 4)))]
    fonts = []
    for (name, _, _, width, line), (images, (ascent, _)), place in zip(FONTS, made, places):
        rows = []
        for (image, bx, by, advance), (ax, ay) in zip(images, place):
            w, h = (0, 0) if image is None else image.size
            rows.append("[" + ", ".join(f"0x{v:x}" for v in (ay << 16 | ax, h << 16 | w, (by & 0xFFFF) << 16 | bx & 0xFFFF, advance)) + "]")
        out.append(f"static {name.upper()}: [[u32; 4]; CHARS.len()] = [\n" + "".join("    " + ", ".join(rows[i:i + 4]) + ",\n" for i in range(0, len(rows), 4)) + "];\n")
        fonts.append(f"    Font {{ line: {line}, ascent: {ascent}, glyph: {width}, table: &{name.upper()} }},\n")
    out.append(f"/// По номерам `SCREEN_MONO`, `SCREEN_SANS`…\npub static FONTS: [Font; {len(fonts)}] = [\n{''.join(fonts)}];\n")
    (OUT / "fonts.rs").write_text("".join(out), encoding="utf-8", newline="\n")
    codes = [f"0x{ord(c):x}" for c in CHARS]
    (FAKE / "letters.h").write_text(f"/* {note} Какие буквы у экрана ОС, по порядку номеров. */\n#pragma once\n#include <stdint.h>\nstatic const uint16_t letters[{len(codes)}] = {{\n"
                                    + "".join("  " + ", ".join(codes[i:i + 16]) + ",\n" for i in range(0, len(codes), 16)) + "};\n", encoding="utf-8", newline="\n")
    print(f"знаков {len(CHARS)}, атлас {WIDTH}×{height}")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    main()
