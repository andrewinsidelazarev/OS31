"""Как выглядит экран ОС: команды настоящих служб screen, shell, files и console исполняет настоящее ядро ОС (Verilog) в симуляторе.

  python tests/screen/picture.py сцена [сцена…] [--set ключ=значение…] [--out папка]     → сцена.png в E:/zx/cache/tmp/s31os/screen
  python tests/screen/picture.py                                                          → какие есть сцены
  Вкладки «Настроек» — tab:sound; ниже по странице — tab:sound:300; плиты поверх окна — tab:time:city.

Нужны Verilator (переменная VERILATOR_ROOT_DIR — папка, где лежат bin и share) и MSVC.
"""
import argparse
import hashlib
import io
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "host"), str(HERE.parent / "terminal"), str(HERE.parent / "shell")]
os.environ["TMP"] = os.environ["TEMP"] = r"E:\zx\cache\tmp"

import host                                                                             # noqa: E402
from host import ABI                                                                    # noqa: E402
from PIL import Image                                                                   # noqa: E402
from tang import save                                                                   # noqa: E402
from disks import RealDisks                                                             # noqa: E402
from fakes_preferences import Audio, Bluetooth, Weather                                 # noqa: E402
from fakes_shell import app                                                             # noqa: E402
from test_shell import Desk                                                             # noqa: E402
from prefs import Prefs, TABS                                                            # noqa: E402

CORE = host.OS_ROOT.parent / "tang"
TOOLS = Path(os.environ.get("VERILATOR_ROOT_DIR", r"E:\zx\tools\rtl\ucrt64"))


def build(out: Path) -> Path:
    """Ядро — в программу: Verilator переводит Verilog в C++, а его собирает MSVC. Не менялось — берётся готовая."""
    sources = [CORE / "rtl" / f"os_{n}.sv" for n in ("cmdq", "gpu", "fast", "draw", "sdf", "path", "paint")] + [CORE / "tb" / "tb_demo.sv"]
    digest = hashlib.sha256(b"".join(s.read_bytes() for s in [*sources, CORE / "tb" / "sdram_bridge_model.svh"])).hexdigest()[:16]
    work = out / f"core_{digest}"
    program = work / "core.exe"
    if program.is_file():
        return program
    work.mkdir(exist_ok=True)
    root = TOOLS / "share" / "verilator"
    env = dict(os.environ, VERILATOR_ROOT=str(root), PATH=f"{TOOLS / 'bin'};{os.environ['PATH']}")
    subprocess.run([TOOLS / "bin" / "verilator_bin.exe", "--cc", "--main", "--timing", "--timescale", "1ns/1ps", "-Wno-fatal", "-Wno-lint", "-Wno-style", "-O3", f"-I{CORE / 'tb'}", "--top-module", "tb_demo",
                    "--Mdir", "obj", *sources], cwd=work, env=env, check=True)
    code = [*(work / "obj").glob("*.cpp"), *(root / "include" / n for n in ("verilated.cpp", "verilated_timing.cpp", "verilated_threads.cpp"))]
    (work / "cl.rsp").write_text("/nologo /O2 /EHsc /std:c++20 /Zc:__cplusplus /bigobj /MP8 /w /DVL_IGNORE_UNKNOWN_ARCH /DVERILATOR=1 /DVM_COVERAGE=0 /DVM_SC=0 /DVM_TRACE=0 /DVL_TIME_CONTEXT "
                                 f'/I "{root / "include"}" /I "{root / "include" / "vltstd"}" /I obj ' + " ".join(f'"{c}"' for c in code) + " /Fecore.exe\n", encoding="utf-8")
    script = work / "build.bat"
    script.write_text(f'@call "{host.short(host.find_vcvars())}" >nul 2>nul\n@cl @cl.rsp\n', encoding="ascii")
    done = subprocess.run(["cmd.exe", "/c", script], cwd=work, capture_output=True)
    if done.returncode:
        raise SystemExit(done.stdout.decode("cp866", "replace")[-4000:])
    return program


FRAME = 460800                                                                          # слов в кадре; кадров два, за ними — рисунки указателя
POINTER = 48                                                                            # сторона рисунка указателя; виден его угол такого размера, какой выбран


def picture(tang, out: Path, name: str) -> Path:
    """Отдать настоящему ядру всё, что получил Tang, и сохранить показанный кадр вместе с указателем мыши."""
    program = build(out)
    work = out / name
    work.mkdir(exist_ok=True)
    # Стол живёт и пока ядро рисует: за эти секунды он сменит кадр, и показан будет другой из двух — в сохранённых командах там прежняя
    # картинка. Поэтому команды и всё, что говорит, как их показать, берутся разом.
    with tang.lock:
        save(tang, work / "demo_cmd.hex")
        count, base, mode, pointer, size = len(tang.words), tang.flipped.base, tang.mode, tang.arrow, tang.arrow_size
    for table in (CORE / "rtl").glob("*.hex"):
        shutil.copy(table, work)
    start = time.monotonic()
    assert count <= 1 << 21, f"команд больше, чем принимает стенд ядра: {count}"
    (work / "demo_mem.hex").unlink(missing_ok=True)                                      # чтобы вместо новой картинки не вышла прошлая
    # При прокрутке источник развёртки может лежать за двумя кадровыми
    # буферами. Сохраняем видимый кадр целиком, включая смещение в ленте.
    words_needed = max(2 * FRAME + 3 * POINTER * POINTER, base + FRAME)
    run = subprocess.run([program, "+dir=.", f"+n={count}", f"+dump={words_needed}"], cwd=work, capture_output=True, text=True, encoding="utf-8", errors="replace")
    words = [int(w, 16) for w in (work / "demo_mem.hex").read_text().split() if not w.startswith("//")]
    frame = words[base:base + FRAME]
    pixels = bytearray()
    for word in frame:
        for p in (word & 0xFFFF, word >> 16):
            pixels += bytes(((p >> 11) * 255 // 31, (p >> 5 & 63) * 255 // 63, (p & 31) * 255 // 31))
    image = Image.frombytes("RGB", (1280, 720), bytes(pixels))
    if pointer:
        x, y, shape = pointer
        at = 2 * FRAME + shape * POINTER * POINTER
        arrow = b"".join(bytes((w >> 16 & 255, w >> 8 & 255, w & 255, w >> 24)) for w in words[at:at + POINTER * POINTER])
        arrow = Image.frombytes("RGBA", (POINTER, POINTER), arrow)
        arrow = arrow.crop((0, 0, *size))
        image.paste(arrow, (x, y), arrow)
    width, height = {0: (1280, 720), 1: (1216, 684)}.get(mode >> 1 & 3, (1152, 648))
    seen = Image.new("RGB", image.size)                                                 # 95 и 90 % ядро выводит посередине, вокруг — чёрные поля
    seen.paste(image.crop((0, 0, width, height)), ((1280 - width) // 2, (720 - height) // 2))
    image = seen
    image.save(out / f"{name}.png")
    print(out / f"{name}.png", f"— {count} слов, {time.monotonic() - start:.0f} с", run.stderr[-500:])
    return out / f"{name}.png"


# ---- Сцены ----

DISKS = {"sys": {}, "evo": {"APPS": {"Шахматы.app": app("games"), "Радио.app": app("media")}, "GAMES": {}, "MUSIC": {}, "Письмо.txt": b"x", "Море.jpg": b"x", "Rtype.spg": b"x", "Песня.mp3": b"x", "Buratino.trd": b"x", "Архив.zip": b"x"}}


def photo() -> bytes:
    """Обои для пробы: закат. Светлое и тёмное рядом — видно, читаются ли на них подписи значков."""
    sky = Image.new("RGB", (1, 1080))
    for y in range(1080):
        part = min(y / 700, 1) if y < 700 else 1 - (y - 700) / 380
        sky.putpixel((0, y), tuple(int(a + (b - a) * part) for a, b in zip((24, 40, 96), (250, 190, 120))))
    out = io.BytesIO()
    sky.resize((1920, 1080)).save(out, "JPEG", quality=92)
    return out.getvalue()


def wall(d) -> None:
    end = time.monotonic() + 60
    while not (d.tang.color(640, 300) or (0,))[0] > 100:                                # закат лёг на стол
        assert time.monotonic() < end, d.tang.lines()
        time.sleep(0.1)


def wallsettings(d) -> None:
    wall(d)
    choices(d)


def start(d) -> None:
    d.keyboard.press("win")
    d.see("Консоль", "Шахматы")


def opened(d) -> None:
    """«Пуск», страница «Открытые»: три окна, одно свёрнуто (его свернули из меню его кнопки на панели)."""
    d.windows = host.Client("program", host.PROGRAM)                                    # окна живут, пока жива программа
    screen = d.windows.open("screen")
    for title in ("Письмо", "Отчёт за год", "Шахматы"):
        d.windows.call(screen, host.ABI["SCREEN_OPEN"], 400, 200, data=title.encode())
    d.see("Шахматы")
    d.tang.settle()
    d.hand.click(*[place for place in d.places("Письмо") if place[1] > 670][0], button=2)   # кнопка окна на панели
    d.click("Свернуть")
    d.keyboard.press("win")
    d.click("Открытые 3")
    d.see("свёрнуто")


def ownnames(d) -> None:
    """Диски Evo, загруженной с Nemo Master: у каждого своё имя и значок."""
    d.see("Slave", "Карта Evo 2")


def choices(d) -> None:
    start(d)
    d.click("Настройки")
    d.see("Время и погода")


def find(d) -> None:
    d.keyboard.press("win")
    d.keyboard.type("мыш")
    d.see("Скорость двойного щелчка")
    d.keyboard.press("down")


def volume(d) -> None:
    x, _ = d.at("24.12.2026")
    d.hand.click(x - 40, 694)
    d.see("Без звука")


def language(d) -> None:
    d.click("EN", button=2)
    d.see("Язык ввода")


def menu(d) -> None:
    d.click("Карта Evo", button=2)
    d.see("Сделать рабочим столом")


def wifi(d) -> None:
    x, _ = d.at("24.12.2026")
    d.hand.click(x - 84, 694)
    d.see("Сосед")


def network(d) -> None:
    d.settings.put("smb.user", "anna")
    d.settings.put("smb.password", "secret")
    d.shares["smb"].guests = 1
    d.wifi.current = "Дом"
    wifi(d)
    d.see("192.168.1.118")


def share(d) -> None:
    wifi(d)
    x, y = d.at("Папки Windows")
    d.hand.click(x + 300, y + 14)
    d.see("Придумайте")
    d.keyboard.type("anna")


def calendar(d) -> None:
    d.click("24.12.2026")
    d.see("Декабрь 2026")


def weather(d) -> None:
    """Плита прогноза: её открывает нажатие на виджет погоды."""
    d.weather.tell()
    d.see("+3°")
    d.hand.click(*d.at("+3°"))
    d.see("Сегодня", "Прогноз")
    d.hand.to(250, 430)                                                                 # указатель — в сторону: он не часть картинки


def noplace(d) -> None:
    """Места ещё не выбирали: виджет — тусклый значок, плита предлагает выбрать."""
    d.see("Погода")                                                                   # у виджета — значок места и слово «Погода»
    d.hand.click(*d.at("Погода"))
    d.see("Место не выбрано")
    d.hand.to(300, 300)


def consent(d) -> None:
    d.programs.asks = "net audio"
    start(d)
    d.click("Радио")
    d.see("Просит разрешить:")


def launch(d, path: str = "/evo/NEW/Змейка.app") -> None:
    """Запустить приложение, как двойным нажатием в «Файлах»."""
    client = host.Client("program", host.PROGRAM, "programs")
    client.call(client.open("shell"), ABI["SHELL_OPEN"], data=path.encode())
    client.stop()


def firstlaunch(d) -> None:
    d.programs.asks = "net files.write"
    launch(d)
    d.see("запускается в первый раз")
    d.hand.to(*d.at("Инструменты"))


def game(d, name: str = "Elite.spg") -> None:
    """Первый запуск игры Evo."""
    launch(d, "/evo/GAMES/" + name)
    d.see("RESET")


def floppy(d) -> None:
    game(d, "Dizzy 7 - Crystal Kingdom.scl")


def tune(d) -> None:
    """Параметры дискеты из меню «Пуска»."""
    d.keyboard.press("win")
    d.click("Saboteur", button=2)
    d.click("Параметры запуска…")
    d.see("Запомнить")


def loading(d) -> None:
    """Игра грузится."""
    d.keyboard.press("win")
    d.evorun.hold, d.evorun.state = True, (416, 640)
    d.click("Saboteur")
    d.see("Загружается")
    time.sleep(0.6)


def newgroup(d) -> None:
    launch(d)
    d.click("Новая группа…")
    d.see("Имя группы")
    d.keyboard.type("Вечерние")


def groups(d) -> None:
    d.keyboard.press("win")
    d.see("Последние", "Наши гонки", "Лабиринт")


def groupsdown(d) -> None:
    groups(d)
    d.click("Наши гонки")
    d.hand.to(640, 400)
    for _ in range(3):
        d.keyboard.move(wheel=-9)
    d.see("Калейдоскоп", hidden=["Последние"])


def shortcut(d) -> None:
    groups(d)
    d.click("Тетрис", button=2)
    d.see("Перенести в группу…")


def pinned(d) -> None:
    d.see("Карта Evo")
    d.tang.settle()
    d.hand.click(166, 694)
    d.see("Шахматы")


def lost(d) -> None:
    launch(d, "/evo/GAMES/Арканоид.app")
    d.see("здесь больше нет")


def nodisk(d) -> None:
    launch(d, "/usb1/Лабиринт.app")
    d.see("Вставьте диск")


def hunt(d) -> None:
    lost(d)
    d.click("Найти на дисках")
    d.see("Вот что нашлось")


def shelved(*links) -> dict:
    """Настройки, в которых эти программы уже запускали: путь, группа, тема."""
    row = lambda path, group, theme: "\n".join((path, group, hashlib.sha256(f"{theme}|{path.rsplit('/', 1)[1][:-4]}|{0x10000}".encode()).hexdigest(), path.rsplit("/", 1)[1][:-4], theme))     # noqa: E731
    return {f"shell_app_{n}": row(*link) for n, link in enumerate(links, 1)}


PROGRAMS = {"Тетрис": "games", "Шахматы": "games", "Лестница": "games", "Радио": "media", "Галерея": "pictures", "Блокнот": "documents", "Часы мира": "tools", "Погода": "internet", "Калейдоскоп": "demo"}
LINKS = shelved(("/evo/GAMES/Болид.app", "=Наши гонки", "games"), ("/evo/GAMES/Арканоид.app", "games", "games"), ("/usb1/Лабиринт.app", "=Наши гонки", "games")) | {
    "shell_last": "/evo/GAMES/Болид.app\n/evo/APPS/Радио.app\n/evo/APPS/Тетрис.app"}
SHELF = {"sys": {}, "evo": {"APPS": {f"{name}.app": app(theme) for name, theme in PROGRAMS.items()}, "GAMES": {"Болид.app": app("games")},
                            "NEW": {"Змейка.app": app("games"), "Арканоид.app": app("games", version=0x10200)}, "OLD": {"Арканоид.app": app("games", version=0x10001)}}}


def console(d) -> None:
    start(d)
    d.click("Консоль")
    d.see("OS31")


def files(d) -> None:
    client = host.Client("program", host.PROGRAM)
    client.call(client.open("app.files"), host.ABI["APP_OPEN"], data=b"/evo")
    client.stop()
    d.see("GAMES", "свободно")
    d.keyboard.press("down")


def commander(d) -> None:
    files(d)
    d.keyboard.press("\t")
    d.keyboard.press("end")
    d.keyboard.press("\r")
    d.see("F5")
    d.keyboard.press("\t")
    for _ in range(3):
        d.keyboard.press(" ")
    d.see("отмечено: 3")


def remove(d) -> None:
    files(d)
    d.keyboard.press("delete")
    d.see("Удалить?")


def copying(d) -> None:
    """Файл копируется: диск медленный, поэтому окно с полоской, процентами и объёмом успевает попасть на картинку."""
    files(d)
    d.keyboard.type("фил")                                                              # первые буквы имени — курсор на «Фильм.mpg»
    d.see("фил…")
    d.keyboard.press("c", host.ABI["INPUT_CTRL"])
    d.see("Ctrl+V")
    d.keyboard.type("mus")
    d.see("mus…")
    d.keyboard.press("\r")
    d.see("Здесь пусто")
    d.disks.disks["evo"][0].set(delay_ms=2)
    d.keyboard.press("v", host.ABI["INPUT_CTRL"])
    d.see("Копировать?")                                                               # сначала вопрос «Да / Нет»
    d.keyboard.press("\r")
    d.see("Копирую", "5 % ·", "из 7,7 МБ")                                               # часть файла уже там
    d.disks.disks["evo"][0].set(delay_ms=200)                                           # и картинка успеет сняться


def ask(d) -> None:
    """Вопрос перед копированием в другую панель: что и куда."""
    commander(d)
    d.keyboard.press("f5")
    d.see("Копировать?", "Куда:")


def marks(d) -> None:
    """Вложенное меню «Отметить…»."""
    files(d)
    d.click("MUSIC", button=2)
    d.click("Отметить…")
    d.see("Снять отметки")


def filemenu(d) -> None:
    files(d)
    d.click("MUSIC", button=2)
    d.see("Переименовать")


GAMES = {"sys": {}, "evo": {"GAMES": {"Elite.spg": b"elite", "Dizzy 7 - Crystal Kingdom.scl": b"dizzy", "Saboteur.trd": b"saboteur"}}}
GAMELINK = {"shell_app_1": "/evo/GAMES/Saboteur.trd\ngames\n" + "00" * 32 + "\n\ngames\n01000100"}
SCENES = {"desk": ({}, None), "folder": ({"shell_folder": "/evo"}, None), "start": ({}, start), "opened": ({}, opened), "settings": ({}, choices), "menu": ({}, menu), "find": ({}, find), "volume": ({}, volume), "language": ({}, language), "small": ({"shell_garden": "macos"}, None), "free": ({"shell_garden": "free"}, None), "wifi": ({}, wifi), "network": ({}, network), "share": ({}, share),
          "calendar": ({}, calendar), "consent": ({}, consent), "console": ({}, console), "files": ({}, files), "commander": ({"explorer_two": "yes"}, commander), "remove": ({}, remove), "filemenu": ({}, filemenu), "ask": ({"explorer_two": "yes"}, ask), "marks": ({}, marks), "copying": ({}, copying, DISKS | {"evo": DISKS["evo"] | {"Фильм.mpg": b"m" * 8_000_000}}), "first": ({"shell_language": ""}, None),
          "firstlaunch": ({}, firstlaunch, SHELF), "game": ({}, game, GAMES), "floppy": ({}, floppy, GAMES), "tune": (GAMELINK, tune, GAMES), "loading": (GAMELINK, loading, GAMES), "newgroup": ({}, newgroup, SHELF), "groups": (LINKS, groups, SHELF), "groupsdown": (LINKS, groupsdown, SHELF),
          "shortcut": (LINKS, shortcut, SHELF), "pinned": (LINKS | {"shell_pins": "games\n=Наши гонки"}, pinned, SHELF), "lost": (LINKS, lost, SHELF), "nodisk": (LINKS, nodisk, SHELF), "hunt": (LINKS, hunt, SHELF),
          "ownnames": ({}, ownnames, {name: {} for name in ("evo", "evo_p2", "evo_sd1", "evo_sd2", "evo_nemo2", "usb1")}),
          "weather": ({"weather_place": "Тренто"}, weather), "weatherfree": ({"weather_place": "Тренто", "shell_garden": "free"}, weather),
          "weathersmall": ({"weather_place": "Тренто", "shell_garden": "macos"}, weather), "weathernone": ({}, noplace),
          "weatherwall": ({"weather_place": "Тренто", "shell_garden": "free", "shell_wallpaper": "/evo/Закат.jpg"}, None),
          "wall": ({"shell_wallpaper": "/evo/Закат.jpg", "shell_folder": "/evo"}, wall), "wallsettings": ({"shell_wallpaper": "/evo/Закат.jpg"}, wallsettings)}


def plate(d, what: str) -> None:
    """Открыть плиту поверх вкладки: чем на ней занят человек."""
    if what == "city":
        d.click("Выбрать")
        d.see("Tokyo")
        d.keyboard.type("ro")
        d.see("Rome", hidden=["Tokyo"])
    elif what == "languages":
        d.click("Добавить язык")
        d.see("Українська")
    elif what == "keep":
        d.click("50 Гц")
        d.see("Вернётся само через")
    elif what == "join":
        d.press("Сосед", "Подключиться")
        d.see("Пароль")
        d.keyboard.type("secret")
    elif what == "forget":
        d.press("MX Master 3S", "Забыть")
        d.see("Отмена") if "Отмена" in " ".join(d.tang.lines()) else None
    elif what == "search":
        d.keyboard.type("громк")
        d.see("Найдено")
    elif what == "keys":
        d.click("Своё…")
        d.see("Отмена")
        for code in (ABI["INPUT_KEY_LEFT_CTRL"], ABI["INPUT_KEY_SPACE"]):
            d.input.tell(ABI["INPUT_EV_KEY"], 1, code | ABI["INPUT_PRESSED"] | ABI["INPUT_CTRL"], 0, 0)
    elif what == "focus":
        for _ in range(2):
            d.keyboard.press("\t")
    else:
        d.scroll(int(what))


def preferences(name: str, extra: dict, out: Path) -> None:
    _, tab, *more = name.split(":")
    host.build_all("preferences")
    host.forget()
    desk = Prefs(settings=extra)
    release = dict(row.split(" ", 1) for row in (host.OS_ROOT.parent / "Release/latest.txt").read_text(encoding="ascii").splitlines())
    desk.update.version, desk.update.build = release["version"], int(release["build"], 16)  # на картинке — последний выпуск и все его части
    host.set_modules(**{folder.parent.name: (2, 1) for folder in host.MODULES.glob("*/module.txt")})
    try:
        desk.show(tab)
        for what in more:
            plate(desk, what)
        if tab == "about":                                                              # версию и память службы сообщают не сразу
            desk.see(release["version"], "свободно")
        time.sleep(0.5)                                                                 # пришло всё, о чём вкладка спросила службы
        desk.tang.settle()
        assert not desk.tang.error, desk.tang.failure
        picture(desk.tang, out, "_".join([*name.split(":"), *extra.values()]).replace("/", ""))
    finally:
        desk.stop()


def main() -> None:
    args = argparse.ArgumentParser()
    args.add_argument("scenes", nargs="*")
    args.add_argument("--set", action="append", default=[])
    args.add_argument("--out", type=Path, default=Path(r"E:\zx\cache\tmp\s31os\screen"))
    asked = args.parse_args()
    if not asked.scenes:
        return print(*SCENES, *("tab:" + tab for tab in TABS))
    asked.out.mkdir(parents=True, exist_ok=True)
    host.build_all("screen", "shell", "terminal", "console", "lastlog", "explorer", "files", "formats")
    extra = dict(pair.replace(".", "_", 1).split("=", 1) for pair in asked.set)
    for name in asked.scenes:
        if name.startswith("tab:"):
            preferences(name, extra, asked.out)
            continue
        settings, steps, *own = SCENES[name]                                            # у некоторых сцен свои диски
        with_files = name in ("files", "commander", "remove", "filemenu", "ask", "marks", "copying", "wall", "wallsettings")
        disks = DISKS | {"evo": DISKS["evo"] | {"Закат.jpg": photo()}} if "wall" in name else own[0] if own else DISKS
        host.forget()
        sky = [Weather()] if name.startswith("weather") else []                          # виджет погоды есть, только когда есть её служба
        desk = Desk(settings={"explorer_system": None} | settings | extra, disks=disks, real=RealDisks if with_files else None, extra=("console", "terminal") if name == "console" else ("explorer",) if with_files else (),
                    more=(Audio(), Bluetooth(), *sky), boot=host.ABI["EVO_NEMO_MASTER"] if name == "ownnames" else host.ABI["EVO_SD"], pictures="wall" in name)
        if sky:
            desk.weather, sky[0].settings = sky[0], desk.settings
        try:
            desk.see("MUSIC" if "shell_folder" in settings else "Evo") if name != "first" else desk.see("Italiano")
            if steps:
                steps(desk)
            desk.tang.settle()
            assert not desk.tang.error, desk.tang.failure
            picture(desk.tang, asked.out, "_".join([name, *extra.values()]).replace("/", ""))
        finally:
            desk.stop()


if __name__ == "__main__":
    main()
