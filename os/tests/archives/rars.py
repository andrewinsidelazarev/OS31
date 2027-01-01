"""Образцы RAR для проверок. Упаковывать RAR умеет только сам WinRAR, поэтому готовые архивы лежат рядом, в samples, а то, что в них должно
быть, получается здесь. Сделать их заново: python rars.py ПУТЬ_К_Rar.exe — он нужен только для этого."""
import math
import os
import pathlib
import random
import struct
import subprocess
import sys
import tempfile

SAMPLES = pathlib.Path(__file__).resolve().parent / "samples"
WHEN = 1798668604                                                                       # 30.12.2026 22:10:04 по Гринвичу


def _program() -> bytes:
    """Похоже на программу x86: одни и те же места зовут отовсюду, и фильтр E8 собирает их адреса в одинаковые."""
    luck, code = random.Random(7), b"MZ"
    while len(code) < 24000:
        code += bytes(luck.choices((0x55, 0x8B, 0xEC, 0x33, 0xC0, 0xC3, 0x50), k=luck.randrange(3, 9)))
        code += b"\xE8" + struct.pack("<i", luck.choice((0x1000, 0x2340, 0x7770)) - len(code) - 5)
    return code


FILES = {
    "readme.txt": b"Hello from the archive\n",
    "Музыка/Группа крови.txt": "".join(f"{n}: строка номер {n * n}\n" for n in range(1500)).encode(),
    "Музыка/пусто": b"",
    "prog.exe": _program(),
    "sound.wav": b"RIFF" + b"".join(struct.pack("<hh", int(9000 * math.sin(n / 17)), int(7000 * math.sin(n / 23))) for n in range(6000)),
    "zero.bin": bytes(50000),
    "a/b/copy.txt": "".join(f"{n}: строка номер {n * n}\n" for n in range(1500)).encode(),
}
# Имя образца: ключи Rar.exe.
KEYS = {
    "rar3": "-ma4 -m3", "rar3solid": "-ma4 -m5 -s", "rar3text": "-ma4 -m5 -s -mcT+", "rar3filters": "-ma4 -m5 -mcE+ -mcD+ -mcA+",
    "rar5": "-ma5 -m3", "rar5solid": "-ma5 -m5 -s", "rar5blake": "-ma5 -m3 -htb", "rar5copies": "-ma5 -m3 -oi:0 -s", "rar5locked": "-ma5 -m3 -psecret", "rar5hidden": "-ma5 -m3 -hpsecret",
    "rar3locked": "-ma4 -m3 -psecret", "rar3hidden": "-ma4 -m3 -hpsecret", "rar5part": "-ma5 -m0 -v20k", "rar3part": "-ma4 -m0 -v20k -vn",
}


def sample(name: str) -> bytes:
    return (SAMPLES / f"{name}.rar").read_bytes()


def main() -> None:
    SAMPLES.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory() as stage:
        source = pathlib.Path(stage) / "source"
        for name, data in FILES.items():
            path = source / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        for path in source.rglob("*"):
            os.utime(path, (WHEN, WHEN))
        for name, keys in KEYS.items():
            made = pathlib.Path(stage) / f"{name}.rar"
            subprocess.run([sys.argv[1], "a", "-r", "-ep1", "-idq", "-y", "-cfg-", *keys.split(), str(made), str(source) + "\\*"], check=True)
            made = made if made.exists() else made.with_name(f"{name}.part1.rar") if made.with_name(f"{name}.part1.rar").exists() else made.with_name(f"{name}.part01.rar")
            (SAMPLES / f"{name}.rar").write_bytes(made.read_bytes())


if __name__ == "__main__":
    main()
