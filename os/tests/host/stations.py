"""Радиостанция на этом ПК: настоящий сервер, который передаёт MP3 по кругу и не кончается.

Эфир идёт сам по себе, слушают его или нет: `place` — где он сейчас. Новому слушателю станция сначала отдаёт немного прошлого (`burst`) — так
делают и настоящие, — а дальше передаёт с той же скоростью, с какой звучит.
"""
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class Station:
    def __init__(self, data: bytes, bitrate: int = 128, speed: float = 1, mime: str = "audio/mpeg", name: str | bytes = "Радио «Берег»", step: int = 4000, burst: float = 2) -> None:
        """burst — секунды звука; step — через сколько байтов вставлять название песни; speed — во сколько раз быстрее настоящего времени."""
        self.data, self.pace, self.mime, self.step = data, bitrate * 125 * speed, mime, step
        self.name = name.encode() if isinstance(name, str) else name
        self.burst = int(burst * bitrate * 125)
        self.title: str | bytes = "Тихая орбита - Море после шести"
        self.art = ""                                                                   # адрес обложки или сайта — что станция напишет в StreamUrl
        self.begun = time.monotonic() - self.burst / self.pace                          # в эфире давно: запас есть уже для первого слушателя
        self.asked, self.lines, self.now, self.silent, self.closed = [], [], 0, False, False
        self.answers = {}                                                               # путь → (число, строки ответа, содержимое) или то, что их сделает из запроса: всё, кроме самого эфира
        self.most = 0                                                                   # больше стольких байтов за одно соединение не отдавать; 0 — сколько угодно
        station = self

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self) -> None:                                                   # noqa: N802 — так его зовёт http.server
                station.asked.append(self.path)
                station.lines.append(dict(self.headers))
                try:
                    station.serve(self)
                except OSError:
                    pass                                                                # слушатель ушёл
                self.close_connection = True

            def log_message(self, *_args) -> None:
                pass

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        self.port = self.server.server_address[1]
        threading.Thread(target=self.server.serve_forever, kwargs={"poll_interval": 0.02}, daemon=True).start()

    def stop(self) -> None:
        self.closed = True
        self.server.shutdown()
        self.server.server_close()

    def url(self, path: str = "/live", host: str = "") -> str:
        return f"http://{host or f'127.0.0.1:{self.port}'}{path}"

    def file(self, path: str, data: bytes, name: str = "", mime: str = "application/octet-stream") -> str:
        """Положить файл на сайт. `name` — как его назовёт сервер; пусто — никак. Ответ — ссылка на него."""
        lines = {"Content-Type": mime, "Content-Length": len(data)} | ({"Content-Disposition": f'attachment; filename="{name}"'} if name else {})
        self.answers[path] = (200, lines, data)
        return self.url(path)

    def place(self) -> int:
        return int((time.monotonic() - self.begun) * self.pace)

    def cut(self) -> None:
        """Оборвать всех слушателей."""
        self.now += 1

    def note(self) -> bytes:
        title = self.title.encode() if isinstance(self.title, str) else self.title
        text = b"StreamTitle='" + title + b"';StreamUrl='" + self.art.encode() + b"';"
        size = (len(text) + 15) // 16
        return bytes([size]) + text.ljust(size * 16, b"\0")

    def serve(self, who: BaseHTTPRequestHandler) -> None:
        if who.path in self.answers:
            answer = self.answers[who.path]
            status, lines, body = answer(who) if callable(answer) else answer
            head = f"HTTP/1.1 {status} X\r\n" + "".join(f"{name}: {value}\r\n" for name, value in lines.items())
            who.wfile.write(head.encode() + b"\r\n" + body)
            return
        self.air(who)

    def air(self, who: BaseHTTPRequestHandler) -> None:
        """Сам эфир."""
        chunked, marked = who.path == "/chunked", self.step and who.headers.get("Icy-MetaData") == "1"
        first = "ICY 200 OK" if who.path == "/old" else "HTTP/1.1 200 OK"
        head = f"{first}\r\n".encode() + (f"Content-Type: {self.mime}\r\n".encode() if self.mime else b"") + b"icy-name: " + self.name + b"\r\n"
        head += (b"Transfer-Encoding: chunked\r\n" if chunked else b"") + (f"icy-metaint: {self.step}\r\n".encode() if marked else b"") + b"\r\n"
        who.wfile.write(head)
        mine, given, at, sent = self.now, 0, max(self.place() - self.burst, 0), None
        while mine == self.now and not self.closed:
            ready = self.place() - at
            if ready <= 0 or self.silent:
                time.sleep(0.005)
                continue
            part = min(ready, 1400, self.step - given % self.step if marked else 1400)
            piece = self.piece(at, part)
            at, given = at + part, given + part
            if marked and given % self.step == 0:
                title = self.note()
                piece += b"\0" if title == sent else title
                sent = title
            who.wfile.write(b"%x\r\n%s\r\n" % (len(piece), piece) if chunked else piece)
            if self.most and given >= self.most:
                return

    def piece(self, at: int, size: int) -> bytes:
        at %= len(self.data)
        piece = self.data[at:at + size]
        return piece if len(piece) == size else piece + self.piece(0, size - len(piece))
