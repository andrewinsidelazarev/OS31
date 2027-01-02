"""Проверки служб ОС на ПК. Каждая — своим процессом, разом не больше --jobs: упадёт одна — остальные доделают.

  python run.py [--jobs 10] [папка или папка.Класс или папка.Класс.проверка …]      например: files files.NamesTest
"""
import argparse
import os
import re
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from itertools import chain
from pathlib import Path

HERE = Path(__file__).resolve().parent
PICTURES = ("jpeg", "png", "gif", "bmp", "webp", "svg")                                 # модули форматов картинок: лежат в os/formats
SOUNDS = ("wav", "mp3", "flac", "ogg", "aac", "tracker", "ay", "saa", "opl", "sid", "midi")                                  # модули форматов звука
SUITES = {"files": ("files",), "wc": ("files", "evodisk", "wc"), "orders": ("evo",), "evorun": ("evorun", "files", "evodisk", "wc", "console"), "clock": ("clock", "evoclock"), "wifi": ("wifi",), "zifi": ("zifi", "files"), "net": ("net", "nettime", "clock"), "tls": ("tls", "net", "nettime", "clock"),
          "update": ("update",), "netserial": ("netserial", "console", "update"), "netinput": ("netinput", "input", "update"), "light": ("light", "files", "net"), "programs": ("programs", "files"), "rust": ("files",), "sdk": (), "bluetooth": ("bluetooth", "input", "audio"), "audio": ("audio",), "input": ("input",), "clipboard": ("clipboard",), "weather": ("weather",), "ftp": ("ftp", "files"), "smb": ("smb", "files"),
          "terminal": ("terminal", "console", "clipboard"), "tangdisk": ("tangdisk", "files"), "screen": ("screen", "terminal", "console", "clipboard"), "shell": ("shell", "screen", "terminal", "console", "explorer", "clipboard", "files", "formats", "archives", "zip", "rar", *PICTURES, "plain", "viewer", "preferences", "library", *SOUNDS, "music"), "pictures": ("formats", *PICTURES), "formats": ("formats", *PICTURES, "plain"), "archives": ("files", "formats", "archives", "zip", "lha", "rar"), "music": ("formats", *SOUNDS), "library": ("library", "formats", "files", *SOUNDS, "png"), "console": ("console", "lastlog", "audio", "bluetooth", "input", "programs", "wifi", "net", "nettime", "clock", "tls", "update", "ftp", "smb", "files")}                         # папка проверок → какие модули ей нужны
SUITES["video"] = ("formats", "mjpeg", "tgv", "v31")
SUITES["checkdisk"] = ("checkdisk", "screen", "files")
SUITES["xmem"] = ("xmem",)
SUITES["orders"] += ("xmem",)
SUITES["shell"] += ("video", "mjpeg", "tgv", "v31")
LOGS = Path(os.environ.get("OS_BENCH_LOGS", r"E:\zx\cache\tmp\s31os\host_logs"))

# Идут в настоящем времени, счёт на миллисекунды: на занятом ПК опоздал бы сам стенд. Поэтому — после всех и в одиночку.
ALONE = {"audio.ProgramTest.test_dac"}


def main() -> int:
    options = argparse.ArgumentParser()
    options.add_argument("--jobs", type=int, default=10)
    options.add_argument("--quiet", action="store_true", help="только ошибки и итог")
    options.add_argument("names", nargs="*")
    args = options.parse_args()
    os.environ["TMP"] = os.environ["TEMP"] = r"E:\zx\cache\tmp"
    sys.path.insert(0, str(HERE))
    import host
    suites = [s for s in SUITES if (HERE.parent / s).is_dir() and (not args.names or any(n.split(".")[0] == s for n in args.names))]
    tests = []
    for suite in suites:
        for path in sorted((HERE.parent / suite).glob("test_*.py")):
            groups: dict[str, list[str]] = {}
            source = path.read_text(encoding="utf-8")
            for kind, name, parent, off in re.findall(r"^(?:(class|    def) (\w+)(?:\((\w+)\):)?|    ((?:test_\w+ = )+)None$)", source, re.M):
                if kind == "class":
                    groups[name] = groups.get(parent, []).copy()    # проверки родителя наследник повторяет в своих условиях,
                elif off:                                           # кроме тех, что отключил: «test_… = None»
                    group = list(groups)[-1]
                    groups[group] = [test for test in groups[group] if test not in off.split(" = ")]
                elif name.startswith("test_") and name not in groups[group := list(groups)[-1]]:
                    groups[group].append(name)
            for group, names in groups.items():
                for name in names:
                    full = f"{suite}.{group}.{name}"
                    if not args.names or any(full == n or full.startswith(n + ".") for n in args.names):
                        tests.append((suite, path.stem, group, name))
    found = [f"{suite}.{group}.{name}" for suite, _, group, name in tests]
    if lost := [n for n in args.names if not any(full == n or full.startswith(n + ".") for full in found)]:
        sys.exit(f"таких проверок нет: {' '.join(lost)}")   # иначе опечатка в имени сошла бы за удачу
    modules = {m for s in suites for m in SUITES[s] if (host.MODULES / m).is_dir()}
    host.build_all(*sorted(modules))                    # один раз, а не каждым процессом
    sources = (host.OS_ROOT / "formats", host.OS_ROOT / "apps", host.CARD_APPS)
    outside = sorted({top / m for s in suites for m in SUITES[s] for top in sources if (top / m / "module.txt").is_file()})
    with ThreadPoolExecutor(4) as pool:                 # модули форматов, приложения ОС и приложения с карт
        list(pool.map(host.build_module, outside))
    LOGS.mkdir(parents=True, exist_ok=True)

    def run(test: tuple) -> tuple:
        suite, stem, group, name = test
        start, log = time.time(), LOGS / f"{suite}.{group}.{name}.log"
        with open(log, "w", encoding="utf-8") as out:
            try:
                code = subprocess.run([sys.executable, "-X", "faulthandler", "-B", "-X", "utf8", "-m", "unittest", f"{stem}.{group}.{name}"], cwd=HERE.parent / suite, stdout=out,
                                      stderr=subprocess.STDOUT, env=dict(os.environ, PYTHONIOENCODING="utf-8"), timeout=90).returncode
            except subprocess.TimeoutExpired:
                code = "не закончилась"
        if not code and "UNDECLARED: " in log.read_text(encoding="utf-8", errors="replace"):
            code = "интерфейс не назван в module.txt"
        return test, code, log, time.time() - start

    failed, slow = 0, []
    alone = [t for t in tests if f"{t[0]}.{t[2]}.{t[3]}" in ALONE]
    with ThreadPoolExecutor(args.jobs) as pool:
        for (suite, _, group, name), code, log, seconds in chain(pool.map(run, [t for t in tests if t not in alone]), map(run, alone)):
            failed += bool(code)
            slow.append((seconds, name))
            if code or not args.quiet:
                print(f"{'ошибка' if code else 'верно '}  {suite}.{group}.{name}  {seconds:.1f} с{f'  [{code}]' if code else ''}", flush=True)
            if code:
                print(log.read_text(encoding="utf-8", errors="replace")[-2500:])
    print(f"проверок {len(tests)}, с ошибками {failed}; дольше всех: " + ", ".join(f"{n} {s:.0f} с" for s, n in sorted(slow, reverse=True)[:3]))
    return bool(failed)


if __name__ == "__main__":
    sys.exit(main())
