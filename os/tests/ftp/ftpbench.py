"""Клиент FTP для проверок: обычный ftplib и рядом — разговор по строкам."""
import ftplib
import io
import socket
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "host"))

from sharebench import (ABI, F, NOW, PASSWORD, USER, Module, ShareTest, advance, host, images, text_time)   # noqa: E402,F401


class Raw:
    """Одно управляющее соединение, строка за строкой."""

    def __init__(self, port: int, login: bool = True, user: str = USER, password: str = PASSWORD, source: str = "127.0.0.1") -> None:
        self.socket = socket.create_connection(("127.0.0.1", port), timeout=30, source_address=(source, 0))
        self.file = self.socket.makefile("rb")
        self.hello = self.answer()
        if login:
            assert self.ask("USER " + user).startswith(b"331")
            assert self.ask("PASS " + password).startswith(b"230")

    def say(self, line: str | bytes) -> None:
        self.socket.sendall((line.encode() if isinstance(line, str) else line) + b"\r\n")

    def answer(self) -> bytes:
        line = whole = self.file.readline()
        while line[3:4] == b"-" or (whole != line and not line[:4].strip().isdigit()):
            line = self.file.readline()
            whole += line
            if not line:
                break
        return whole

    def ask(self, line: str | bytes) -> bytes:
        self.say(line)
        return self.answer()

    def passive(self) -> socket.socket:
        text = self.ask("EPSV")
        return socket.create_connection(("127.0.0.1", int(text.split(b"|||")[1].split(b"|")[0])), timeout=30)

    def take(self, line: str | bytes) -> bytes:
        """Команда, чей ответ идёт вторым соединением."""
        with self.passive() as data:
            first = self.ask(line)
            assert first.startswith(b"150"), first
            out = b"".join(iter(lambda: data.recv(65536), b""))
        last = self.answer()
        assert last.startswith(b"226"), last
        return out

    def close(self) -> None:
        self.file.close()
        self.socket.close()


class FtpTest(ShareTest):
    module, port = "ftp", 21

    def raw(self, **more) -> Raw:
        client = Raw(self.net.ports[21], **more)
        self.addCleanup(client.close)
        return client

    def ftp(self, encoding: str = "utf-8", active: bool = False) -> ftplib.FTP:
        client = ftplib.FTP(encoding=encoding, timeout=30)
        client.connect("127.0.0.1", self.net.ports[21])
        client.login(USER, PASSWORD)
        if encoding == "utf-8":
            client.sendcmd("OPTS UTF8 ON")
        client.set_pasv(not active)
        self.addCleanup(client.close)
        return client

    def fetch(self, client: ftplib.FTP, path: str, rest: int | None = None) -> bytes:
        out = io.BytesIO()
        client.retrbinary("RETR " + path, out.write, rest=rest)
        return out.getvalue()

    def refused(self, code: str, function, *args) -> None:
        with self.assertRaises(ftplib.Error) as caught:
            function(*args)
        self.assertTrue(str(caught.exception).startswith(code), caught.exception)
