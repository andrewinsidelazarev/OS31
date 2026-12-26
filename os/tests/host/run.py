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
SUITES = {"files": ("files",), "wc": ("files", "evodisk", "wc"), "orders": ("evo",), "evorun": ("evorun", "files", "evodisk", "wc", "console"), "clock": ("clock", "evoclock"), "wifi": ("wifi",), "zifi": ("zifi", "files"), "net": ("net", "nettime", "clock"), "tls": ("tls", "net", "nettime", "clock"),
          "update": ("update",), "netserial": ("netserial", "console", "update"), "light": ("light", "files", "net"), "programs": ("programs", "files"), "rust": ("files",), "sdk": (), "bluetooth": ("bluetooth", "input", "audio"), "audio": ("audio",), "input": ("input",), "ftp": ("ftp", "files"), "smb": ("smb", "files"),
          "terminal": ("terminal", "console"), "tangdisk": ("tangdisk", "files"), "screen": ("screen", "terminal", "console"), "shell": ("shell", "screen", "terminal", "console", "explorer", "files", "pictures", "preferences"), "pictures": ("pictures",), "console": ("console", "lastlog", "audio", "bluetooth", "input", "programs", "wifi", "net", "nettime", "clock", "tls", "update", "ftp", "smb", "files")}                         # папка проверок → какие модули ей нужны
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
    modules = {m for s in suites for m in SUITES[s] if (host.MODULES / m).is_dir()}
    host.build_all(*sorted(modules))                    # один раз, а не каждым процессом
    tests = []
    for suite in suites:
        for path in sorted((HERE.parent / suite).glob("test_*.py")):
            group = ""
            for kind, name in re.findall(r"^(class|    def) (\w+)", path.read_text(encoding="utf-8"), re.M):
                if kind == "class":
                    group = name
                elif name.startswith("test_"):
                    full = f"{suite}.{group}.{name}"
                    if not args.names or any(full == n or full.startswith(n + ".") for n in args.names):
                        tests.append((suite, path.stem, group, name))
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
