r"""Чтение одного файла с SD Evo или Nemo IDE по SMB и FTP в Windows.

python evo_read.py --host OS31 --user ИМЯ --mib 8 --repeat 3

Нужны доступ к общей папке диска и вход на FTP с правом создать там временный каталог.
FTP передаёт пароль открыто, запускайте только в доверенной сети.
"""
import argparse
import ctypes
from ctypes import wintypes
from ftplib import FTP
from getpass import getpass
import io
import mmap
import os
from pathlib import Path
import secrets
from statistics import median
from time import perf_counter


def read_smb(path: Path, size: int) -> tuple[bytes, float]:
    """Чтение в выровненную память без файлового кэша Windows."""
    import msvcrt

    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    create = kernel.CreateFileW
    create.argtypes = (wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, wintypes.LPVOID,
                       wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE)
    create.restype = wintypes.HANDLE
    kernel.CloseHandle.argtypes = (wintypes.HANDLE,)
    generic_read, share_read, open_existing, no_buffering = 0x80000000, 1, 3, 0x20000000
    with mmap.mmap(-1, size) as target, memoryview(target) as view:
        start = perf_counter()
        handle = create(str(path), generic_read, share_read, None, open_existing, no_buffering, None)
        if handle == wintypes.HANDLE(-1).value:
            raise ctypes.WinError(ctypes.get_last_error())
        try:
            fd = msvcrt.open_osfhandle(handle, os.O_RDONLY | os.O_BINARY)
        except Exception:
            kernel.CloseHandle(handle)
            raise
        # Теперь дескриптор Windows принадлежит FileIO.
        with io.FileIO(fd, "rb") as stream:
            for at in range(0, size, 1 << 20):
                count = stream.readinto(view[at:at + (1 << 20)])
                if count != min(size - at, 1 << 20):
                    raise OSError(f"Неполный блок SMB со смещения {at}, принято {count} байт")
        elapsed = perf_counter() - start
        return target[:], elapsed


def read_ftp(ftp: FTP, path: str) -> tuple[bytes, float]:
    target = io.BytesIO()
    start = perf_counter()
    reply = ftp.retrbinary("RETR " + path, target.write, blocksize=65536)
    elapsed = perf_counter() - start
    if not reply.startswith("226"):
        raise OSError(reply)
    return target.getvalue(), elapsed


def measure(ftp: FTP, share: Path, mib: int, repeat: int, sent_frames=None, *, disk: str = "evo") -> dict[str, list[float]]:
    data = os.urandom(mib << 20)
    folder = "rd-" + secrets.token_hex(6)
    remote = f"/{disk}/{folder}"
    name = remote + "/speed.tmp"
    path = share / folder / "speed.tmp"
    print(f"{name}, {len(data)} байт", flush=True)
    rates = {"SMB": [], "FTP": []}
    ftp.mkd(remote)
    try:
        # Windows до первого чтения видит только размер. Вход и подготовку файла не замеряем.
        reply = ftp.storbinary("STOR " + name, io.BytesIO(data), blocksize=65536)
        if not reply.startswith("226"):
            raise OSError(reply)
        if path.stat().st_size != len(data):
            raise OSError(f"Неверная длина файла на диске {disk}")
        for index in range(repeat):
            for protocol in rates:
                before = sent_frames() if sent_frames else None
                if protocol == "SMB":
                    got, elapsed = read_smb(path, len(data))
                else:
                    got, elapsed = read_ftp(ftp, name)
                if got != data:
                    raise OSError(f"{protocol}, проход {index + 1}, ошибка сверки данных")
                after = sent_frames() if sent_frames else None
                info = "" if before is None or after is None else f", отправлено кадров {after - before}"
                speed = len(data) / 1024 / elapsed
                rates[protocol].append(speed)
                print(f"{protocol} {index + 1}, {elapsed:.3f} с, {speed:.1f} КиБ/с, все байты совпали{info}", flush=True)
        for protocol, values in rates.items():
            print(f"{protocol}, медиана {median(values):.1f} КиБ/с", flush=True)
        return rates
    finally:
        ftp.delete(name)
        # RMD на OS31 может удалить и содержимое. Убираем только пустой каталог.
        if list(ftp.mlsd(remote)):
            raise OSError(f"Тестовый каталог не пуст, оставлен на диске: {remote}")
        ftp.rmd(remote)
        print("Тестовый файл и каталог удалены.", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", default="OS31")
    parser.add_argument("--user", required=True)
    parser.add_argument("--disk", choices=("evo", "evo-nemo1", "evo-nemo2"), default="evo")
    parser.add_argument("--mib", type=int, default=8, choices=range(1, 65), metavar="1..64")
    parser.add_argument("--repeat", type=int, default=3, choices=range(1, 11), metavar="1..10")
    args = parser.parse_args()
    password = getpass("Пароль FTP: ")
    with FTP(args.host, timeout=90) as client:
        client.login(args.user, password)
        measure(client, Path(fr"\\{args.host}\{args.disk}"), args.mib, args.repeat, disk=args.disk)
