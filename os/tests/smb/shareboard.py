"""Службы ftp и smb на настоящей плате: этот компьютер ходит к ней по домашней сети.

Нужна сборка с диском в памяти: build.ps1 -Extra <папка с копией tests/modules/ramdisk> -Flash.
Имя и пароль — случайные: скрипт сам включает доступ командой share и сам же его закрывает."""
import argparse
import ctypes
import ftplib
import hashlib
import io
import os
import random
import re
import secrets
import subprocess
import sys
import threading
import time
from pathlib import Path

import serial

from smbclient import Smb

FOLDER = Path(os.environ.get("TEMP", r"E:\zx\cache\tmp")) / "shareboard"


class Board:
    def __init__(self, port: str) -> None:
        self.serial = serial.Serial()
        self.serial.port, self.serial.timeout, self.serial.dtr, self.serial.rts = port, 0.05, False, False
        self.serial.open()
        self.journal = b""

    def wait(self, until: bytes, seconds: float = 20) -> str:
        text, end = b"", time.time() + seconds
        while until not in text:
            if time.time() > end:
                raise TimeoutError(f"нет «{until.decode()}»")
            part = self.serial.read(4096)
            text += part
            self.journal += part
        return text.decode("utf-8", "replace").replace("\r", "")

    def command(self, line: str, until: bytes = b"os31> ") -> str:
        self.serial.write((line + "\r").encode())
        return self.wait(until)


class Resource(ctypes.Structure):
    _fields_ = [(name, ctypes.c_ulong) for name in ("scope", "type", "display", "usage")] + [(name, ctypes.c_wchar_p) for name in ("local", "remote", "comment", "provider")]


def windows_login(server: str, user: str, password: str) -> None:
    status = ctypes.windll.mpr.WNetAddConnection2W(ctypes.byref(Resource(type=1, remote=server + r"\IPC$")), password, user, 0)
    if status:
        raise OSError(status, f"Windows не вошла: ошибка {status}")


def windows_logout(server: str) -> None:
    for share in ("IPC$", "sys", "ram16", "ram32"):
        ctypes.windll.mpr.WNetCancelConnection2W(rf"{server}\{share}", 0, True)


def speed(size: int, began: float) -> str:
    return f"{size / 1024 / (time.time() - began):.0f} КБ/с"


def explorer(code: str) -> None:
    """Копирует не Python, а сам Проводник: его движок, его окошки (здесь — без вопросов)."""
    subprocess.run(["powershell", "-NoProfile", "-Command", "$s = New-Object -ComObject Shell.Application; " + code], check=True, timeout=100)


def check(what: str, good: bool) -> None:
    global wrong
    wrong += not good
    print("верно " if good else "ОШИБКА", what, flush=True)


wrong = 0


def main() -> int:
    options = argparse.ArgumentParser()
    options.add_argument("--port", default="COM15")
    options.add_argument("--address", default="192.168.1.118")
    args = options.parse_args()
    FOLDER.mkdir(parents=True, exist_ok=True)
    board, dice = Board(args.port), random.Random(7)
    user, password = "проба" + secrets.token_hex(2), secrets.token_urlsafe(12)
    server, disk = rf"\\{args.address}", rf"\\{args.address}\ram32"
    before = board.command("modules")
    board.command("share on", b"Name: ")
    board.command(user, b"Password: ")
    board.command(password, b"again: ")
    shown = board.command(password)
    check("share on: обе службы открыты", shown.count(": on, port") == 2 and password not in shown)
    try:
        windows(server, disk, user, password, dice)
        strict(args.address, user, password, dice)
        files_by_ftp(args.address, user, password, dice)
        together(args.address, disk, user, password, dice)
        shown = board.command("share")
        print("\n".join(line for line in shown.splitlines() if "connected" in line))
        check("в share видно, кто подключён", "192.168." in shown)
    finally:
        windows_logout(server)
        shown = board.command("share off")
        check("share off: доступ закрыт, имя и пароль стёрты", shown.count("are erased") == 2 and "No such settings" in board.command("settings smb.") and "No such settings" in board.command("settings ftp."))
        time.sleep(1)
        after = board.command("modules")
    for name in ("ftp", "smb", "net", "files"):
        lines = [re.search(rf"^{name} .*$", text, re.M)[0] for text in (before, after)]
        print(f"  {name}: было «{lines[0][36:]}», стало «{lines[1][36:]}»")
        check(f"{name} не перезапускалась", "starts" not in lines[1])
    print("ошибок", wrong)
    return wrong


def windows(server: str, disk: str, user: str, password: str, dice: random.Random) -> None:
    # Windows помнит прошлое: 1219 — ещё держит вход прежнего запуска, 67 — недавно видела этот порт закрытым и полминуты к нему не ходит.
    status, wait, end = 67, (67, 1219), time.time() + 60
    while status in wait and time.time() < end:
        try:
            status = windows_login(server, user, "не тот пароль") or 0
        except OSError as error:
            status = error.errno
            time.sleep(status in wait)
    check(f"Windows: чужой пароль не подходит (ошибка {status})", status == 1326)
    windows_login(server, user, password)
    shown = subprocess.run(["net", "view", server], capture_output=True).stdout.decode("cp866", "replace")
    check("Windows: видны диски sys, ram16 и ram32", all(re.search(rf"^{name} ", shown, re.M) for name in ("sys", "ram16", "ram32")))
    data = dice.randbytes(6 << 20)
    local = FOLDER / "Большой файл.bin"
    local.write_bytes(data)
    began = time.time()
    Path(disk, "Большой файл.bin").write_bytes(data)
    print("  запись 6 МБ:", speed(len(data), began))
    began = time.time()
    check("Windows: 6 МБ туда и обратно", Path(disk, "Большой файл.bin").read_bytes() == data)
    print("  чтение (может быть из памяти Windows):", speed(len(data), began))
    Path(disk, "Большой файл.bin").unlink()
    began = time.time()
    explorer(f"$s.NameSpace('{disk}').CopyHere('{local}', 0x614)")
    while not Path(disk, local.name).exists() or Path(disk, local.name).stat().st_size < len(data):
        time.sleep(0.1)
    print("  Проводник, запись:", speed(len(data), began))
    windows_logout(server)                                                              # новый вход — чтобы прочесть с платы, а не из памяти Windows
    windows_login(server, user, password)
    target = FOLDER / "назад"
    target.mkdir(exist_ok=True)
    (target / local.name).unlink(missing_ok=True)
    began = time.time()
    explorer(f"$s.NameSpace('{target}').CopyHere('{disk}\\{local.name}', 0x614)")
    print("  Проводник, чтение:", speed(len(data), began))
    check("Проводник: файл туда и обратно", (target / local.name).read_bytes() == data)
    os.rename(rf"{disk}\{local.name}", rf"{disk}\другое имя.BIN")
    os.rename(rf"{disk}\другое имя.BIN", rf"{disk}\Другое имя.bin")
    check("Windows: переименование, в том числе букв", os.listdir(disk) == ["Другое имя.bin"])
    os.utime(rf"{disk}\Другое имя.bin", (1000000000, 1000000000))
    check("Windows: дата файла", abs(os.stat(rf"{disk}\Другое имя.bin").st_mtime - 1000000000) <= 2)
    os.remove(rf"{disk}\Другое имя.bin")
    tree, began = Path(disk, "Папка с играми"), time.time()
    small = {f"{a}/игра {b}.trd": dice.randbytes(dice.randrange(3000)) for a in ("А", "Б", "В") for b in range(20)}
    for name, body in small.items():
        (tree / name).parent.mkdir(parents=True, exist_ok=True)
        (tree / name).write_bytes(body)
    print(f"  60 мелких файлов: {time.time() - began:.1f} с")
    check("Windows: папки и мелкие файлы", {str(p.relative_to(tree)).replace("\\", "/"): p.read_bytes() for p in tree.rglob("*.trd")} == small)
    explorer(f"$i = $s.NameSpace('{disk}').ParseName('Папка с играми'); $t = $s.NameSpace('{target}'); $t.CopyHere($i, 0x614)")
    copy = target / "Папка с играми"
    check("Проводник: скопировал папку к себе", {str(p.relative_to(copy)).replace("\\", "/"): p.read_bytes() for p in copy.rglob("*.trd")} == small)
    subprocess.run(["cmd", "/c", "rmdir", "/s", "/q", str(tree)], check=True)
    subprocess.run(["cmd", "/c", "rmdir", "/s", "/q", str(copy)], check=True)
    check("Windows: удалила папку целиком", os.listdir(disk) == [])
    try:
        Path(server, "sys", "x").write_bytes(b"1")
        check("Windows: на sys писать нельзя", False)
    except PermissionError:
        check("Windows: на sys писать нельзя", True)
    try:
        Path(server, "sys", "settings.txt").read_bytes()
        check("Windows: файл с паролями не прочесть", False)
    except PermissionError:
        check("Windows: файл с паролями не прочесть", True)


def strict(address: str, user: str, password: str, dice: random.Random) -> None:
    for dialects in ((0x0202,), (0x0210,), (0x0302,), (0x0311,)):
        client = Smb(445, user, password, dialects=dialects, signed="require", address=address)
        client.tree("ram16")
        data = dice.randbytes(300_000 if dialects[0] < 0x0300 else 20_000)
        client.put_file("строго", data, 60_000)
        check(f"версия {dialects[0]:04X}, всё подписано", client.get_file("строго", 60_000) == data)
        client.remove("строго")
        client.close()


def files_by_ftp(address: str, user: str, password: str, dice: random.Random) -> None:
    ftp = ftplib.FTP(address, timeout=20, encoding="utf-8")
    try:
        ftp.login(user, "мимо")
        check("FTP: чужой пароль не подходит", False)
    except ftplib.error_perm:
        check("FTP: чужой пароль не подходит", True)
    ftp.login(user, password)
    data = dice.randbytes(6 << 20)
    began = time.time()
    ftp.storbinary("STOR /ram16/образ игры.trd", io.BytesIO(data), 65536)
    print("  FTP, запись:", speed(len(data), began))
    back, began = [], time.time()
    ftp.retrbinary("RETR /ram16/образ игры.trd", back.append, 65536)
    print("  FTP, чтение:", speed(len(data), began))
    check("FTP: 6 МБ туда и обратно", b"".join(back) == data)
    check("FTP: список", [name for name, _ in ftp.mlsd("/ram16")] == ["образ игры.trd"])
    ftp.delete("/ram16/образ игры.trd")
    ftp.quit()


def together(address: str, disk: str, user: str, password: str, dice: random.Random) -> None:
    """Всё сразу: Windows пишет, Python пишет по FTP, а третий то и дело рвёт связь."""
    bodies = {name: dice.randbytes(2 << 20) for name in ("a", "b", "c")}
    troubles = []

    def by_windows(name: str) -> None:
        Path(disk, name).write_bytes(bodies[name])
        if hashlib.sha256(Path(disk, name).read_bytes()).digest() != hashlib.sha256(bodies[name]).digest():
            troubles.append(name)

    def by_ftp(name: str) -> None:
        ftp = ftplib.FTP(address, user, password, timeout=30, encoding="utf-8")
        back = []
        ftp.storbinary(f"STOR /ram16/{name}", io.BytesIO(bodies[name]))
        ftp.retrbinary(f"RETR /ram16/{name}", back.append)
        if b"".join(back) != bodies[name]:
            troubles.append(name)
        ftp.delete(f"/ram16/{name}")
        ftp.quit()

    def cutter() -> None:
        for _ in range(8):
            client = Smb(445, user, password, address=address).tree("ram16")
            file = client.create("обрыв", 0x12019F, 5)
            client.write(file, 0, bytes(100_000))
            client.close()

    def guarded(work, *more) -> None:
        try:
            work(*more)
        except Exception as error:
            troubles.append(f"{work.__name__} {more}: {error!r}")

    threads = [threading.Thread(target=guarded, args=one) for one in ((by_windows, "a"), (by_windows, "b"), (by_ftp, "c"), (cutter,))]
    [thread.start() for thread in threads]
    [thread.join() for thread in threads]
    check(f"всё сразу и с обрывами {troubles or ''}", not troubles)
    for name in ("a", "b"):
        os.remove(rf"{disk}\{name}")
    os.remove(rf"\\{address}\ram16\обрыв")


if __name__ == "__main__":
    sys.exit(main())
