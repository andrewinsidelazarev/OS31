"""Плата в настоящей сети Wi-Fi: сколько длится рукопожатие TLS и как быстро идут данные.

На плате — обычная ОС с программой tlsspeed (папка air). Сервер TLS — OpenSSL на этом ПК: плата приходит к нему сама.
  build.ps1 -Extra <копия папки air в пути без пробелов> -Flash
  python air.py <адрес платы> [КБ] [сколько раз]          python air.py <адрес платы> --sites имя …
Сертификат ПК плате на время проверки добавляется и потом забывается.
"""
import socket
import ssl
import statistics
import sys
import threading

import certificates

PATTERN = b"".join(bytes(((i * 7 + (i >> 8) * 13 + (i >> 16)) & 255) for i in range(block << 16, (block + 1) << 16)) for block in range(8))


def pattern(at: int, size: int) -> bytes:
    """Восемь блоков по 64 КБ, а дальше — те же, со сдвигом: полный узор повторяется через 16 МБ."""
    return bytes((i * 7 + (i >> 8) * 13 + (i >> 16)) & 255 for i in range(at, at + size)) if at + size > len(PATTERN) else PATTERN[at:at + size]


def order(board: str, line: str, data: bytes = b"") -> str:
    with socket.create_connection((board, 5002), 10) as link:
        link.settimeout(90)
        link.sendall(line.encode() + b"\n" + data)
        came = b""
        while part := link.recv(4096):
            came += part
        return came.decode().strip()


def ourselves(board: str) -> str:
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
        probe.connect((board, 5002))
        return probe.getsockname()[0]


class TlsServer:
    def __init__(self, certificate: str, version: ssl.TLSVersion, ciphers: str | None, down: int, up: int) -> None:
        self.context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        folder = certificates.folder() / certificate
        self.context.load_cert_chain(folder / "cert.pem", folder / "key.pem")
        self.context.minimum_version = self.context.maximum_version = version
        if ciphers == "client":                                                         # пусть выбирает плата
            self.context.options &= ~ssl.OP_CIPHER_SERVER_PREFERENCE
        elif ciphers:
            self.context.set_ciphers(ciphers)
        self.down, self.up, self.errors = down, up, []
        self.door = socket.create_server(("0.0.0.0", 0))
        self.port = self.door.getsockname()[1]
        threading.Thread(target=self.run, daemon=True).start()

    def run(self) -> None:
        while True:
            try:
                link, _ = self.door.accept()
            except OSError:
                return
            try:
                with self.context.wrap_socket(link, server_side=True) as tls:
                    tls.settimeout(60)
                    for at in range(0, self.down, 65536):
                        tls.sendall(pattern(at, min(65536, self.down - at)))
                    came = bytearray()
                    while self.up and (part := tls.recv(65536)):
                        came += part
                    if self.up and bytes(came) != b"".join(pattern(at, min(65536, self.up - at)) for at in range(0, self.up, 65536)):
                        self.errors.append(f"от платы пришло не то: {len(came)} байт")
                    if self.up:
                        tls.sendall(b".")
                    elif not self.down:
                        tls.recv(1)
            except (ssl.SSLError, OSError) as error:
                if self.down or self.up:
                    self.errors.append(repr(error))


def numbers(answer: str) -> dict:
    words = answer.split()
    if words[0] != "ok":
        raise RuntimeError(answer)
    out = {"version": {"303": "1.2", "304": "1.3"}[words[1]], "suite": words[2]}
    names = iter(words[3:])
    for name in names:
        value = int(next(names))
        out["up_ms" if name == "ms" and "up" in out else "down_ms" if name == "ms" else name] = value
    return out


def main() -> int:
    board = sys.argv[1]
    if "--sites" in sys.argv:
        for name in sys.argv[sys.argv.index("--sites") + 1:]:
            print(f"{name:28} {order(board, f'C {name} 443 0 0')}")
        return 0
    size, turns = int(sys.argv[2] if len(sys.argv) > 2 else 512) << 10, int(sys.argv[3] if len(sys.argv) > 3 else 3)
    me, wrong = ourselves(board), 0
    v12, v13 = ssl.TLSVersion.TLSv1_2, ssl.TLSVersion.TLSv1_3
    for certificate in ("good", "rsa"):
        der = ssl.PEM_cert_to_DER_cert(certificates.pem(certificate).decode())
        assert order(board, f"T {me} {len(der)}", der) == "ok"
        kinds = [(v13, "client"), (v13, None), (v12, "CHACHA20"), (v12, "AESGCM+AES128"), (v12, "AESGCM+AES256")] if certificate == "good" else [(v13, "client"), (v12, "AESGCM+AES128")]
        for version, ciphers in kinds:
            server = TlsServer(certificate, version, ciphers, size, size)
            runs = [numbers(order(board, f"C {me} {server.port} {size} {size}")) for _ in range(turns)]
            first, again = runs[0], runs[1:]
            wrong += sum(r["down"] != size or r["up"] != size or r["wrong"] for r in runs) + len(server.errors)
            speed = lambda what: statistics.median(size / 1024 / max(1, r[what]) * 1000 for r in runs)  # noqa: E731,B023
            print(f"TLS {first['version']} {certificate:5} {first['suite']:46} рукопожатие {first['connect']:4} мс, повторное {statistics.median(r['connect'] for r in again) if again else 0:4.0f} мс; "
                  f"на плату {speed('down_ms'):5.0f} КБ/с, с платы {speed('up_ms'):5.0f} КБ/с {' '.join(server.errors)}")
            server.door.close()
        assert order(board, f"F {me}") == "ok"
    print("всё верно" if not wrong else f"ОШИБОК {wrong}")
    return wrong


if __name__ == "__main__":
    sys.exit(main())
