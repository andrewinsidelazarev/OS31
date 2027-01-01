"""Цвета браузера: src/skin.rs из design/look.json.

    python tools/skin.py [--check]

Цвета двух тем подобраны и проверены в `design` (см. design/DESIGN.md), там же лежит и их список. Чтобы не переписывать его в программу руками,
а потом не забывать поправить в обоих местах, программа получает готовый файл отсюда. `--check` ничего не пишет, а только говорит, свежий ли он.
"""
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "src/skin.rs"
SKIP = {"cursor", "cursor_link"}                       # указатель рисует ОС, он один на все программы
ALPHA = {"globe_rest": "REST", "globe_hover": "HOVER", "globe_open": "OPEN"}

look = json.loads((ROOT / "design/look.json").read_text(encoding="utf-8"))
names = [name for name in look["dark"] if name not in SKIP]
assert [name for name in look["light"] if name not in SKIP] == names


def value(one):
    return str(one).lower() if isinstance(one, bool) else "0x" + one[1:].upper()


def skin(theme):
    rows = "".join(f"    {name}: {value(look[theme][name])},\n" for name in names) + f"    paper: {value(look['pages'][theme]['background'])},\n"
    return f"static {theme.upper()}: Skin = Skin {{\n{rows}}};\n"


def variables(theme):
    return ";".join(f"--{name.replace('_', '-')}:{color.lower()}" for name, color in look["pages"][theme].items())


fields = "".join(f"    pub {name}: {'bool' if isinstance(look['dark'][name], bool) else 'u32'},\n" for name in names)
alphas = "".join(f"pub const {to}: u32 = {look['alpha'][name]};\n" for name, to in ALPHA.items())
text = f"""//! Цвета панели и своих страниц. Создано tools/skin.py из design/look.json — не править руками.
//!
//! Цвета тёмной и светлой тем описаны в design/DESIGN.md.

/// Цвета записаны так: 0xRRGGBB.
pub struct Skin {{
{fields}    /// Фон своих страниц: таким окно остаётся, пока не придёт первая страница.
    pub paper: u32,
}}
{skin("dark")}{skin("light")}pub fn skin(light: bool) -> &'static Skin {{
    if light {{ &LIGHT }} else {{ &DARK }}
}}
/// Непрозрачность глобуса: в покое, под указателем и рядом с кнопками.
{alphas}/// Цвета своих страниц: переменные CSS для обеих тем.
pub const PAGES: &str = ":root{{color-scheme:light dark;{variables("light")}}}\\
@media(prefers-color-scheme:dark){{:root{{{variables("dark")}}}}}";
"""
if "--check" in sys.argv:
    fresh = OUT.exists() and OUT.read_text(encoding="utf-8") == text
    print("skin.rs свежий" if fresh else "skin.rs устарел: запустите tools/skin.py")
    sys.exit(not fresh)
OUT.write_text(text, encoding="utf-8", newline="\n")
print("записано", OUT)
