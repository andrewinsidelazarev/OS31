"""Сверка с LibreOffice: читает ли она наши файлы так же, как мы.

    python tools/compare.py <папка> <файлы…>

LibreOffice открывает каждый файл и пересказывает его (`make_samples.py`), наш щуп пересказывает тот же файл сам
(`probe tell`). Печатаются только отличия. Соседние куски с одинаковым видом склеиваются: границы кусков у программ разные.
"""
import ast
import os
import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
OFFICE = Path(r"C:\Program Files\LibreOffice\program\python.exe")
PROBE = HERE.parent / "target/release/probe.exe"
SPACES = str.maketrans({"\u2028": "\n", "\u000b": "\n"})


def words(value: str) -> str:
    return value.translate(SPACES).replace("\u00ad", "")


def parse(text: str, his: bool) -> list:
    """Абзац — его свойства и куски [вид, текст]."""
    paras = []
    for line in text.split("\n"):
        if line.startswith("P "):
            props = dict(re.findall(r"(\w+)=('[^']*'|\"[^\"]*\"|\S+)", line)) | {"align": line.split()[1]}
            props.pop("named", None)
            props["label"] = ast.literal_eval(props["label"]) if his else props["label"].strip("'")
            paras.append((props, []))
        elif line == "ТАБЛИЦА":
            paras.append(("таблица", []))
        elif line.startswith("  картинка"):
            paras[-1][1].append([line.strip(), ""])
        elif line.startswith("  "):
            head, link, said = re.match(r"^  (.*? \[.*?\] \w+ \w+) ('.*?'|\".*?\") (.*)$", line, re.S).groups()
            said = ast.literal_eval(said) if his else said[1:-1]
            if link not in ("''", '""'):
                head = re.sub(r"\[.*?\] \w+", "ссылка", head)                           # цвет и черту ссылке каждая программа даёт свои
            view, parts = (head, link.strip("'\"")), paras[-1][1]
            if parts and parts[-1][0] == view:
                parts[-1][1] += words(said)
            elif said:
                parts.append([view, words(said)])
    return paras


def main() -> int:
    folder, files = Path(sys.argv[1]).resolve(), [Path(name).resolve() for name in sys.argv[2:]]
    env = {**os.environ, "PYTHONIOENCODING": "utf-8"}
    told = subprocess.run([str(OFFICE), str(HERE / "make_samples.py"), str(folder), *map(str, files)], env=env, capture_output=True, timeout=100)
    parts = re.split(r"^== (.*)\n", told.stdout.decode("utf-8").replace("\r\n", "\n"), flags=re.M)
    his = dict(zip(parts[1::2], parts[2::2]))
    bad = 0
    for file in files:
        ours = parse(subprocess.run([str(PROBE), "tell", str(file)], capture_output=True).stdout.decode("utf-8"), False)
        if file.name not in his:
            print(file.name, "LibreOffice не открыла:", told.stderr.decode("utf-8", "replace")[-400:])
            bad += 1
            continue
        other = parse(his[file.name], True)
        found = []
        if len(ours) != len(other):
            found.append(f"абзацев у нас {len(ours)}, у неё {len(other)}")
        for number, (a, b) in enumerate(zip(ours, other)):
            if isinstance(a[0], dict) and isinstance(b[0], dict):
                listed = a[0]["label"] or b[0]["label"]                                 # отступы пункта она держит у списка, а не у абзаца
                for name in a[0]:
                    if name == "page" and number == 0:
                        continue                                                        # первый абзац и так на новом листе
                    if name == "label" and not b[0][name] and not any(sign.isalnum() for sign in a[0][name]):
                        continue                                                        # маркер вместо номера она не называет
                    if a[0][name] != b[0].get(name) and not (listed and name in ("left", "first")) and not (name in ("left", "right", "first", "before", "after", "line") and abs(int(a[0][name]) - int(b[0][name])) <= 1):
                        found.append(f"абзац {number}: {name} у нас {a[0][name]}, у неё {b[0].get(name)}")
            if a[1] != b[1]:
                pair = next(((x, y) for x, y in zip(a[1], b[1]) if x != y), (a[1][-1:], b[1][-1:]))
                found.append(f"абзац {number}: у нас {str(pair[0])[:150]}, у неё {str(pair[1])[:150]}")
        print(file.name, "совпало" if not found else f"отличий {len(found)}")
        for line in found[:int(os.environ.get("SHOW", 8))]:
            print("   ", line)
        bad += bool(found)
    return bad


sys.exit(main())
