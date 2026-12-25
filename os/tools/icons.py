#!/usr/bin/env python3
"""Значки и указатели: modules/screen/src/shapes.rs и sdk/rust/src/icons.rs.

    python tools/icons.py

Рисовал их Codex: для коммандера — ../design/commander/cmd_icons.c, для ОС — ../design/export/os_icons.c. Здесь контуры только переводятся в шаги SCREEN_PATH
(abi/screen.h). Координаты — в 1/64 клетки сетки 24×24; рисующий умножает их на нужный размер.
"""
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
OS = HERE.parent
SETS = (OS.parent / "design/commander/cmd_icons.c", OS.parent / "design/export/os_icons.c")
SCALE = 64
POINTERS = ("pointer", "hand", "busy")                      # их рисует сама служба screen
PAIRS = {"MOVE": 1, "LINE": 1, "QUAD": 2, "CUBIC": 3}


def load() -> dict:
    """Имя значка → части: (числа контура, пустое ли обведённое дважды, цвет тёмной темы, светлой, можно ли перекрасить)."""
    icons = {}
    for source in SETS:
        found = read(source.read_text(encoding="utf-8"))
        assert not icons.keys() & found.keys(), icons.keys() & found.keys()
        icons |= found
    for name, source, axis in (("left", "right", 0), ("up", "down", 1)):    # стрелки в другую сторону — те же, отражённые
        icons[name] = [(mirror(numbers, axis), *rest) for numbers, *rest in icons[source]]
    return icons


def read(text: str) -> dict:
    paths = {}
    for name, body in re.findall(r"cmd_icon_cmd_t (\w+)\[\] = \{\n(.*?)\n\};", text, re.S):
        numbers = []
        for line in body.splitlines():
            op, *rest = re.findall(r"CMD_PATH_(\w+)|(-?[\d.]+)f", line)
            if op[0] == "CLOSE":
                continue                                    # части и так замыкаются
            count = PAIRS[op[0]] * 2
            numbers.append(list(PAIRS).index(op[0]))
            numbers += [round(float(v) * SCALE) for _, v in rest[:count]]
        paths[name] = numbers
    icons = {}
    for name, body in re.findall(r"cmd_icon_part_t parts_(\w+)\[\] = \{\n(.*?)\n\};", text, re.S):
        icons[name] = [(paths[p], rule == "EVEN_ODD", int(dark, 16), int(light, 16), tint == "1")
                       for p, _, rule, tint, dark, light in re.findall(r"\{ (\w+), (\d+), CMD_FILL_(\w+), (\d), (0x\w+)u, (0x\w+)u \}", body)]
    grids = set(re.findall(r"\{ parts_\w+, \d+, (\d+) \}", text))
    assert grids == {"24"} and icons, grids
    return icons


def mirror(numbers: list, axis: int) -> list:
    out, at = [], 0
    while at < len(numbers):
        op, *points = numbers[at:at + 1 + 2 * list(PAIRS.values())[numbers[at]]]
        out += [op, *(24 * SCALE - v if i % 2 == axis else v for i, v in enumerate(points))]
        at += 1 + len(points)
    return out


def rows(values) -> str:
    text = [str(v) for v in values]
    return "".join("  " + ", ".join(text[i:i + 24]) + ",\n" for i in range(0, len(text), 24))


def icon(name: str, parts: list) -> str:
    return f"pub static {name.upper()}: Icon = &[\n" + "".join(
        f"    Part {{ holes: {str(holes).lower()}, colors: [0x{dark:08X}, 0x{light:08X}], tint: {str(tint).lower()}, numbers: &[\n{rows(numbers)}    ] }},\n" for numbers, holes, dark, light, tint in parts) + "];\n"


def main() -> None:
    icons = load()
    note = "Создано tools/icons.py — не править руками. Контуры нарисовал Codex (Commander/ui_design и design)."
    out = [f"//! {note} Это указатели мыши, их рисует служба screen.\nuse os::icons::{{Icon, Part}};\n\n", *(icon(name, icons[name]) for name in POINTERS)]
    (OS / "modules/screen/src/shapes.rs").write_text("".join(out), encoding="utf-8", newline="\n")

    out = [f"//! {note}\n\n/// Часть значка: контур шагами `SCREEN_PATH` в 1/64 клетки сетки 24×24 и его цвет в тёмной и светлой теме.\n"
           "pub struct Part {\n    pub numbers: &'static [i16],\n    pub holes: bool,\n    pub colors: [u32; 2],\n    /// Цвет можно заменить: например, на выбранной строке.\n    pub tint: bool,\n}\npub type Icon = &'static [Part];\n\n"]
    for name, parts in icons.items():
        if name in POINTERS:
            continue
        out.append(icon(name, parts))
    names = "".join(f'        "{name}" => {name.upper()},\n' for name in icons if name not in POINTERS)
    out.append(f"\n/// Значок по имени маленькими буквами.\npub fn named(name: &str) -> Option<Icon> {{\n    Some(match name {{\n{names}        _ => return None,\n    }})\n}}\n")
    (OS / "sdk/rust/src/icons.rs").write_text("".join(out), encoding="utf-8", newline="\n")
    print(f"значков {len(icons)}, самый длинный контур — {max(len(p[0]) for parts in icons.values() for p in parts)} чисел")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    main()
