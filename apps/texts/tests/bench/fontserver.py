"""Сервер шрифтов на этом ПК: раздаёт файлы так быстро или медленно, как нужно проверке, и умеет ломаться."""
import hashlib
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class FontServer:
    def __init__(self) -> None:
        self.files: dict[str, bytes] = {}
        self.moved: dict[str, str] = {}                                                 # путь → куда он переехал
        self.asked: list[str] = []
        self.most = None                                                                # больше стольких байтов файла пока не отдавать: качается и ждёт
        self.cut = False                                                                # оборвать связь там, где остановились
        server = self

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self) -> None:                                                   # noqa: N802
                server.asked.append(self.path)
                try:
                    server.serve(self)
                except OSError:
                    pass                                                                # программа бросила качать
                self.close_connection = True

            def log_message(self, *_args) -> None:
                pass

        self.http = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.http.daemon_threads = True
        self.port = self.http.server_address[1]
        threading.Thread(target=self.http.serve_forever, kwargs={"poll_interval": 0.02}, daemon=True).start()

    def stop(self) -> None:
        self.cut = True
        self.http.shutdown()
        self.http.server_close()

    def line(self, word: str, name: str, data: bytes, size: int = 0, told: bytes = b"") -> str:
        """Положить файл и дать его строку для каталога; size и told — соврать о размере и содержимом."""
        self.files[f"/{name}"] = data
        return f"{word} http://127.0.0.1:{self.port}/{name} {size or len(data)} {hashlib.sha256(told or data).hexdigest()}"

    def serve(self, who: BaseHTTPRequestHandler) -> None:
        if who.path in self.moved:
            who.wfile.write(f"HTTP/1.1 302 Found\r\nLocation: {self.moved[who.path]}\r\nContent-Length: 0\r\n\r\n".encode())
            return
        data = self.files.get(who.path)
        if data is None:
            who.wfile.write(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
            return
        who.wfile.write(f"HTTP/1.1 200 OK\r\nContent-Length: {len(data)}\r\n\r\n".encode())
        at = 0
        while at < len(data):
            most = len(data) if self.most is None else min(self.most, len(data))
            if at >= most:
                if self.cut:
                    return
                time.sleep(0.01)
                continue
            piece = data[at:min(at + 16384, most)]
            who.wfile.write(piece)
            at += len(piece)
