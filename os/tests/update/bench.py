"""Стенд службы update: служба на ядре-заменителе, две копии ОС в памяти, сеть — настоящие сокеты Windows на 127.0.0.1, сервер с выпусками — на Python."""
import hashlib
import hmac
import queue
import re
import select
import socket
import struct
import sys
import threading
import time
import unittest
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "host"), str(HERE.parent / "screen")]

import host                                                                             # noqa: E402
from fakes import Files, Settings                                                       # noqa: E402
from host import ABI, Client, Module, OsError, Service, advance                         # noqa: E402,F401
from nor import samples                                                                 # noqa: E402

N = {name[4:]: value for name, value in ABI.items() if name.startswith("NET_")}
U = {name[7:]: value for name, value in ABI.items() if name.startswith("UPDATE_")}
S = {name[6:]: value for name, value in ABI.items() if name.startswith("SLOTS_")}
E = {name[5:]: value for name, value in ABI.items() if name.startswith("OS_E_")}
STATE = struct.Struct("<IIIiII120s24sIII24sII24s120sI")
STATE_NAMES = "phase done total status why more text version build other_build other_state other_version last last_build last_version last_text placed".split()
MODULES, KERNEL = S["MODULES"], S["KERNEL"]
RUNNING, FAILED, WAITING = ABI["OS_MODULE_RUNNING"], ABI["OS_MODULE_FAILED"], ABI["OS_MODULE_WAITING"]


# ---- Выпуск ----

def make_parts(version: str, seed: int, modules: int = 90000, kernel: int = 70001) -> tuple[bytes, bytes, int]:
    """Пакет модулей и ядро: внутри — что попало, но своё у каждой сборки."""
    fill = lambda size, salt: b"".join(hashlib.sha256(struct.pack("<III", seed, salt, i)).digest() for i in range(size // 32 + 1))[:size]   # noqa: E731
    core = b"\xE9" + fill(kernel - 1, 1)
    body = fill(modules - 48, 2)
    build = zlib.crc32(core + body)
    return struct.pack("<8sIII24sI", b"OSMODS2\0", 1, modules, 0, version.encode(), build) + body, core, build


def system_part(files: dict) -> bytes:
    """Часть system: файлы для диска ОС (abi/release.h). files — путь от корня /sys → содержимое."""
    body = b"".join(struct.pack("<II", len(path.encode()), len(data)) + path.encode() + data for path, data in files.items())
    return struct.pack("<8sI", b"OSFILES\0", len(files)) + body


def make_release(version: str = "0.3.0", seed: int = 3, chip: bytes = b"esp32s31", layout: int = 1, format: int = 1, extra: bytes = b"", spoil: str = "", system: bytes = b"",
                 **sizes) -> bytes:
    modules, kernel, build = make_parts(version, seed, **sizes)
    parts = [(b"modules", modules), *([(b"future", extra)] if extra else []), *([(b"system", system)] if system else []), (b"kernel", kernel)]
    if spoil == "twice":
        parts.append((b"kernel", kernel))
    if spoil == "alone":
        parts = parts[:-1]
    table = b"".join(struct.pack("<16sI32s", name, len(body), hashlib.sha256(body).digest()) for name, body in parts)
    head = (struct.pack("<8sII12s24sII", b"VDAC4OS\0", format, layout, chip, version.encode(), build, len(parts)) + table).ljust(508, b"\0")
    return head + struct.pack("<I", zlib.crc32(head) ^ (spoil == "head")) + b"".join(body for _, body in parts)


# ---- Две копии ОС ----

class Copy:
    def __init__(self, version: str = "", seed: int = 0, state: int = 0) -> None:
        self.part, self.state = [b"", b""], state
        if version:
            self.part[MODULES], self.part[KERNEL], _ = make_parts(version, seed)

    def info(self) -> tuple[bytes, int]:
        return struct.unpack_from("<24sI", self.part[MODULES], 20) if self.part[KERNEL][:1] == b"\xE9" and len(self.part[MODULES]) >= 48 else (b"", 0)


class Slots(Service):
    """Драйвер slots (abi/slots.h) и заодно загрузчик: reboot() решает, какая копия запустится."""
    ROOM = (200000, 100000)

    def __init__(self) -> None:
        self.copies, self.now, self.next = [Copy("0.2.0", 1, S["GOOD"]), Copy()], 0, 0
        self.head, self.reset, self.restarted, self.fail, self.log = b"", S["RESET_POWER"], threading.Event(), "", []
        self.lie = False                                                                # читается не то, что записано
        self.prepared = False
        self.unknown = False                                                            # о рабочей копии ничего не узнать
        super().__init__("slots", "slots", self.answer)

    def reboot(self, reset: str = "ASKED") -> None:
        """Плата перезапустилась. Новую копию загрузчик пробует один раз."""
        running = self.copies[self.now]
        if running.state == S["TRIAL"]:
            running.state = S["REFUSED"]
            self.next = 1 - self.now
        self.now = self.next
        if self.copies[self.now].state == "new":
            self.copies[self.now].state = S["TRIAL"]
        self.reset = S["RESET_" + reset]
        self.restarted.clear()
        self.prepared, self.head = False, b""

    def answer(self, request, data):
        code, arg, other = request.code, request.arg, self.copies[1 - self.now]
        if code != S["INFO"]:
            self.log.append(code)
        if code == S["INFO"]:
            if self.unknown and not arg[0]:
                return E["IO"], (), b""
            copy = self.copies[1 - self.now if arg[0] else self.now]
            version, build = copy.info()
            return 0, (), struct.pack("<24sIIIII", version, build, copy.state if build and copy.state != "new" else S["GOOD"] if build else 0, *self.ROOM, self.reset)
        if self.fail == next(name for name in ("PREPARE", "WRITE", "READ", "SWITCH", "KEEP", "RESTART") if S[name] == code):
            return E["IO"], (), b""
        if code == S["PREPARE"]:
            other.part, other.state, self.head, self.prepared = [b"", b""], 0, b"", True
        elif code == S["WRITE"]:
            part = other.part[arg[0]]
            assert self.prepared and arg[1] == len(part) and arg[1] % 4096 == 0 and data and len(part) + len(data) <= self.ROOM[arg[0]]
            if arg[0] == KERNEL and not part:                                           # начало ядра — последним, при SWITCH
                self.head, data = data[:4096], b"\xFF" * len(data[:4096]) + data[4096:]
            other.part[arg[0]] = part + data
        elif code == S["READ"]:
            whole = other.part[arg[0]]
            if arg[0] == KERNEL:
                whole = self.head + whole[len(self.head):]
            piece = whole[arg[1]:arg[1] + request.out_size]
            return 0, (), piece[:-1] + b"?" if self.lie else piece
        elif code == S["SWITCH"]:
            other.part[KERNEL] = self.head + other.part[KERNEL][len(self.head):]
            self.head = b""
            if not other.info()[1]:
                return E["BAD_MODULE"], (), b""
            other.state, self.next = "new", 1 - self.now
        elif code == S["KEEP"]:
            self.copies[self.now].state = S["GOOD"]
        elif code == S["RESTART"]:
            self.restarted.set()
            return None
        return 0, (), b""


# ---- Сеть ----

class Net(Service):
    """Служба net на сокетах Windows. Порт ОС — на самом деле случайный: ports[5077]."""

    def __init__(self) -> None:
        self.sockets, self.next, self.ports, self.online, self.alive = {}, 1, {}, True, True
        super().__init__("net", "net", self.answer)

    def stop(self, restart: bool = False) -> None:
        self.alive = False
        super().stop(restart)
        for s in self.sockets.values():
            s.close()

    def forget(self) -> None:
        """Служба update закончилась: net закрывает её сокеты."""
        for s in self.sockets.values():
            s.close()
        self.sockets, self.ports = {}, {}

    def later(self, work, request) -> None:
        def run() -> None:
            out = work()
            if self.alive:
                self.reply(request, *out)
        threading.Thread(target=run, daemon=True).start()

    def ready(self, numbers: list, ms: int) -> list:
        """Ждать недолгими шагами: сокет могут закрыть, а стенд — остановить."""
        end = time.time() + ms / 1000
        while self.alive:
            try:
                got = select.select([self.sockets[n] for n in numbers], [], [], 0.02)[0]
            except (OSError, ValueError, KeyError):
                return [N["FAILED"]] * len(numbers)
            if got or time.time() >= end:
                return [N["CAN_RECEIVE"] if self.sockets.get(n) in got else 0 for n in numbers]
        return []

    def answer(self, request, data):
        code, arg = request.code, request.arg
        if code == N["INFO"]:
            if arg[0]:
                return E["NOT_FOUND"], (), b""
            return 0, (), struct.pack("<24s33s6sxI", b"link.wifi", b"vdac4", b"\x02\x11\x22\x33\x44\x55", N["ONLINE"] if self.online else 0).ljust(ABI_NET_INFO, b"\0")
        if code == N["OPEN"]:
            kind = socket.SOCK_STREAM if arg[0] == N["TCP"] else socket.SOCK_DGRAM
            self.sockets[self.next] = socket.socket(socket.AF_INET, kind)
            self.next += 1
            return 0, (self.next - 1,), b""
        if code == N["READY"]:
            wants = [struct.unpack_from("<II", data, at)[0] for at in range(0, len(data), 8)]

            def wait_ready():
                masks = self.ready(wants, arg[0])
                return (0, (), struct.pack(f"<{len(masks)}I", *masks)) if any(masks) else (E["TIMEOUT"], (), b"")
            return self.later(wait_ready, request)
        s = self.sockets.get(arg[0])
        if s is None:
            return E["BAD_HANDLE"], (), b""
        if code == N["CLOSE"]:
            del self.sockets[arg[0]]
            s.close()
        elif code == N["BIND"]:
            s.bind(("127.0.0.1", 0))
            self.ports[arg[1], s.type] = s.getsockname()[1]
        elif code == N["LISTEN"]:
            s.listen(arg[1])
        elif code == N["ACCEPT"]:
            guest, _ = s.accept()
            self.sockets[self.next] = guest
            self.next += 1
            return 0, (self.next - 1,), b""
        elif code == N["SEND"]:
            try:
                s.sendall(data)
            except OSError:
                return E["IO"], (N["E_RESET"],), b""
            return 0, (len(data),), b""
        elif code == N["SEND_TO"]:
            s.sendto(data[20:], (".".join(map(str, data[:4])), struct.unpack_from("<H", data, 16)[0]))
        elif code == N["RECEIVE_FROM"]:
            body, (host_name, port) = s.recvfrom(2000)
            return 0, (len(body),), bytes(map(int, host_name.split("."))) + bytes(12) + struct.pack("<HH", port, 4) + body
        elif code == N["RECEIVE"]:
            def receive():
                if not any(self.ready([arg[0]], arg[1])):
                    return E["TIMEOUT"], (), b""
                try:
                    part = s.recv(request.out_size)
                except OSError:
                    return E["IO"], (N["E_RESET"],), b""
                return 0, (len(part),), part
            return self.later(receive, request)
        return 0, (), b""


ABI_NET_INFO = 100


class Web(Service):
    """Служба tls и сервер за ней. pages: "имя/путь" → (код, тело[, заголовки]) или причина отказа соединиться."""

    def __init__(self) -> None:
        self.pages, self.asked, self.sockets, self.next = {}, [], {}, 1
        self.cut_after = []                                                             # сколько байтов тела отдать, прежде чем связь оборвётся: по одному на ответ
        self.ranges, self.chunked, self.piece = True, False, 5000
        super().__init__("tls", "tls", self.answer)

    def respond(self, name: str, text: str) -> tuple[bytes, bool]:
        path, start = text.split(" ")[1], re.search(r"\r\nRange: bytes=(\d+)-", text)
        self.asked.append((name + path, int(start[1]) if start else 0))
        code, body, *more = self.pages.get(name + path, (404, b"not here"))
        if start and self.ranges and code == 200:
            code, body = (206, body[int(start[1]):]) if int(start[1]) < len(body) else (416, b"")
        cut = self.cut_after.pop(0) if self.cut_after and len(body) > 5000 else None
        head = f"HTTP/1.1 {code} X\r\nserver: test\r\n{''.join(more)}"
        if self.chunked:
            sizes = [1, 700, 40000]
            out, at = b"", 0
            while at < len(body):
                size = sizes[len(out) % 3]
                out += b"%x;note=1\r\n" % len(body[at:at + size]) + body[at:at + size] + b"\r\n"
                at += size
            return (head + "Transfer-Encoding: chunked\r\n\r\n").encode() + out + b"0\r\n\r\n", False
        head = (head + f"Content-LENGTH:  {len(body)}\r\n\r\n").encode()
        return (head + body, False) if cut is None else (head + body[:cut], True)

    def answer(self, request, data):
        code, arg = request.code, request.arg
        if code == N["OPEN"]:
            self.sockets[self.next] = {"name": "", "request": b"", "out": b"", "cut": False}
            self.next += 1
            return 0, (self.next - 1,), b""
        s = self.sockets[arg[0]]
        if code == N["CLOSE"]:
            del self.sockets[arg[0]]
        elif code == N["CONNECT_TO"]:
            s["name"] = data.decode() + ("" if arg[2] == 443 else f":{arg[2]}")
            why = self.pages.get(s["name"])
            if why:
                return E["IO"], (why,), b""
        elif code == N["SEND"]:
            s["request"] += data
            if s["request"].endswith(b"\r\n\r\n"):
                s["out"], s["cut"] = self.respond(s["name"], s["request"].decode())
            return 0, (len(data),), b""
        elif code == N["RECEIVE"]:
            size = min(self.piece, request.out_size)
            part, s["out"] = s["out"][:size], s["out"][size:]
            if not part and s["cut"]:
                return E["IO"], (ABI["TLS_E_CUT"],), b""
            return 0, (len(part),), part
        return 0, (), b""


# ---- Экран ----

class Screen(Service):
    """Служба экрана: принимает ядро для Tang кусками и на последний отвечает, чем всё кончилось."""

    def __init__(self) -> None:
        self.image, self.asked, self.end = b"", 0, (0, ())
        self.slot = None                                                                # что лежит в Tang; None — экран этого не знает
        super().__init__("screen", "screen", self.answer)

    def answer(self, request, data):
        if request.code == ABI["SCREEN_SLOT"]:
            return (E["NOT_FOUND"], (), b"") if self.slot is None else (0, (), struct.pack("<32I", *samples(self.slot)))
        assert request.code == ABI["SCREEN_CORE"]
        place, last = request.arg[0], request.arg[1]
        if not place:
            self.image = b""
        assert place == len(self.image) and len(data or b"") <= ABI["SCREEN_STEPS"]
        self.image += data or b""
        if last:
            self.asked += 1
            if not self.end[0]:
                self.slot = self.image + (self.slot or b"")[len(self.image):]
            return self.end[0], self.end[1], b""
        return 0, (), b""


# ---- Компьютер в сети ----

class Pc:
    """Тот конец разговора: то же, что tools/send.ps1, но умеет и нарушать порядок."""

    def __init__(self, port: int, board: str = "127.0.0.1", timeout: float = 60) -> None:
        self.socket = socket.create_connection((board, port), 10)
        self.socket.settimeout(timeout)
        self.file = self.socket.makefile("rb")
        self.board = {}
        while line := self.line():
            word, _, value = line.partition(" ")
            self.board[word] = value

    def line(self) -> str:
        return self.file.readline().decode().rstrip("\n")

    def order(self, data: bytes, code: str, nonce: str = "") -> str:
        digest = hashlib.sha256(data).hexdigest()
        sign = hmac.new(code.encode(), f"VDAC4 OS install\n{nonce or self.board['nonce']}\n{len(data)}\n{digest}\n".encode(), "sha256").hexdigest()
        self.socket.sendall(f"install {len(data)} {digest} {sign}\n".encode())
        return self.line()

    def close(self) -> None:
        self.file.close()
        self.socket.close()


# ---- Проверка ----

class UpdateTest(unittest.TestCase):
    rights = "system.update"

    def setUp(self) -> None:
        host.set_modules(settings=(RUNNING, 1), wifi=(RUNNING, 1), evo=(WAITING, 0), update=(RUNNING, 1))
        self.settings, self.slots, self.net, self.web, self.files = Settings(), Slots(), Net(), Web(), Volumes()
        self.parts = [self.files, self.web, self.net, self.slots, self.settings]
        self.start()

    def start(self) -> None:
        self.update = Module("update")
        self.app = Client("app", host.PROGRAM, self.rights)
        self.handle = self.app.open("update")

    def stop(self) -> None:
        self.app.stop()
        self.update.stop(restart=True)
        self.files.reservation = None                                                  # при остановке закрылись и связи update
        self.net.forget()

    def tearDown(self) -> None:
        faults = self.update.faults()
        self.stop()
        for part in self.parts:
            part.stop()
        self.journal = host.journal()
        host.set_modules()
        self.assertEqual(faults, 0)
        self.assertFalse([line for line in self.journal if "памят" in line])

    def call(self, name: str, *args, **more):
        return self.app.call(self.handle, U[name], *args, **more)

    def state(self) -> dict:
        values = dict(zip(STATE_NAMES, STATE.unpack(self.call("STATE", room=STATE.size)[1])))
        return {name: value.split(b"\0")[0].decode() if isinstance(value, bytes) else value for name, value in values.items()}

    def wait(self, ready, timeout: float = 20) -> dict:
        end = time.time() + timeout
        while not ready(state := self.state()):
            if time.time() > end:
                raise TimeoutError(f"не дождались: {state}")
            time.sleep(0.01)
        return state

    def refused(self, why: str, action, *args, **more) -> None:
        with self.assertRaises(OsError) as caught:
            action(*args, **more)
        self.assertEqual(caught.exception.status, E[why])

    def wait_restart(self) -> None:
        for _ in range(400):
            if self.slots.restarted.wait(0.05):
                return
            advance(200)                                                                # перед перезапуском служба ждёт секунду
        raise TimeoutError(f"плата не перезапустилась: {self.state()}")

    def reboot(self, reset: str = "ASKED") -> None:
        self.stop()
        self.slots.reboot(reset)
        self.start()

    def pass_trial(self) -> dict:
        self.wait(lambda s: s["phase"] == U["TRIAL"])
        for _ in range(200):
            advance(250)
            time.sleep(0.01)
            if self.state()["phase"] == U["IDLE"]:
                break
        return self.state()

    def check_written(self, version: str, seed: int) -> None:
        modules, kernel, _ = make_parts(version, seed)
        copy = self.slots.copies[1 - self.slots.now]
        self.assertEqual(copy.part, [modules, kernel])
        self.assertEqual(copy.state, "new")
        self.assertFalse(any(any(f) for f in [self.files.open_files]))

    def check_untouched(self) -> None:
        """Рабочая копия цела, другая не запустится, плата не перезапускалась."""
        self.assertEqual(self.slots.copies[self.slots.now].part, list(make_parts("0.2.0", 1)[:2]))
        self.assertEqual(self.slots.next, self.slots.now)
        self.assertFalse(self.slots.restarted.is_set())
        self.assertIsNone(self.settings.text("update.trial"))

    def lan(self, what: str = "ON") -> str:
        ret, code = self.call("LAN", U["LAN_" + what], room=40)
        self.assertEqual(ret[:2], [int(what != "OFF"), U["PORT"]])
        return code.decode()

    def port(self, kind=socket.SOCK_STREAM) -> int:
        end = time.time() + 10
        while (U["PORT"], socket.SOCK_DGRAM) not in self.net.ports:                      # UDP открывают последним
            if time.time() > end:
                raise TimeoutError("служба не слушает")
            time.sleep(0.01)
        return self.net.ports[U["PORT"], kind]


class Volumes(Files):
    """Служба files: том /sys и том /evo. free — сколько КБ свободно на /sys, если об этом спросят; room — сколько байтов ещё запишется."""

    def __init__(self) -> None:
        self.flushed, self.free, self.room = [], None, None
        self.reservation, self.guards = None, []
        self.guard_error = self.flush_error = self.guard_checks = 0
        self.lose_at = None
        super().__init__()

    def answer(self, request, data):
        if request.code == ABI["FILES_GUARD"]:
            action, reason = request.arg[:2]
            if action == ABI["FILES_GUARD_LOOK"]:
                self.guard_checks += 1
                if self.guard_checks == self.lose_at:
                    self.reservation = None
                    return E["RESTARTED"], (), b""
                if not self.reservation:
                    return E["NOT_FOUND"], (), b""
                return 0, (), struct.pack("<6I24s32s", request.process, self.reservation[1], 0, 7, 1, 0, b"update", b"")
            if action == ABI["FILES_GUARD_TAKE"]:
                self.guards.append(reason)
                if self.guard_error or self.reservation:
                    return self.guard_error or E["BUSY"], (), b""
                self.reservation = request.client, reason
                return 0, (), b""
            if action == ABI["FILES_GUARD_DROP"]:
                if not self.reservation or self.reservation[0] != request.client:
                    return E["DENIED"], (), b""
                self.reservation = None
                return 0, (), b""
        if request.code == ABI["FILES_SPACE"] and self.free is not None:
            return 0, (16320, self.free), b""
        if request.code == ABI["FILES_WRITE"] and self.room is not None:
            self.room -= len(data)
            if self.room < 0:
                return E["NO_SPACE"], (), b""
        if request.code == ABI["FILES_VOLUME"]:
            volumes = [("sys", ABI["FILES_VOLUME_READY"]), ("usb", ABI["FILES_VOLUME_EMPTY"]), ("evo", ABI["FILES_VOLUME_READY"])]
            if request.arg[0] >= len(volumes):
                return E["NOT_FOUND"], (), b""
            name, state = volumes[request.arg[0]]
            return 0, (), struct.pack("<IIII32s48s48s", state, 1, 0, 1, name.encode(), b"", b"")
        if request.code == ABI["FILES_FLUSH"]:
            self.flushed.append(data.decode())
            return self.flush_error, (), b""
        return super().answer(request, data)
