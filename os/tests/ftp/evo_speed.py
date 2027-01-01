"""Проверка записи на диск Evo по FTP. Для Nemo используйте --disk evo-nemo1.

Пароль вводится в терминале. FTP передаёт его открыто, используйте в доверенной сети.
На карте создаётся отдельный временный каталог для одного измерения.
"""
import argparse
from ftplib import FTP
from getpass import getpass
from io import BytesIO
import os
import secrets
import time


def measure(ftp: FTP, size: int, disk: str = "evo") -> float:
    data = os.urandom(size)
    source = BytesIO(data)
    folder = f"/{disk}/ft-" + secrets.token_hex(6)
    name = folder + "/speed.tmp"
    print(f"{name}, {size} байт", flush=True)
    ftp.mkd(folder)
    try:
        started = time.perf_counter()
        # 226 приходит только после закрытия файла на плате.
        reply = ftp.storbinary("STOR " + name, source, blocksize=65536)
        elapsed = time.perf_counter() - started
        if not reply.startswith("226"):
            raise OSError(reply)
        rate = size / (1024 * elapsed)
        print(f"Запись с закрытием за {elapsed:.3f} с, {rate:.1f} КБ/с", flush=True)
        checked = 0
        mismatch = None

        def verify(block: bytes) -> None:
            nonlocal checked, mismatch
            # Дочитать до ответа сервера, чтобы команда удаления получила свой ответ.
            if mismatch is None and block != data[checked:checked + len(block)]:
                mismatch = checked
            checked += len(block)

        ftp.retrbinary("RETR " + name, verify, blocksize=65536)
        if mismatch is not None:
            raise OSError(f"Ошибка сверки блока с позиции {mismatch}")
        if checked != size:
            raise OSError(f"Прочитано {checked} байт вместо {size}")
        print("Прочитано обратно, совпал каждый байт.", flush=True)
        return rate
    finally:
        ftp.delete(name)
        # RMD на OS31 может удалить и содержимое. После неудачного удаления
        # или при появлении в каталоге посторонних файлов оставляем его.
        if list(ftp.mlsd(folder)):
            raise OSError(f"Тестовый каталог не пуст, оставлен на диске: {folder}")
        ftp.rmd(folder)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", default="OS31")
    parser.add_argument("--user", required=True)
    parser.add_argument("--disk", choices=("evo", "evo-nemo1", "evo-nemo2"), default="evo")
    parser.add_argument("--mib", type=int, default=8, choices=range(1, 65), metavar="1..64")
    args = parser.parse_args()
    password = getpass("Пароль FTP: ")
    with FTP(args.host, timeout=90) as client:
        client.login(args.user, password)
        measure(client, args.mib << 20, args.disk)
