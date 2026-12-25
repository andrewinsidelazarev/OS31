"""Корневые сертификаты для службы tls: из файла PEM — в заголовок C++.

  python roots.py roots.pem roots_made.hpp

В заголовке — сами сертификаты подряд и таблица: где какой лежит, где в нём имя владельца и каков отпечаток.
"""
import base64
import hashlib
import re
import sys
from pathlib import Path


def element(data: bytes, at: int) -> tuple[int, int, int]:
    """Кусок DER по месту at: (где содержимое, где конец, вид)."""
    size, body = data[at + 1], at + 2
    if size & 0x80:
        count = size & 0x7F
        size, body = int.from_bytes(data[body:body + count], "big"), body + count
    if body + size > len(data):
        raise ValueError("сертификат оборван")
    return body, body + size, data[at]


def subject(der: bytes) -> tuple[int, int]:
    """Где в сертификате имя владельца: (начало, размер)."""
    at = element(der, element(der, 0)[0])[0]
    if der[at] == 0xA0:                                 # номер версии — не обязателен
        at = element(der, at)[1]
    for _ in range(4):                                  # серийный номер, чем подписан, кто подписал, срок
        at = element(der, at)[1]
    return at, element(der, at)[1] - at


def main(source: Path, target: Path) -> None:
    text = source.read_text(encoding="utf-8")
    ders = [base64.b64decode(body) for body in re.findall(r"-----BEGIN CERTIFICATE-----(.+?)-----END CERTIFICATE-----", text, re.S)]
    if not ders or len({hashlib.sha256(d).digest() for d in ders}) != len(ders):
        raise ValueError("в файле нет сертификатов или есть повторы")
    rows, at = [], 0
    for der in ders:
        name, size = subject(der)
        rows.append(f"  {{{at}, {len(der)}, {name}, {size}, {{{','.join(map(str, hashlib.sha256(der).digest()))}}}}},")
        at += len(der)
    whole = b"".join(ders)
    lines = [",".join(map(str, whole[i:i + 64])) + "," for i in range(0, len(whole), 64)]
    made = "\n".join(["// Сделано tools/roots.py", "#pragma once", "#include <cstdint>",
                      "struct Root { uint32_t at, size, subject_at, subject_size; uint8_t print[32]; };",
                      f"inline constexpr Root root_table[{len(ders)}] = {{", *rows, "};",
                      f"inline constexpr uint8_t root_bytes[{len(whole)}] = {{", *lines, "};", ""])
    target.parent.mkdir(parents=True, exist_ok=True)
    if not target.exists() or target.read_text(encoding="utf-8") != made:
        target.write_text(made, encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
