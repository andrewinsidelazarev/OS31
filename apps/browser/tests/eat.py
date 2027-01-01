"""Программы, которые съедают всю память, на одном движке: eat.py run.exe. Каждая должна остановиться сама, а не уронить браузер."""
import subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

EATERS = [line for line in """
for (;;) a.push(new Array(100).fill({}));
for (;;) a.push(new Array(100));
for (;;) a.push([1, 2, 3]);
for (;;) a.push({});
for (;;) a.push([].concat([1, 2, 3]));
for (;;) a.push(new Array(50).fill(0));
let s = "x"; for (;;) { s += s + "y"; a.push(s) }
for (let n = 0;; n++) a.push({ ["k" + n]: n, f() { return n } });
let m = new Map; for (let n = 0;; n++) m.set(n, "v" + n);
let o = {}; for (let n = 0;; n++) o["k" + n] = n;
for (;;) a = a.concat([1, 2, 3], a);
for (;;) a = [...a, ...a, 1];
for (let n = 0;; n++) a.push(n + "z".repeat(5000));
const f = () => new Promise(r => a.push(r)); for (;;) f().then(() => 1);
let s = ""; for (let n = 0;; n++) s += n;
let x = []; const g = () => { a.push(1n << 100n); return () => a }; for (;;) x.push(g());
""".strip().split("\n")]

def run(eater):
    # У каждой проверки свой файл. В Windows его надо закрыть, прежде чем передавать другой программе.
    file = tempfile.NamedTemporaryFile("w", suffix=".js", encoding="utf-8", delete=False)
    try:
        with file:
            file.write(f"let a = []; try {{ {eater} }} catch (e) {{ print('caught ' + e) }} print('end')")
        done = subprocess.run([sys.argv[1], "-l", "24", file.name], capture_output=True, text=True, timeout=60)
    finally:
        Path(file.name).unlink()
    said = done.stdout + done.stderr
    return "The program was stopped" in said or said.startswith("caught RangeError"), said

with ThreadPoolExecutor(4) as pool:
    answers = list(pool.map(run, EATERS))
for eater, (right, said) in zip(EATERS, answers):
    if not right:
        print("WRONG", eater, said[:200])
print(f"{sum(right for right, _ in answers)} of {len(EATERS)} stopped")
sys.exit(0 if all(right for right, _ in answers) else 1)
