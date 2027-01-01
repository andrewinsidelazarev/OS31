"""Стенд службы tls: сама служба на ядре-заменителе, под ней — управляемая сеть, а на том конце — TLS из Python (OpenSSL)."""
import ssl
import struct
import sys
import threading
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "host")]

import certificates                                                                     # noqa: E402
import host                                                                             # noqa: E402
from fakes import Clock, Crypto, Files                                                          # noqa: E402
from host import ABI, FOREVER, Client, Module, OsError, Service, advance                # noqa: E402,F401

N = {name[4:]: value for name, value in ABI.items() if name.startswith("NET_")}
T = {name[4:]: value for name, value in ABI.items() if name.startswith("TLS_")}
E = {name[5:]: value for name, value in ABI.items() if name.startswith("OS_E_")}


class Server:
    """Сервер TLS на одном соединении. Байты ему приносит и уносит Net."""

    def __init__(self, context: ssl.SSLContext | None) -> None:
        self.incoming, self.outgoing = ssl.MemoryBIO(), ssl.MemoryBIO()
        self.tls = context.wrap_bio(self.incoming, self.outgoing, server_side=True) if context else None
        self.shaken, self.error, self.received, self.closed, self.raw = False, None, b"", False, b""
        self.cut = False                                                                # клиент закрыл TCP
        self.changed = threading.Condition(threading.RLock())

    def step(self) -> None:
        if not self.tls or self.error:
            return
        try:
            if not self.shaken:
                self.tls.do_handshake()
                self.shaken = True
            while not self.closed:
                part = self.tls.read(65536)
                if not part:
                    self.closed = True
                self.received += part
        except ssl.SSLWantReadError:
            pass
        except ssl.SSLZeroReturnError:
            self.closed = True
        except ssl.SSLError as error:
            self.error = error

    def feed(self, data: bytes) -> None:
        with self.changed:
            self.raw += data
            self.incoming.write(data)
            self.step()
            self.changed.notify_all()

    def wait(self, ready, timeout: float = 20) -> None:
        with self.changed:
            if not self.changed.wait_for(ready, timeout):
                raise TimeoutError(f"сервер не дождался; ошибка: {self.error}")

    def receive(self, size: int) -> bytes:
        self.wait(lambda: len(self.received) >= size or self.closed or self.error)
        with self.changed:
            out, self.received = self.received[:size], self.received[size:]
            return out


class Net(Service):
    """Служба net: каждое соединение попадает к серверу, которого сделает choose(имя, порт)."""

    def __init__(self, choose) -> None:
        self.choose, self.sockets, self.next, self.lock = choose, {}, 100, threading.RLock()
        self.room = None                                                                # сколько байтов от клиента ещё возьмём; None — все
        self.spoil = lambda data: data                                                  # что делает с данными сервера дорога
        self.piece = 1 << 20                                                            # больше этого за раз не отдаём
        self.names = []
        super().__init__("net", "net", self.answer)

    class Socket:
        def __init__(self) -> None:
            self.server, self.inbox, self.ended, self.failure, self.watch, self.told, self.state, self.finished, self.set = None, b"", False, 0, None, 0, "new", False, {}

    def last(self) -> "Net.Socket":
        return self.sockets[max(self.sockets)]

    def mask(self, s) -> int:
        if s.failure:
            return 7
        ready = N["CAN_RECEIVE"] if s.inbox or s.ended else 0
        return ready | (N["CAN_SEND"] if s.state == "open" and self.room != 0 and not s.finished else 0)

    def tell(self) -> None:
        for number, s in list(self.sockets.items()):
            if s.server and s.server.tls:
                s.inbox += self.spoil(s.server.outgoing.read()) if s.server.outgoing.pending else b""
            if s.watch:
                mask = self.mask(s) & (s.watch[1] | N["FAILED"])
                if mask & ~s.told:
                    assert self.post(s.watch[0], N["SOCKET"], number, mask) == 0
                s.told = mask

    # ---- Чем управляет проверка ----

    def reply_from(self, server: Server, data: bytes, size: int = 16384) -> None:
        with self.lock:
            for at in range(0, len(data), size):
                server.tls.write(data[at:at + size])
            self.tell()

    def goodbye(self, server: Server, cut: bool = True) -> None:
        with self.lock:
            try:
                server.tls.unwrap()
            except ssl.SSLWantReadError:
                pass
            self.tell()
            if cut:
                self.hang_up(server)

    def hang_up(self, server: Server) -> None:
        with self.lock:
            next(s for s in self.sockets.values() if s.server is server).ended = True
            self.tell()

    def fail(self, server: Server, why: str) -> None:
        with self.lock:
            next(s for s in self.sockets.values() if s.server is server).failure = N["E_" + why]
            self.tell()

    def set_room(self, room: int | None) -> None:
        with self.lock:
            self.room = room
            self.tell()

    def connected(self, number: int) -> None:
        with self.lock:
            self.sockets[number].state = "open"
            self.tell()

    # ---- Что видит служба tls ----

    def answer(self, request, data):
        with self.lock:
            out = self.work(request, data)
            self.tell()
            return out

    def work(self, request, data):
        code, arg = request.code, request.arg
        if code == N["OPEN"]:
            self.next += 1
            self.sockets[self.next] = self.Socket()
            return 0, (self.next,), b""
        s = self.sockets.get(arg[0])
        if s is None:
            return E["BAD_HANDLE"], (), b""
        if code == N["CLOSE"]:
            if s.server:
                with s.server.changed:
                    s.server.cut = True
                    s.server.changed.notify_all()
            del self.sockets[arg[0]]
            if s.watch:
                self.close(s.watch[0])
        elif code == N["WATCH"]:
            s.watch = request.passed, arg[1]
        elif code == N["SET"]:
            s.set[arg[1]] = arg[2]
        elif code == N["ADDRESS"]:
            return 0, (), bytes([10, 0, 0, 5]) + bytes(12) + struct.pack("<HH", 443, 4)
        elif code == N["CONNECT_TO"]:
            if s.failure:
                return E["IO"], (s.failure,), b""
            if s.state == "open":
                return E["EXISTS"], (), b""
            if s.state == "new":
                self.names.append((data.decode(), arg[2]))
                s.server = self.choose(data.decode(), arg[2])
                if isinstance(s.server, str):
                    s.failure, s.server = N["E_" + s.server], None
                    if s.failure == N["E_FORBIDDEN"]:                                   # человек не пускает: ответ сразу, и в нём — чего не хватило
                        return E["IO"], (s.failure, N["ACCESS_ALL"]), b""
                    return E["TIMEOUT"], (), b""
                s.state = "dialing" if s.server and getattr(s.server, "slow", False) else "open"
            return E["TIMEOUT"], (), b""
        elif code == N["SEND"]:
            if s.failure:
                return E["IO"], (s.failure,), b""
            assert not s.finished
            size = len(data) if self.room is None else min(self.room, len(data))
            if not size:
                return E["TIMEOUT"], (), b""
            if self.room is not None:
                self.room -= size
            s.server.feed(data[:size])
            return 0, (size,), b""
        elif code == N["RECEIVE"]:
            if s.inbox:
                size = min(len(s.inbox), request.out_size, self.piece)
                part, s.inbox = s.inbox[:size], s.inbox[size:]
                return 0, (size,), part
            if s.failure:
                return E["IO"], (s.failure,), b""
            return (0, (0,), b"") if s.ended else (E["TIMEOUT"], (), b"")
        elif code == N["FINISH"]:
            s.finished = True
        else:
            return E["NO_OPERATION"], (), b""
        return 0, (), b""


class App(Client):
    """Программа со своей связью со службой tls."""

    def __init__(self, rights: str = "net tls.trust", name: str = "app") -> None:
        super().__init__(name, host.PROGRAM, rights)
        self.tls = self.open("tls")

    def do(self, name: str, *args, **more) -> tuple[list, bytes]:
        return self.call(self.tls, T[name] if name in T else N[name], *args, timeout=FOREVER, **more)

    def socket(self) -> int:
        return self.do("OPEN", N["TCP"])[0][0]

    def dial(self, number: int, name: str = "shop.org", port: int = 443, ms: int = 20000) -> None:
        self.do("CONNECT_TO", number, ms, port, data=name.encode())

    def connect(self, name: str = "shop.org", port: int = 443, ms: int = 20000) -> int:
        number = self.socket()
        self.dial(number, name, port, ms)
        return number

    def send(self, number: int, data: bytes, ms: int = 20000) -> int:
        return self.do("SEND", number, ms, data=data)[0][0]

    def receive_some(self, number: int, room: int = 65536, ms: int = 20000, flags: int = 0) -> bytes:
        ret, data = self.do("RECEIVE", number, ms, flags, room=room)
        assert ret[0] == len(data)
        return data

    def receive_all(self, number: int, size: int | None = None) -> bytes:
        out = b""
        while size is None or len(out) < size:
            part = self.receive_some(number, 65536 if size is None else min(65536, size - len(out)))
            if not part:
                break
            out += part
        return out

    def ready(self, wants: list, ms: int = 0) -> list:
        return list(struct.unpack(f"<{len(wants)}I", self.do("READY", ms, data=b"".join(struct.pack("<II", *w) for w in wants), room=4 * len(wants))[1]))

    def info(self, number: int) -> dict:
        version, suite, name, resumed, took = struct.unpack("<II60sII", self.do("INFO", number, room=76)[1])
        return {"version": version, "suite": suite, "name": name.split(b"\0")[0].decode(), "resumed": resumed, "took": took}

    def presented(self, number: int) -> bytes:
        return self.do("PRESENTED", number, room=16384)[1]

    @staticmethod
    def certificate(data: bytes) -> dict:
        print_, flags, start, end, name, issuer, server = struct.unpack("<32s3I100s100s256s", data)
        text = lambda part: part.split(b"\0")[0].decode()                               # noqa: E731
        return {"print": print_, "flags": flags, "from": start, "until": end, "name": text(name), "issuer": text(issuer), "host": text(server)}

    def look(self, data: bytes) -> dict:
        return self.certificate(self.do("LOOK", data=data, room=500)[1])

    def trust(self, data: bytes, name: str = "") -> dict:
        return self.certificate(self.do("TRUST", data=name.encode() + b"\0" + data, room=500)[1])

    def distrust(self, print_: bytes, name: str = "") -> None:
        self.do("DISTRUST", data=name.encode() + b"\0" + print_)

    def list(self) -> list:
        out = []
        while True:
            try:
                out.append(self.certificate(self.do("LIST", len(out), room=500)[1]))
            except OsError as error:
                if error.status != E["NOT_FOUND"]:
                    raise
                return out


class TlsTest(unittest.TestCase):
    """Общая обстановка: служба tls, под ней сеть, часы идут, центр root — добавлен пользователем."""
    now = certificates.NOW
    trusted = ("root",)
    hardware = None                                                                     # чем болен драйвер crypto; None — его нет, "" — здоров

    def setUp(self) -> None:
        self.certificate, self.versions, self.context_changes = "good", None, lambda context: None
        self.contexts, self.servers = {}, []
        self.clock, self.files, self.net = Clock(self.now), Files(), Net(lambda name, port: self.serve(name, port))
        self.crypto = None if self.hardware is None else Crypto(self.hardware)
        self.module = Module("tls")
        self.apps = []
        self.app = self.make_app()
        for name in self.trusted:
            self.app.trust(certificates.pem(name))

    def tearDown(self) -> None:
        print(*host.journal(), sep="\n")
        for part in [*self.apps, self.module, self.net, self.files, self.clock, *filter(None, (self.crypto,))]:
            part.stop()

    def make_app(self, **more) -> App:
        app = App(**more)
        self.apps.append(app)
        return app

    def context(self) -> ssl.SSLContext:
        """Настройки сервера — одни на все соединения: иначе он не узнает собственных билетов."""
        key = self.certificate, self.versions
        if key not in self.contexts:
            context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            folder = certificates.folder() / self.certificate
            if self.certificate in ("weak", "old-hash"):
                context.set_ciphers("ALL:@SECLEVEL=0")
            context.load_cert_chain(folder / "cert.pem", folder / "key.pem")
            if self.versions == ssl.TLSVersion.TLSv1_1:
                context.minimum_version = ssl.TLSVersion.TLSv1
            if self.versions:
                context.minimum_version = context.maximum_version = self.versions
            self.context_changes(context)
            self.contexts[key] = context
        return self.contexts[key]

    def serve(self, name: str, port: int):
        self.servers.append(Server(self.context()))
        return self.servers[-1]

    def refused(self, status: str, why: str | None, action, *args, **more) -> OsError:
        with self.assertRaises(OsError) as caught:
            action(*args, **more)
        names = {value: name for name, value in [*((n, v) for n, v in N.items() if n.startswith("E_")), *((n, v) for n, v in T.items() if n.startswith("E_"))]}
        self.assertEqual((host.ERRORS.get(caught.exception.status), names.get(caught.exception.ret[0]) if why else None), ("OS_E_" + status, "E_" + why if why else None))
        return caught.exception

    def pair(self, **more) -> tuple[int, Server]:
        number = self.app.connect(**more)
        return number, self.servers[-1]

    @staticmethod
    def aside(action, *args) -> "Aside":
        return Aside(action, *args)

    def wait_for(self, ready, timeout: float = 20, text: str = "не дождались") -> None:
        end = time.time() + timeout
        while not ready():
            if time.time() > end:
                self.fail(text)
            time.sleep(0.005)


class Aside(threading.Thread):
    """Сделать в другом потоке; result() вернёт итог или ту же ошибку."""

    def __init__(self, action, *args) -> None:
        super().__init__(daemon=True)
        self.action, self.args, self.value, self.error = action, args, None, None
        self.start()

    def run(self) -> None:
        try:
            self.value = self.action(*self.args)
        except Exception as error:                                                      # noqa: BLE001
            self.error = error

    def result(self, timeout: float = 60):
        self.join(timeout)
        if self.is_alive():
            raise TimeoutError("другой поток не закончил")
        if self.error:
            raise self.error
        return self.value
