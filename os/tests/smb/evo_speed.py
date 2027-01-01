"""Скорость записи файла на Evo через SMB-клиент ОС компьютера.

Запуск в Windows: python evo_speed.py --mib 8 --repeat 2
На другой системе укажите путь к уже подключённой общей папке. Тест создаёт
новый файл в каждом проходе, дожидается сброса и закрытия, читает его обратно и удаляет.
"""
import argparse
import os
from pathlib import Path
import secrets
import time


def measure(folder: Path, size: int) -> float:
    data = os.urandom(size)
    name = folder / f"sd-{secrets.token_hex(6)}.tmp"
    print(f"{name}, {size} байт", flush=True)
    started = time.perf_counter()
    stream = name.open("xb", buffering=0)
    try:
        with stream:
            opened = time.perf_counter()
            left = memoryview(data)
            while left:
                written = stream.write(left[:1 << 20])
                if not written:
                    raise OSError("Запись остановилась")
                left = left[written:]
            sent = time.perf_counter()
            os.fsync(stream.fileno())
            synced = time.perf_counter()
        closed = time.perf_counter()
        elapsed = closed - started
        rate = size / (1024 * elapsed)
        print(f"Создание {opened - started:.3f} с, запись {sent - opened:.3f} с, "
              f"сброс {synced - sent:.3f} с, закрытие {closed - synced:.3f} с", flush=True)
        print(f"Запись с закрытием за {elapsed:.3f} с, {rate:.1f} КБ/с", flush=True)
        # Скорость чтения не показываем: часть файла может остаться в кэше клиента.
        if name.read_bytes() != data:
            raise OSError("Содержимое или длина файла не совпали")
        print("Прочитано обратно, совпал каждый байт.", flush=True)
        return rate
    finally:
        name.unlink()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", nargs="?", type=Path, default=Path(r"\\OS31\evo"))
    size = parser.add_mutually_exclusive_group()
    size.add_argument("--mib", type=int, default=8, choices=range(1, 65), metavar="1..64")
    size.add_argument("--bytes", type=int, metavar="N", help="точный размер в байтах, до 64 МиБ")
    parser.add_argument("--repeat", type=int, default=1, choices=range(1, 11), metavar="1..10")
    parser.add_argument("--target", type=float, default=370, help="минимум в КБ/с (1 КБ = 1024 байта)")
    args = parser.parse_args()
    length = args.bytes if args.bytes is not None else args.mib << 20
    if not 1 <= length <= 64 << 20:
        parser.error("Допустимый размер файла от 1 байта до 64 МиБ")
    rates = [measure(args.folder, length) for _ in range(args.repeat)]
    if min(rates) < args.target:
        raise SystemExit(f"Скорость ниже {args.target:g} КБ/с")
