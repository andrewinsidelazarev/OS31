"""Разговор с платой по домашней сети. NetLine — линия консоли: та же, что по кабелю USB, но плата стоит где угодно в этой сети. Клавиатура и
мышь — рядом, в hands.py.

Знакомство, шифр и печать описаны в modules/common/guest.rs, сама консоль — в modules/netserial/src/lib.rs. Код платы — тот же, что для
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

def sign(code: str, what: str, purpose: str, board: str, ours: str) -> bytes:
    return hmac.digest(code.encode(), f"VDAC4 OS {what} {purpose}\n{board}\n{ours}\n".encode(), "sha256")


class Way:
    """Одно направление: шифр, печать и номер кадра."""

    def __init__(self, code: str, what: str, name: str, board: str, ours: str) -> None:
        self.cipher, self.seal = (sign(code, what, f"{name} {part}", board, ours) for part in ("cipher", "seal"))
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


class Talk:
    """Разговор с одной из служб платы. Связь пропала — OSError."""
    WHAT, PORT = "", 0                                                                  # к кому пришли

    def __init__(self, address: str, code: str, port: int = 0) -> None:
        self.name = self.address = address
        self.code, self.port = "".join(filter(str.isalnum, code)).upper(), port or self.PORT
        self.socket, self.waiting = None, b""
        self.sending = threading.Lock()                                                 # слова и «я здесь» шлют разные потоки

    def open(self) -> None:
        self.socket, self.waiting = socket.create_connection((self.address, self.port), 4), b""
        try:
            self.meet()
        except BaseException:                                                           # не познакомились — разговора нет
            Talk.close(self)
            raise

    def meet(self) -> None:
        self.socket.settimeout(12)
        self.socket.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        hello = {}
        while line := self.greeting():
            word, _, value = line.partition(" ")
            hello[word] = value
            if word == "error":
                raise Refused(value)
        board, ours = hello["nonce"], secrets.token_hex(32)
        self.socket.sendall(f"open {ours} {sign(self.code, self.WHAT, 'open', board, ours).hex()}\n".encode())
        word, _, value = self.line().partition(" ")
        if word != "welcome":
            raise Refused(value)
        if not hmac.compare_digest(value, sign(self.code, self.WHAT, "welcome", board, ours).hex()):
            raise Refused("this is not your board: it does not know the code")
        self.out, self.into = (Way(self.code, self.WHAT, name, board, ours) for name in ("to board", "from board"))
        self.said = self.heard = time.monotonic()

    def close(self) -> None:
        if self.socket:
            self.socket.close()
        self.socket = None

    def greeting(self) -> str:
        """Плата говорит с одним компьютером. Занята другим — связь открылась, а слов нет."""
        try:
            return self.line()
        except TimeoutError:
            raise Refused("the board is already talking to another computer or to another window here; close that one first") from None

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

    def frames(self, wait: float = 0.05) -> list[tuple[int, bytes]]:
        """Кадры, которые пришли; ждёт недолго."""
        now = time.monotonic()
        if now - self.said > 4:
            self.send(ALIVE, b"")
        if now - self.heard > 15:
            raise OSError("the board is silent")
        if not select.select([self.socket], [], [], wait)[0]:
            return []
        part = self.socket.recv(65536)
        if not part:
            raise OSError("the board has closed the connection")
        self.waiting += part
        self.heard = now
        found = []
        while len(self.waiting) >= 3:
            kind, size = struct.unpack_from("<BH", self.waiting)
            end = 3 + size + SEAL
            if len(self.waiting) < end:
                break
            found.append((kind, self.into.open(self.waiting[:3], self.waiting[3:3 + size], self.waiting[3 + size:end])))
            self.waiting = self.waiting[end:]
        return found


class NetLine(Talk):
    """Консоль платы в сети. read() — что она сказала, write() — что набрал человек."""
    WHAT, PORT = "console", 5078

    def __init__(self, address: str, code: str, journal: tuple = NEW_ONLY, port: int = 0) -> None:
        super().__init__(address, code, port)
        self.place = journal                                                            # где остановились в журнале: после обрыва продолжим отсюда

    def open(self) -> None:
        super().open()
        self.send(JOURNAL, struct.pack("<II", *self.place))

    def write(self, text: bytes) -> None:
        for at in range(0, len(text), FRAME):
            self.send(TEXT, text[at:at + FRAME])

    def read(self) -> bytes:
        """Всё, что пришло; ждёт недолго."""
        shown = b""
        for kind, text in self.frames():
            if kind == JOURNAL:
                self.place = struct.unpack_from("<II", text)
                text = text[8:]
            shown += text if kind in (TEXT, JOURNAL) else b""
        return shown
