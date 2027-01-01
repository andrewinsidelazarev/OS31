"""Каталог шрифтов, которые «Тексты» умеют скачать: fonts.txt.

    python -B -X utf8 tools/catalog.py list      какие файлы лежат в хранилище Google Fonts (сами шрифты не качаются)
    python -B -X utf8 tools/catalog.py get       скачать выбранные на этот ПК — для проверки, около 21 МБ
    python -B -X utf8 tools/catalog.py make      проверить скачанное и записать fonts.txt

Скачанное лежит в target/catalog. В проект и на плату эти файлы не попадают: в каталоге только адреса, размеры
и суммы SHA-256. Пакеты Microsoft (.exe) никогда не запускаются — из них лишь достаются файлы шрифтов.

Как добавить шрифт: вписать его папку в FREE, выполнить три команды и увеличить VERSION. Годятся только цельные файлы .ttf,
по одному на начертание: переменные шрифты («всё в одном файле») и контуры PostScript ядро не читает.
"""
import hashlib
import json
import re
import struct
import sys
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

VERSION = 1
ROOT = Path(__file__).resolve().parents[1]
STORE = ROOT / "target/catalog"
FREE = """ofl/ptserif ofl/ptsans ofl/ptmono ofl/ptsansnarrow ofl/carlito ofl/caladea ofl/firasans ofl/firamono ofl/ibmplexserif ofl/ibmplexmono
ofl/oldstandardtt ofl/philosopher ofl/arsenal ofl/spectral ofl/lobster ofl/marckscript ofl/badscript ofl/neucha ofl/pressstart2p ofl/russoone
ofl/comicrelief ofl/poiretone ofl/didactgothic ofl/alice ufl/ubuntu ufl/ubuntumono""".split()
FOREIGN = {"arial32": "Arial", "times32": "Times New Roman", "courie32": "Courier New", "verdan32": "Verdana",
           "georgi32": "Georgia", "trebuc32": "Trebuchet MS", "comic32": "Comic Sans MS", "impact32": "Impact"}
OTHER_WEIGHTS = re.compile(r"(Black|ExtraBold|ExtraLight|Light|Medium|SemiBold|Thin|Text)")   # программе нужны четыре: обычный, жирный и их курсивы
HEAD = """# Шрифты, которые «Тексты» умеют скачать. Как это устроено — docs/FONTS.md. Файл пишет tools/catalog.py.
#
# version  номер каталога: каталог с карты (SYSTEM31/FONTS/catalog.txt) действует, если его номер больше
# base     начало адреса у строк file, в которых полного адреса нет
# font     гарнитура — точно так, как она названа внутри файлов
# owner    чей шрифт
# licence  свободная лицензия: OFL — SIL Open Font License 1.1, UFL — Ubuntu Font Licence 1.0
# ask      лицензия чужая: перед скачиванием человек должен с ней согласиться; дальше — где её прочитать
# file     файл TrueType: адрес, размер, SHA-256
# pack     архив CAB внутри программы .exe, шрифты — в нём: адрес, размер, SHA-256
#
# Все файлы скачаны и проверены: читаются ядром, лицензия записана в самом шрифте, кириллица есть во всех, кроме Caladea.
# Адреса указывают на неизменяемый снимок хранилища Google Fonts.
"""


def fetch(url: str) -> bytes:
    with urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": "OS31"}), timeout=60) as reply:
        return reply.read()


def listing() -> dict:
    return json.loads((STORE / "list.json").read_text(encoding="utf-8"))


def do_list() -> None:
    """Имена, размеры и git-SHA файлов — у нынешнего снимка хранилища."""
    commit = json.loads(fetch("https://api.github.com/repos/google/fonts/commits/main"))["sha"]

    def one(place: str) -> tuple:
        got = json.loads(fetch(f"https://api.github.com/repos/google/fonts/contents/{place}?ref={commit}"))
        return place, [(f["name"], f["size"], f["sha"]) for f in got if f["type"] == "file" and (f["name"].endswith(".ttf") or f["name"] in ("UFL.txt", "METADATA.pb"))]
    with ThreadPoolExecutor(8) as pool:
        found = dict(pool.map(one, FREE))
    STORE.mkdir(parents=True, exist_ok=True)
    (STORE / "list.json").write_text(json.dumps({"commit": commit, "found": found}, ensure_ascii=False, indent=1), encoding="utf-8")
    for place, files in found.items():
        fonts = [name for name, *_ in files if name.endswith(".ttf")]
        print(place, len(fonts), "ПЕРЕМЕННЫЙ — не годится" if any("[" in name for name in fonts) else "")


def do_get() -> None:
    data = listing()

    def free(job: tuple) -> tuple:
        place, name, size, sha = job
        to = STORE / "free" / place.split("/")[1] / name
        to.parent.mkdir(parents=True, exist_ok=True)
        if not to.is_file():
            to.write_bytes(fetch(f"https://raw.githubusercontent.com/google/fonts/{data['commit']}/{place}/{urllib.parse.quote(name)}"))
        body = to.read_bytes()
        return name, len(body) == size and hashlib.sha1(b"blob %d\0" % len(body) + body).hexdigest() == sha

    def foreign(name: str) -> None:
        to = STORE / "microsoft" / f"{name}.exe"
        to.parent.mkdir(parents=True, exist_ok=True)
        if not to.is_file():
            to.write_bytes(fetch(f"https://downloads.sourceforge.net/corefonts/{name}.exe"))
    jobs = [(place, *one) for place, files in data["found"].items() if place in FREE and isinstance(files, list) for one in files if not (one[0].endswith(".ttf") and OTHER_WEIGHTS.search(one[0]))]
    with ThreadPoolExecutor(6) as pool:
        done = list(pool.map(free, jobs))
        list(pool.map(foreign, FOREIGN))
    print(len(done), "файлов; не сошлись с хранилищем:", [name for name, good in done if not good] or "нет таких")


def names(font: bytes) -> dict:
    """Имена внутри файла TrueType: 1 — гарнитура, 13 — лицензия."""
    tables = {font[12 + 16 * i:16 + 16 * i]: struct.unpack(">II", font[20 + 16 * i:28 + 16 * i]) for i in range(struct.unpack(">H", font[4:6])[0])}
    assert b"glyf" in tables and b"fvar" not in tables, "нужен цельный файл с контурами TrueType"
    at, _ = tables[b"name"]
    count, strings = struct.unpack(">HH", font[at + 2:at + 6])
    got = {}
    for i in range(count):
        platform, _, language, kind, size, off = struct.unpack(">6H", font[at + 6 + 12 * i:at + 18 + 12 * i])
        if platform == 3 and language == 0x409:
            got[kind] = font[at + strings + off:at + strings + off + size].decode("utf-16-be")
    return got


def do_make() -> None:
    data, fonts = listing(), []
    for place in FREE:
        folder, files, family, inside = STORE / "free" / place.split("/")[1], [], "", {}
        for file in sorted(folder.glob("*.ttf"), key=lambda file: ("Italic" in file.name, "Bold" in file.name)):
            body = file.read_bytes()
            inside = names(body)
            family = inside[1]
            files.append(f"file {place}/{file.name} {len(body)} {hashlib.sha256(body).hexdigest()}")
        licence = place.split("/")[0].upper()
        # Лицензию читаем в самом шрифте, а не верим имени папки.
        if licence == "OFL":
            assert "Open Font License" in inside.get(13, ""), family
        else:
            assert "UBUNTU FONT LICENCE" in (folder / "UFL.txt").read_text(encoding="utf-8").upper(), family
        owner = re.search(r'^designer: "([^"]*)"', (folder / "METADATA.pb").read_text(encoding="utf-8"), re.M)[1]
        fonts.append((family, [f"owner {', '.join(one.strip() for one in owner.split(','))}", f"licence {licence}", *files]))
    for name, family in FOREIGN.items():
        body = (STORE / "microsoft" / f"{name}.exe").read_bytes()
        fonts.append((family, ["owner Microsoft", "ask corefonts.sourceforge.net/eula.htm", f"pack https://downloads.sourceforge.net/corefonts/{name}.exe {len(body)} {hashlib.sha256(body).hexdigest()}"]))
    fonts.sort(key=lambda one: one[0].lower())
    text = HEAD + f"version {VERSION}\nbase https://raw.githubusercontent.com/google/fonts/{data['commit']}/\n"
    text += "".join("\n" + "\n".join([f"font {family}", *rows]) + "\n" for family, rows in fonts)
    (ROOT / "fonts.txt").write_text(text, encoding="utf-8", newline="\n")
    print(len(fonts), "гарнитур")


{"list": do_list, "get": do_get, "make": do_make}.get(sys.argv[1] if len(sys.argv) > 1 else "", lambda: print(__doc__))()
