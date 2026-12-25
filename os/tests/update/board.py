"""Обновление на плате: по домашней сети, с сервера HTTPS и из файла, с обрывами и порчей. Плата — на USB и в той же сети.

  python board.py lan|server|file АДРЕС ВЫПУСК.bin [--port COM15]

Выпуск для server и file: в прежней версии должна работать программа feed (папка board/feed: build.ps1 -Extra), через неё файл
попадает на диск ОС. Откат негодных версий — тоже папка board: crash, hang и sick отправляют обычным send.ps1.
"""
import argparse
import re
import socket
import ssl
import sys
import threading
import time
from pathlib import Path

import serial

HERE = Path(__file__).resolve().parent
sys.path.append(str(HERE.parent / "tls"))
sys.argv, own = sys.argv[:1], sys.argv[1:]
from bench import Pc                                                                    # noqa: E402  из этой папки
import certificates                                                                     # noqa: E402


class Console:
    """Консоль ОС по кабелю. Плата перезапускается — линия пропадает и появляется снова."""

    def __init__(self, port: str) -> None:
        self.port, self.line = port, None

    def ask(self, text: str, until: str = "os31> ", timeout: float = 60) -> str:
        if not self.line:
            self.line = serial.Serial()
            self.line.port, self.line.timeout, self.line.dtr, self.line.rts = self.port, 0.05, False, False
            self.line.open()
            self.line.reset_input_buffer()
        self.line.write((text + "\r").encode())
        came, end = b"", time.time() + timeout
        while until.encode() not in came:
            if time.time() > end:
                raise TimeoutError(came.decode("utf-8", "replace")[-500:])
            came += self.line.read(4096)
        return came.decode("utf-8", "replace").replace("\r", "")

    def close(self) -> None:
        if self.line:
            self.line.close()
        self.line = None


def wait_kept(board: str, build: str) -> str:
    start, tried = time.time(), False
    while time.time() - start < 100:
        try:
            pc = Pc(5077, board, 2)                                                     # плата может перезапуститься посреди разговора
            pc.close()
            tried |= pc.board.get("trial") == "1" and pc.board["build"] == build
            last = pc.board.get("last", "").split(" ", 3)
            if tried and pc.board["trial"] == "0" and last[2] == build:
                return f"{last[0]} {last[1]} {last[3]}, {time.time() - start:.0f} с"
        except (OSError, IndexError):
            pass
        time.sleep(0.5)
    return "не дождались"


def lan(board: str, release: bytes, code: str) -> None:
    pc = Pc(5077, board)
    print("неверный код:", pc.order(release, "A" * 16))
    pc.close()
    for name, data, cut in (("испорченный файл", release[:900000] + bytes([release[900000] ^ 1]) + release[900001:], len(release)), ("обрыв посередине", release, 800000)):
        pc = Pc(5077, board)
        assert pc.order(release, code) == "send"
        pc.socket.sendall(data[:cut])
        if cut < len(data):
            pc.socket.close()
            pc.file.close()
            print(name + ": связь закрыта")
        else:
            print(name + ":", pc.line())
            pc.close()
        time.sleep(1)
    pc = Pc(5077, board)
    print("после этого:", pc.board["version"], pc.order(release, code))
    start = time.time()
    pc.socket.sendall(release)
    print("целый файл:", pc.line(), f"{time.time() - start:.1f} с")
    pc.close()


def server(board: str, release: bytes, console: Console) -> None:
    """Сервер на этом ПК. Первый раз отдаёт выпуск не до конца и обрывает связь."""
    import hashlib
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    folder = certificates.folder() / "own"
    context.load_cert_chain(folder / "cert.pem", folder / "key.pem")
    door = socket.create_server(("0.0.0.0", 0))
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
        probe.connect((board, 9))
        here = f"{probe.getsockname()[0]}:{door.getsockname()[1]}"
    description = f"version {release[28:52].split(bytes(1))[0].decode()}\nfile os.bin\nsize {len(release)}\nsha256 {hashlib.sha256(release).hexdigest()}\nnote Test release\n".encode()
    asked, cuts = [], [700000]

    def serve(link: socket.socket) -> None:
        try:
            with context.wrap_socket(link, server_side=True) as tls:
                text = b""
                while b"\r\n\r\n" not in text:
                    part = tls.recv(4096)
                    if not part:
                        return
                    text += part
                path, start = text.split(b" ")[1].decode(), re.search(rb"Range: bytes=(\d+)-", text)
                at = int(start[1]) if start else 0
                asked.append(f"{path}@{at}")
                body = (description if path.endswith(".txt") else release)[at:]
                tls.sendall(f"HTTP/1.1 {206 if at else 200} OK\r\nContent-Length: {len(body)}\r\n\r\n".encode())
                if path.endswith(".bin") and cuts:
                    tls.sendall(body[:cuts.pop()])
                    tls.shutdown(socket.SHUT_RDWR)                                      # без прощания TLS: просто обрыв
                    return
                tls.sendall(body)
                tls.unwrap()
        except OSError:
            pass

    def run() -> None:
        while True:
            threading.Thread(target=serve, args=(door.accept()[0],), daemon=True).start()

    threading.Thread(target=run, daemon=True).start()
    print(console.ask(f"set update.source https://{here}/vdac/latest.txt").splitlines()[-2:])
    print("без доверия:", re.search(r"Failed: .*", console.ask("update check"))[0])
    console.ask(f"trust add {here}", "(yes/no): ")
    print(console.ask("yes").splitlines()[1])
    print(console.ask("update install", "(yes/no): ").replace("\n", " | "))
    start = time.time()
    print(console.ask("yes", "Restarting into").replace("\n", " | "), f"{time.time() - start:.1f} с")
    print("спрашивали:", asked)


def file(board: str, release: bytes, console: Console) -> None:
    start = time.time()
    print("файл на диск ОС:", feed(board, release), f"{time.time() - start:.1f} с")
    print("нет такого файла:", re.search(r"Failed: .*", console.ask("update install /sys/none.bin"))[0])
    start = time.time()
    print(console.ask("update install /sys/os.bin", "Restarting into").replace("\n", " | "), f"{time.time() - start:.1f} с")


def feed(board: str, data: bytes) -> str:
    with socket.create_connection((board, 5003), 10) as link:
        link.settimeout(90)
        link.sendall(f"/sys/os.bin {len(data)}\n".encode() + data)
        return link.recv(100).decode().strip()


def main() -> None:
    options = argparse.ArgumentParser()
    options.add_argument("what", choices=("lan", "server", "file"))
    options.add_argument("board")
    options.add_argument("release", type=Path)
    options.add_argument("--port", default="COM15")
    args = options.parse_args(own)
    release, console = args.release.read_bytes(), Console(args.port)
    build = f"{int.from_bytes(release[52:56], 'little'):08X}"
    code = re.search(r"\b[A-Z2-9]{4}(?:-[A-Z2-9]{4}){3}\b", console.ask("update lan on"))[0].replace("-", "")   # не печатать
    if args.what == "lan":
        lan(args.board, release, code)
    else:
        (server if args.what == "server" else file)(args.board, release, console)
    console.close()
    print("проба:", wait_kept(args.board, build))
    time.sleep(1)
    if args.what == "server":                                                           # убрать за собой
        console.ask("unset update.source")
        print(console.ask("trust remove 1").splitlines()[1])
    if args.what == "file":
        print("файл стёрт:", feed(args.board, b""))
    print(console.ask("update").split("\nos31")[0].partition("\n")[2])


main()
