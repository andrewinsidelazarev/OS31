"""Линия консоли по домашней сети: та же, что по кабелю USB, но плата стоит где угодно в этой сети.

Разговор описан в modules/netserial/src/lib.rs, шифр и печать — в modules/netserial/src/seal.rs. Код платы — тот же, что для
обновлений: его показывает команда «update lan on», а помнит файл send.codes рядом, зашифрованным под этого пользователя Windows.
"""
import ctypes
import hashlib
import hmac
import secrets
import select
import socket
import struct
import threading
import time
from ctypes import wintypes
from pathlib import Path

PORT = 5078
TEXT, JOURNAL, ALIVE = 0, 1, 2
FRAME, SEAL = 4096, 16
CODES = Path(__file__).with_name("send.codes")
NEW_ONLY, FROM_START = (0, 0), (0xFFFFFFFF, 0)                                          # откуда читать журнал: номер журнала и место


class Refused(OSError):
    """Плата ответила отказом: слова — в тексте ошибки."""


# ---- Код платы: Windows шифрует его так же, как ConvertFrom-SecureString в send.ps1 ----

class Blob(ctypes.Structure):
    _fields_ = [("size", wintypes.DWORD), ("data", ctypes.c_void_p)]


def protect(data: bytes, back: bool) -> bytes:
    source = ctypes.create_string_buffer(data, len(data))
    given, out = Blob(len(data), ctypes.cast(source, ctypes.c_void_p)), Blob()
    work = ctypes.windll.crypt32.CryptUnprotectData if back else ctypes.windll.crypt32.CryptProtectData
    if not work(ctypes.byref(given), None, None, None, None, 0, ctypes.byref(out)):
        raise OSError("Windows does not open the saved code")
    try:
        return ctypes.string_at(out.data, out.size)
    finally:
        ctypes.windll.kernel32.LocalFree(ctypes.c_void_p(out.data))


def saved_code(board: str) -> str:
    try:
        lines = CODES.read_text(encoding="ascii").splitlines()
    except OSError:
        return ""
    for line in lines:
        name, _, secret = line.partition(" ")
        if name == board:
            return protect(bytes.fromhex(secret), True).decode("utf-16-le")
    return ""


def save_code(board: str, code: str) -> None:
    lines = [line for line in CODES.read_text(encoding="ascii").splitlines() if line.partition(" ")[0] != board] if CODES.exists() else []
    CODES.write_text("\n".join([*lines, f"{board} {protect(code.encode('utf-16-le'), False).hex()}"]) + "\n", encoding="ascii")


# ---- Разговор ----

def sign(code: str, purpose: str, board: str, ours: str) -> bytes:
    return hmac.digest(code.encode(), f"VDAC4 OS console {purpose}\n{board}\n{ours}\n".encode(), "sha256")


class Way:
    """Одно направление: шифр, печать и номер кадра."""

    def __init__(self, code: str, name: str, board: str, ours: str) -> None:
        self.cipher, self.seal = (sign(code, f"{name} {what}", board, ours) for what in ("cipher", "seal"))
        self.count = 0

    def mix(self, text: bytes) -> bytes:
        noise = b"".join(hmac.digest(self.cipher, struct.pack("<QI", self.count, i), "sha256") for i in range((len(text) + 31) // 32))
        return bytes(a ^ b for a, b in zip(text, noise))

    def stamp(self, head: bytes, body: bytes) -> bytes:
        return hmac.digest(self.seal, struct.pack("<Q", self.count) + head + body, "sha256")[:SEAL]

    def close(self, kind: int, text: bytes) -> bytes:
        head, body = struct.pack("<BH", kind, len(text)), self.mix(text)
        frame = head + body + self.stamp(head, body)
        self.count += 1
        return frame

    def open(self, head: bytes, body: bytes, stamp: bytes) -> bytes:
        if not hmac.compare_digest(self.stamp(head, body), stamp):
            raise OSError("the connection is damaged")
        text = self.mix(body)
        self.count += 1
        return text


class NetLine:
    """Плата в сети. read() — что она сказала, write() — что набрал человек. Связь пропала — OSError."""

    def __init__(self, address: str, code: str, journal: tuple = NEW_ONLY, port: int = PORT) -> None:
        self.name = self.address = address
        self.code, self.port = "".join(filter(str.isalnum, code)).upper(), port
        self.place = journal                                                            # где остановились в журнале: после обрыва продолжим отсюда
        self.socket, self.waiting = None, b""
        self.sending = threading.Lock()                                                 # клавиши и «я здесь» шлют разные потоки

    def open(self) -> None:
        self.socket, self.waiting = socket.create_connection((self.address, self.port), 4), b""
        self.socket.settimeout(12)
        self.socket.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        hello = {}
        while line := self.line():
            word, _, value = line.partition(" ")
            hello[word] = value
            if word == "error":
                raise Refused(value)
        board, ours = hello["nonce"], secrets.token_hex(32)
        self.socket.sendall(f"open {ours} {sign(self.code, 'open', board, ours).hex()}\n".encode())
        word, _, value = self.line().partition(" ")
        if word != "welcome":
            raise Refused(value)
        if not hmac.compare_digest(value, sign(self.code, "welcome", board, ours).hex()):
            raise Refused("this is not your board: it does not know the code")
        self.out, self.into = Way(self.code, "to board", board, ours), Way(self.code, "from board", board, ours)
        self.said = self.heard = time.monotonic()
        self.send(JOURNAL, struct.pack("<II", *self.place))

    def close(self) -> None:
        if self.socket:
            self.socket.close()
        self.socket = None

    def line(self) -> str:
        text = b""
        while not text.endswith(b"\n"):
            byte = self.socket.recv(1)
            if not byte:
                raise OSError("the board has closed the connection")
            text += byte
        return text[:-1].decode("utf-8", "replace")

    def send(self, kind: int, text: bytes) -> None:
        with self.sending:
            self.socket.sendall(self.out.close(kind, text))
            self.said = time.monotonic()

    def write(self, text: bytes) -> None:
        for at in range(0, len(text), FRAME):
            self.send(TEXT, text[at:at + FRAME])

    def read(self) -> bytes:
        """Всё, что пришло; ждёт недолго."""
        now = time.monotonic()
        if now - self.said > 4:
            self.send(ALIVE, b"")
        if now - self.heard > 15:
            raise OSError("the board is silent")
        if not select.select([self.socket], [], [], 0.05)[0]:
            return b""
        part = self.socket.recv(65536)
        if not part:
            raise OSError("the board has closed the connection")
        self.waiting += part
        self.heard = now
        shown = b""
        while len(self.waiting) >= 3:
            kind, size = struct.unpack_from("<BH", self.waiting)
            end = 3 + size + SEAL
            if len(self.waiting) < end:
                break
            text = self.into.open(self.waiting[:3], self.waiting[3:3 + size], self.waiting[3 + size:end])
            self.waiting = self.waiting[end:]
            if kind == JOURNAL:
                self.place = struct.unpack_from("<II", text)
                text = text[8:]
            shown += text
        return shown
