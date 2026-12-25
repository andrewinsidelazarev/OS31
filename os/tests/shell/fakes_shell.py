"""Заменители служб, на которые смотрит оболочка."""
import hashlib
import struct
import threading

from host import ABI, Service

E = ABI


class Disks(Service):
    """Служба files, только чтение: тома и дерево папок. Папка — словарь, файл — байты."""

    def __init__(self, **volumes) -> None:
        self.volumes = {name.replace("_", "-"): tree for name, tree in volumes.items()}
        self.states = {name: E["FILES_VOLUME_READY"] for name in self.volumes}
        self.opened, self.next, self.lists, self.fail = {}, 1, [], None
        super().__init__("files", "files", self.answer)

    def find(self, path: str):
        at = self.volumes
        for part in [p for p in path.split("/") if p]:
            if not isinstance(at, dict) or part not in at:
                return None
            at = at[part]
        return at

    def answer(self, request, data):
        code, arg = request.code, request.arg
        if code == E["FILES_VOLUME"]:
            if arg[0] >= len(self.volumes):
                return E["OS_E_NOT_FOUND"], (), b""
            name = list(self.volumes)[arg[0]]
            return 0, (), struct.pack("<IIII32s48s48s", self.states[name], E["FILES_FAT32"], 0, 1 << 20, name.encode(), b"", b"")
        if code in (E["FILES_CLOSE"], E["FILES_READ"]):
            if code == E["FILES_CLOSE"]:
                self.opened.pop(arg[0], None)
                return 0, (), b""
            return 0, (), self.opened[arg[0]][arg[1]:arg[1] + request.out_size]
        path = data.decode()
        what = self.find(path)
        if self.fail:
            return self.fail, (), b""
        if self.states.get(path.split("/")[1]) == E["FILES_VOLUME_EMPTY"]:
            return E["OS_E_NO_MEDIA"], (), b""
        if what is None:
            return E["OS_E_NOT_FOUND"], (), b""
        folder = isinstance(what, dict)
        kind = E["FILES_IS_FOLDER"] if folder else E["FILES_IS_FILE"]
        if code == E["FILES_REAL"]:                                                     # ссылок здесь не бывает
            return 0, (), path.encode()
        if code == E["FILES_STAT"]:
            return 0, (kind, 0 if folder else len(what), 0, 1798000000), b""
        if code == E["FILES_OPEN"]:
            self.next += 1
            self.opened[self.next] = what
            return 0, (self.next, len(what), 0), b""
        if code == E["FILES_LIST"]:
            if arg[0] == 0:
                self.lists.append(path)
            out, names = b"", list(what)
            for index, name in enumerate(names[arg[0]:], arg[0]):
                raw = name.encode() + b"\0"
                raw += b"\0" * (-len(raw) % 4)
                inner = what[name]
                entry = struct.pack("<HHIII", 16 + len(raw), E["FILES_IS_FOLDER"] if isinstance(inner, dict) else E["FILES_IS_FILE"], 0 if isinstance(inner, dict) else len(inner), 0, 1798000000) + raw
                if len(out) + len(entry) > request.out_size:
                    return 0, (index,), out
                out += entry
            return 0, (0,), out
        return E["OS_E_NO_OPERATION"], (), b""


class App(Service):
    """Программа, которая работает всегда: помнит, что её просили открыть."""

    def __init__(self, name: str, module: str = "") -> None:
        self.calls = []
        super().__init__(module or name, "app." + name, self.answer)

    def answer(self, request, data):
        assert request.code == E["APP_OPEN"]
        self.calls.append(data.decode())
        return 0, (), b""


class Commander(Service):
    def __init__(self) -> None:
        self.calls, self.status = 0, 0
        super().__init__("wc", "wc", self.answer)

    def answer(self, request, data):
        self.calls += 1
        return self.status, (), b""


def app(theme: str = "", name: str = "", version: int = 0x10000) -> dict:
    """Папка приложения. Программа в ней — только описание: столько видит и служба, пока её не запустят."""
    return {"program.elf": f"{theme}|{name}|{version}".encode()}


class Programs(Service):
    """Служба programs. asks — права, о которых просит каждое приложение; disks — где они лежат. Отпечаток у программ с одинаковым описанием
    и именем один, в какой бы папке они ни лежали."""

    def __init__(self) -> None:
        self.asks, self.allowed, self.started, self.status, self.disks, self.looked = "", [], [], 0, None, []
        super().__init__("programs", "programs", self.answer)

    def answer(self, request, data):
        if request.code in (E["PROGRAMS_LOOK"], E["PROGRAMS_ABOUT"]):
            path, about = data.decode(), request.code == E["PROGRAMS_ABOUT"]
            folder = self.disks.find(path)
            if folder is None:
                return E["OS_E_NOT_FOUND"], (), b""
            theme, name, version = folder.get("program.elf", b"||65536").decode().split("|")
            name = name or path.rsplit("/", 1)[1].removesuffix(".app")
            mark = bytes(32) if about else hashlib.sha256(f"{theme}|{name}|{version}".encode()).digest()
            if not about:
                self.looked.append(path)
            asks = bool(self.asks) and mark not in self.allowed and not about
            return 0, (), struct.pack("<32sIIII24s256s128s16s", mark, int(version), 1000, 100, E["PROGRAMS_ASKS"] if asks else 0, name.encode(), self.asks.encode(), b"", theme.encode())
        if request.code == E["PROGRAMS_ALLOW"]:
            self.allowed.append(data[:32])
            return 0, (), b""
        if request.code == E["PROGRAMS_START"]:
            if self.status:
                return self.status, (), b""
            self.started.append(data.rstrip(b"\0").decode())
            return 0, (len(self.started),), b""
        return E["OS_E_NO_OPERATION"], (), b""


class Evorun(Service):
    """Служба evorun: игры Evo. Файл — байты; `bad7…` — не запускается по причине 7. hold — загрузка не кончается, пока не велят."""

    KINDS = {"spg": 1, "$c": 2, "trd": 3, "scl": 4}

    def __init__(self) -> None:
        self.started, self.stops, self.looked, self.disks, self.refusal = [], 0, [], None, None
        self.hold, self.waiting, self.state = False, None, (0, 0)
        super().__init__("evorun", "evorun", self.answer)

    def finish(self, status: int = 0, *ret) -> None:
        request, self.waiting = self.waiting, None
        self.reply(request, status, ret, b"")

    def answer(self, request, data):
        code = request.code
        if code == E["EVORUN_STATE"]:
            return 0, (int(self.waiting is not None), *self.state), b""
        if code == E["EVORUN_STOP"]:
            self.stops += 1
            if self.waiting:
                self.finish(E["OS_E_STOPPED"])
            return 0, (), b""
        path = data.decode()
        file = self.disks.find(path)
        if code == E["EVORUN_LOOK"]:
            self.looked.append(path)
            if file is None:
                return E["OS_E_NOT_FOUND"], (), b""
            kind = self.KINDS[path.rsplit(".", 1)[1].lower()]
            problem = int(file[3:4]) if file.startswith(b"bad") else 0
            saves = int(kind == E["EVORUN_TRD"] and path.startswith("/evo"))
            return 0, (), struct.pack("<32sIIII68s", hashlib.sha256(file).digest(), kind, problem, 0, saves, b"TITLE")
        assert code == E["EVORUN_START"], code
        if self.refusal:
            return self.refusal[0], self.refusal[1:], b""
        self.started.append((path, request.arg[0]))
        if self.hold:
            self.waiting = request
            return None
        return 0, (), b""


class Wifi(Service):
    """Служба wifi. networks — (имя, пароль, сигнал)."""

    def __init__(self, *networks) -> None:
        self.networks, self.current, self.on, self.why, self.ports, self.known = networks, "", True, 0, [], []
        self.joining = threading.Event()
        super().__init__("wifi", "wifi", self.answer)

    def tell(self) -> None:
        for port in self.ports:
            self.post(port, E["WIFI_CHANGED"], 0, 0)

    def answer(self, request, data):
        if request.code == E["WIFI_WATCH"]:
            self.ports.append(request.passed)
            return 0, (), b""
        if request.code == E["WIFI_STATE"]:
            state = E["WIFI_OFF"] if not self.on else E["WIFI_JOINED"] if self.current else E["WIFI_ALONE"]
            signal = next((s for n, _, s in self.networks if n == self.current), 0)
            return 0, (state, self.why, signal & 0xFFFFFFFF, 6), self.current.encode() + b"\0"
        if request.code == E["WIFI_SWITCH"]:
            self.on = bool(request.arg[0])
            if not self.on:
                self.current = ""
            self.tell()
            return 0, (), b""
        if request.code == E["WIFI_SCAN"]:
            out = b"".join(struct.pack("<33sBBbBB", n.encode(), 3 if p else 0, 6, s, E["WIFI_CURRENT"] if n == self.current else 0, 4) for n, p, s in self.networks)
            return 0, (len(self.networks),), out
        if request.code == E["WIFI_KNOWN"]:
            return (0, (), self.known[request.arg[0]].encode()) if request.arg[0] < len(self.known) else (E["OS_E_NOT_FOUND"], (), b"")
        if request.code == E["WIFI_FORGET"]:
            self.known.remove(data.decode().rstrip("\0"))
            self.current = "" if self.current not in self.known else self.current
            self.tell()
            return 0, (), b""
        if request.code == E["WIFI_JOIN"]:
            name, password = data.decode().split("\0")
            real = next((p for n, p, _ in self.networks if n == name), None)
            known = name in self.known and not password                                 # знакомая: пароль служба помнит сама
            self.why = E["WIFI_WHY_ABSENT"] if real is None else 0 if known or real == password else E["WIFI_WHY_PASSWORD"]
            if self.why:
                return E["OS_E_IO"], (self.why,), b""
            self.current = name
            if name not in self.known:
                self.known.append(name)
            self.tell()
            return 0, (), b""
        return E["OS_E_NO_OPERATION"], (), b""


class Share(Service):
    """Служба ftp или smb: открыта, когда в настройках есть пароль и доступ не закрыт на время."""

    def __init__(self, name: str, settings) -> None:
        self.settings, self.own, self.guests = settings, name, 0
        super().__init__(name, "share." + name, self.answer)

    def answer(self, request, data):
        if request.code == E["SHARE_GUEST"]:                                            # гость один и тот же
            return (0, (0x0201A8C0, 125, 1), b"") if request.arg[0] < self.guests else (E["OS_E_NOT_FOUND"], (), b"")
        assert request.code == E["SHARE_STATE"]
        get = lambda what: self.settings.text(f"{self.own}.{what}")                     # noqa: E731
        on = bool(get("password")) and get("open") != "no"
        return 0, (E["SHARE_ON"] if on else E["SHARE_OFF"], 445, self.guests if on else 0), b""


class Net(Service):
    def __init__(self, address: str = "192.168.1.118") -> None:
        self.address = address
        super().__init__("net", "net", self.answer)

    def answer(self, request, data):
        if request.code != E["NET_INFO"] or request.arg[0]:
            return E["OS_E_NOT_FOUND"], (), b""
        flags = E["NET_ONLINE"] | E["NET_LINK"] | E["NET_MAIN"] if self.address else 0
        address = bytes(map(int, (self.address or "0.0.0.0").split(".")))
        return 0, (), struct.pack("<24s33s6sBI4s4s4s4s4sIII", b"link.wifi", b"os31", bytes(6), 0, flags, address, bytes(4), bytes(4), bytes(4), bytes(4), 0, 0, 0)
