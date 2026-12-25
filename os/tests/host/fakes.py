"""Службы-заменители на Python, нужные разным проверкам."""
import struct
import sys
import threading
from pathlib import Path

from host import ABI, Service

sys.path.append(str(Path(__file__).resolve().parents[1] / "crypto"))
import reference                                                                        # noqa: E402

R = {name[6:]: value for name, value in ABI.items() if name.startswith("RADIO_")}


class Settings(Service):
    """Служба settings без диска."""

    def __init__(self, **values) -> None:                                               # net_name="x" — это net.name
        self.values = {key.replace("_", "."): (value.encode(), 0) for key, value in values.items()}
        self.watchers, self.log, self.lock = [], [], threading.Lock()
        self.asked = []                                                                 # какие ключи читали
        super().__init__("settings", "settings", self.answer)

    def text(self, key: str) -> str | None:
        return self.values[key][0].decode() if key in self.values else None

    def put(self, key: str, value: str | None, flags: int = 0) -> None:
        """Настройку сменил кто-то другой."""
        if value is None:
            self.values.pop(key, None)
        else:
            self.values[key] = value.encode(), flags
        for prefix, port in self.watchers:
            if key.startswith(prefix):
                self.post(port, ABI["SETTINGS_CHANGED"])

    def answer(self, request, data):
        key, _, value = data.partition(b"\0")
        key = key.decode()
        if request.code == ABI["SETTINGS_WATCH"]:
            self.watchers.append((key, request.passed))
            return 0, (), b""
        if request.code == ABI["SETTINGS_SET"]:
            self.log.append(key)
            self.put(key, value.split(b"\0")[0].decode(), request.arg[0])
            return 0, (), b""
        if request.code == ABI["SETTINGS_LIST"]:
            keys = [k for k in sorted(self.values) if k.startswith(key)]
            if request.arg[0] >= len(keys):
                return ABI["OS_E_NOT_FOUND"], (), b""
            text, flags = self.values[keys[request.arg[0]]]
            return 0, (flags,), keys[request.arg[0]].encode() + b"\0" + (b"" if flags else text)
        if request.code == ABI["SETTINGS_GET"]:
            self.asked.append(key)
        if key not in self.values:
            return ABI["OS_E_NOT_FOUND"], (), b""
        if request.code == ABI["SETTINGS_REMOVE"]:
            self.log.append("-" + key)
            self.put(key, None)
            return 0, (), b""
        text, flags = self.values[key]
        if flags and not key.startswith(request.from_.decode() + "."):
            return ABI["OS_E_DENIED"], (flags,), b""
        return 0, (flags,), text


class Point:
    """Точка доступа. refuse — чем кончится вход: причина RADIO_WHY_…, None — радио не скажет ничего."""

    count = 0

    def __init__(self, name: str, password: str = "", signal: int = -50, hidden: bool = False, security: int = 3, refuse: int | None = 0, channel: int = 6) -> None:
        self.name, self.password, self.signal, self.hidden, self.refuse, self.channel = name, password, signal, hidden, refuse, channel
        Point.count += 1
        self.mac = bytes((1, 2, 3, 4)) + struct.pack(">H", Point.count)
        self.security = security if password else 0

    def record(self) -> bytes:
        name = b"" if self.hidden else self.name.encode()
        return struct.pack("<33sBBb6sBB", name, self.security, self.channel, self.signal, self.mac, 4, 0)


class Radio(Service):
    """Служба radio (abi/radio.h): вместо эфира — список точек."""

    def __init__(self, points: list) -> None:
        self.points, self.watcher, self.state, self.here, self.why = points, 0, R["FREE"], None, 0
        self.joins, self.scans, self.leaves, self.order = [], 0, 0, 0
        self.aims = []                                                                  # к какой точке велели идти: (канал, адрес)
        self.delay = 0.02
        self.found = []
        self.scan_status = 0
        super().__init__("radio", "radio", self.answer)

    def news(self, state: int, why: int = 0) -> None:
        self.state, self.why = state, why
        if state == R["FREE"]:
            self.here = None
        self.post(self.watcher, R["CHANGED"], state, why, 200 + why, self.here.channel if self.here else 0)

    def lose(self) -> None:
        self.news(R["FREE"], R["WHY_LOST"])

    def later(self, action) -> None:
        timer = threading.Timer(self.delay, action)
        timer.daemon = True
        timer.start()

    def end_scan(self) -> None:
        self.found = sorted(self.points, key=lambda p: -p.signal)
        self.post(self.watcher, R["SCANNED"], len(self.found) if self.scan_status == 0 else self.scan_status & 0xFFFFFFFF)

    def end_join(self, order: int, name: str, password: str, channel: int, mac: bytes) -> None:
        if order != self.order:
            return                                                                      # уже велели другое
        point = next((p for p in sorted(self.points, key=lambda p: -p.signal) if p.name == name and (not channel or p.mac == mac)), None)
        why = R["WHY_ABSENT"] if not point else point.refuse if point.refuse != 0 else R["WHY_PASSWORD"] if point.password != password else 0
        if why is None:
            return
        if why:
            self.news(R["FREE"], why)
        else:
            self.here = point
            self.news(R["JOINED"])

    def answer(self, request, data):
        if request.code == R["WATCH"]:
            self.watcher = request.passed
        elif request.code == R["STATE"]:
            return 0, (self.state, self.why, 0, self.here.signal if self.here else 0), self.here.record() if self.here else b""
        elif request.code == R["SCAN"]:
            self.scans += 1
            self.later(self.end_scan)
        elif request.code == R["FOUND"]:
            return 0, (len(self.found),), b"".join(p.record() for p in self.found)
        elif request.code == R["JOIN"]:
            name, password, channel, mac, _ = struct.unpack("<33s65sB6s3s", data)
            name, password = (part.split(b"\0")[0].decode() for part in (name, password))
            self.order += 1
            order = self.order
            if self.state != R["FREE"]:
                self.news(R["FREE"], R["WHY_ASKED"])
            self.joins.append((name, password))
            self.aims.append((channel, mac))
            self.news(R["JOINING"])
            self.later(lambda: self.end_join(order, name, password, channel, mac))
        elif request.code == R["LEAVE"]:
            self.order += 1
            self.leaves += 1
            if self.state != R["FREE"]:
                self.news(R["FREE"], R["WHY_ASKED"])
        return 0, (), b""


class Serial(Service):
    """Линия serial.usb: type() — человек печатает, screen — что он видит."""

    def __init__(self) -> None:
        self.typed, self.reader, self.screen, self.changed = b"", None, "", threading.Condition()
        super().__init__("usbserial", "serial.usb", self.answer)

    def type(self, text: str | bytes) -> None:
        with self.changed:
            self.typed += text if isinstance(text, bytes) else text.encode()
            self.feed()

    def feed(self) -> None:
        if self.reader and self.typed:
            part, self.typed = self.typed[:self.reader.out_size], self.typed[self.reader.out_size:]
            request, self.reader = self.reader, None
            self.reply(request, 0, (), part)

    def answer(self, request, data):
        with self.changed:
            if request.code == ABI["SERIAL_READ"]:
                self.reader = request
                self.feed()
                return None
            self.screen += data.decode()
            self.changed.notify_all()
            return 0, (), b""

    def wait(self, text: str, timeout: float = 20) -> str:
        """Дождаться текста и вернуть всё, что было на экране до него; прочитанное забывается."""
        with self.changed:
            if not self.changed.wait_for(lambda: text in self.screen, timeout):
                raise TimeoutError(f"нет «{text}» на экране: {self.screen[-600:]!r}")
            before, _, self.screen = self.screen.partition(text)
            return before


class Clock(Service):
    """Служба clock. now=0 — времени ОС не знает."""

    def __init__(self, now: int = 0) -> None:
        self.now, self.watchers = now, []
        super().__init__("clock", "clock", self.answer)

    def set(self, now: int) -> None:
        self.now = now
        for port in self.watchers:
            self.post(port, ABI["CLOCK_CHANGED"], ABI["CLOCK_FROM_NETWORK"], ABI["CLOCK_TIME"])

    def answer(self, request, data):
        if request.code == ABI["CLOCK_WATCH"]:
            self.watchers.append(request.passed)
        elif request.code == ABI["CLOCK_GET"]:
            return 0, (self.now, 0, 0, ABI["CLOCK_FROM_NETWORK"] if self.now else 0), b""
        return 0, (), b""


class Files(Service):
    """Служба files с одним томом в памяти. fail=True — запись не получается."""

    def __init__(self, **files) -> None:
        self.files, self.open_files, self.fail, self.next = dict(files), {}, False, 1
        super().__init__("files", "files", self.answer)

    def answer(self, request, data):
        F, E = {k[6:]: v for k, v in ABI.items() if k.startswith("FILES_")}, ABI
        code, arg = request.code, request.arg
        if code == F["OPEN"]:
            path = data.decode()
            if path not in self.files and not arg[0] & F["CREATE"]:
                return E["OS_E_NOT_FOUND"], (), b""
            if self.fail and arg[0] & F["FOR_WRITE"]:
                return E["OS_E_NO_SPACE"], (), b""
            if arg[0] & F["EMPTY"] or path not in self.files:
                self.files[path] = b""
            self.open_files[self.next] = path
            self.next += 1
            return 0, (self.next - 1, len(self.files[path]), 0), b""
        if code == F["RENAME"]:
            old, new = data.decode().split("\0")
            self.files[new] = self.files.pop(old)
            return 0, (), b""
        path = self.open_files.get(arg[0])
        if path is None:
            return E["OS_E_BAD_HANDLE"], (), b""
        if code == F["READ"]:
            return 0, (), self.files[path][arg[1]:arg[1] + request.out_size]
        if code == F["WRITE"]:
            assert arg[1] <= len(self.files[path])
            self.files[path] = self.files[path][:arg[1]] + data + self.files[path][arg[1] + len(data):]
            return 0, (len(data),), b""
        if code == F["CLOSE"]:
            del self.open_files[arg[0]]
            return 0, (), b""
        return E["OS_E_NO_OPERATION"], (), b""


class Crypto(Service):
    """Драйвер crypto: считает эталон. calls — что просили; trouble: "refuse" — отказывает во всём, "lie" — ошибается в кривых."""

    def __init__(self, trouble: str = "") -> None:
        self.calls, self.trouble, self.C = [], trouble, {k[7:]: v for k, v in ABI.items() if k.startswith("CRYPTO_")}
        super().__init__("crypto", "crypto", self.answer)

    def count(self, name: str) -> int:
        return sum(call == name for call in self.calls)

    def answer(self, request, data):
        C, size, number = self.C, request.arg[0], lambda at, size: int.from_bytes(data[at:at + size], "little")
        self.calls.append(next(name for name in ("POINT", "SEAL", "OPEN", "INVERSE", "POWER") if C[name] == request.code))
        if self.trouble == "refuse":
            return ABI["OS_E_IO"], (), b""
        ret = ()
        if request.code == C["POINT"]:
            out = reference.little(size, *reference.multiply(size, number(0, size), (number(size, size), number(2 * size, size))))
        elif request.code == C["INVERSE"]:
            prime, _, _, _, order = reference.CURVES[size]
            out = reference.little(size, pow(number(0, size), -1, prime if request.arg[1] == C["BY_PRIME"] else order))
        elif request.code == C["POWER"]:
            out = reference.little(size, pow(number(0, size), request.arg[1], number(size, size)))
        else:
            key, nonce, key_size, aad_size = struct.unpack_from("<32s12sBB", data)
            aad, body = data[48:48 + aad_size], data[48 + aad_size:]
            seal = request.code == C["SEAL"]
            out, tag = reference.gcm(seal, key[:key_size], nonce, aad, body if seal else body[:-16])
            ret = (int(seal or tag == body[-16:]),)
            out = out + tag if seal else out if ret[0] else b""
        if self.trouble == "lie" and request.code in (C["POINT"], C["INVERSE"]):
            out = bytes((out[0] ^ 1,)) + out[1:]
        return 0, ret, out
