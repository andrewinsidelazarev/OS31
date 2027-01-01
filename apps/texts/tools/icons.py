"""Значки «Текстов»: design/export/office_icons.c → src/icons.rs.

    python tools/icons.py

Скрипт переводит контуры в шаги экрана ОС (SCREEN_PATH). Единица измерения равна 1/64 клетки сетки
24×24, как в значках самой ОС (OS31/os/tools/icons.py). Общие со всей ОС значки программа берёт из os::icons.
"""
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PAIRS = {"MOVE": 1, "LINE": 1, "QUAD": 2, "CUBIC": 3}


def main() -> None:
    text = (ROOT / "design/export/office_icons.c").read_text(encoding="utf-8")
    paths = {}
    for name, body in re.findall(r"cmd_icon_cmd_t (\w+)\[\] = \{\n(.*?)\n\};", text, re.S):
        numbers = []
        for line in body.splitlines():
            op = re.search(r"CMD_PATH_(\w+)", line)[1]
            if op == "CLOSE":
                continue                                    # части замыкаются сами
            values = [float(value) for value in re.findall(r"(-?[\d.]+)f", line)][:PAIRS[op] * 2]
            numbers += [list(PAIRS).index(op), *(round(value * 64) for value in values)]
        paths[name] = numbers
    out = ["//! Создано tools/icons.py — не править руками. Контуры нарисовал Codex (design/export/office_icons.c).\nuse os::icons::{Icon, Part};\n"]
    names = re.findall(r"cmd_icon_part_t parts_(\w+)\[\] = \{\n(.*?)\n\};", text, re.S)
    for name, body in names:
        out.append(f"\npub static {name.upper()}: Icon = &[\n")
        for path, rule, tint, dark, light in re.findall(r"\{ (\w+), \d+, CMD_FILL_(\w+), (\d), (0x\w+)u, (0x\w+)u \}", body):
            numbers = [str(value) for value in paths[path]]
            rows = "".join("  " + ", ".join(numbers[i:i + 24]) + ",\n" for i in range(0, len(numbers), 24))
            out.append(f"    Part {{ holes: {str(rule == 'EVEN_ODD').lower()}, colors: [0x{int(dark, 16):08X}, 0x{int(light, 16):08X}], tint: {str(tint == '1').lower()}, numbers: &[\n{rows}    ] }},\n")
        out.append("];\n")
    (ROOT / "src/icons.rs").write_text("".join(out), encoding="utf-8", newline="\n")
    print(f"значков {len(names)}, самый длинный контур — {max(map(len, paths.values()))} чисел")


main()
