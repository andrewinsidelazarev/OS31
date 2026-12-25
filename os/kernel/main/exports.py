"""Собрать таблицу функций ядра для драйверов: exports.py <exports.txt> <куда .S>. Имена — по алфавиту: ядро ищет делением пополам."""
import sys

names = sorted({l.strip() for l in open(sys.argv[1], encoding="utf-8") if l.strip() and not l.startswith("#")}, key=lambda n: n.encode())
out = ['    .section .rodata.kernel_exports, "a"', "    .balign 4", "    .global kernel_exports, kernel_export_count", "kernel_exports:"]
out += [f"    .word name_{i}, {n}" for i, n in enumerate(names)]
out += ["kernel_export_count:", f"    .word {len(names)}"]
out += [f'name_{i}: .asciz "{n}"' for i, n in enumerate(names)]
open(sys.argv[2], "w", encoding="utf-8", newline="\n").write("\n".join(out) + "\n")
