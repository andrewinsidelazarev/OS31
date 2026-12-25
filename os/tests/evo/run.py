"""Все проверки служб Evo на ПК. Классы независимы: каждый — своим процессом, разом не больше --jobs.

  python run.py [--jobs 8] [класс или класс.проверка …]
"""
import argparse
import os
import re
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRATCH = Path(r"E:\zx\cache\tmp\s31os\bench_logs")


def main() -> int:
    options = argparse.ArgumentParser()
    options.add_argument("--jobs", type=int, default=8)
    options.add_argument("names", nargs="*")
    args = options.parse_args()
    sys.path.insert(0, str(HERE))
    import bench
    bench.library()                                     # собрать один раз, а не каждым процессом
    SCRATCH.mkdir(parents=True, exist_ok=True)
    tests = []
    for path in sorted(HERE.glob("test_*.py")):
        for name in re.findall(r"^class (\w+Test)\(", path.read_text(encoding="utf-8"), re.M):
            wanted = [n for n in args.names if n.split(".")[0] == name]
            if not args.names or name in wanted:
                tests.append(f"{path.stem}.{name}")
            else:
                tests += [f"{path.stem}.{n}" for n in wanted]

    def run(test: str) -> tuple[str, int, int, float]:
        start, log = time.time(), SCRATCH / f"{test}.log"
        with open(log, "w", encoding="utf-8") as out:
            code = subprocess.run([sys.executable, "-B", "-X", "utf8", "-m", "unittest", test], cwd=HERE, stdout=out,
                                  stderr=subprocess.STDOUT, env=dict(os.environ, PYTHONIOENCODING="utf-8")).returncode
        count = re.search(r"Ran (\d+) tests?", log.read_text(encoding="utf-8"))
        return test, code, int(count[1]) if count else 0, time.time() - start

    failed = total = 0
    with ThreadPoolExecutor(args.jobs) as pool:
        for test, code, count, seconds in pool.map(run, tests):
            if not count and "NO TESTS RAN" in (SCRATCH / f"{test}.log").read_text(encoding="utf-8"):
                continue                                # общий предок: своих проверок нет
            total += count
            failed += bool(code)
            print(f"{'ошибка' if code else 'верно '}  {test:32} {count:3}  {seconds:4.0f} с", flush=True)
            if code:
                print((SCRATCH / f"{test}.log").read_text(encoding="utf-8")[-6000:])
    print(f"проверок {total}, классов с ошибками {failed}")
    return bool(failed)


if __name__ == "__main__":
    sys.exit(main())
