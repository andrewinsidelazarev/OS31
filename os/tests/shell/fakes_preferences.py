"""Заменители служб, о которых рассказывают вкладки «Настроек»: ввод, звук, Bluetooth, часы, защита, обновление."""
import struct
import time

from host import ABI, Service
from test_terminal import Keyboard

E = ABI
MISSING = E["OS_E_NOT_FOUND"], (), b""


def text(value: str, size: int) -> bytes:
    return value.encode().ljust(size, b"\0")


class Input(Keyboard):
    """Клавиатура и мышь; раскладки — по настройке input.languages, как у настоящей службы."""
    LAYOUTS = [("en", "English"), ("ru", "Русский"), ("it", "Italiano"), ("de", "Deutsch"), ("uk", "Українська")]

    def __init__(self) -> None:
        self.settings = None                                                            # поставит стол
        super().__init__()

    def answer(self, request, data):
        if request.code == E["INPUT_LAYOUTS"]:
            if request.arg[0] >= len(self.LAYOUTS):
                return MISSING
            mark, name = self.LAYOUTS[request.arg[0]]
            chosen = (self.settings.text("input.languages") or "en").split()
            return 0, (request.arg[0], chosen.index(mark) + 1 if mark in chosen else 0), f"{mark}\0{name}".encode()
        if request.code == E["INPUT_CHECK"]:
            return (0 if b"plain" in data else E["OS_E_BAD_VALUE"]), (), b""
        if request.code == E["INPUT_DEVICES"]:
            kinds = [(1, E["INPUT_KEYBOARD"], 0, "Keychron K2"), (2, E["INPUT_MOUSE"], 0, "MX Master 3S")]
            return (0, kinds[request.arg[0]][:3], kinds[request.arg[0]][3].encode()) if request.arg[0] < 2 else MISSING
        return super().answer(request, data)


class Audio(Service):
    def __init__(self) -> None:
        self.calls, self.written = [], 0
        self.outputs = {1: [E["AUDIO_DAC"], E["AUDIO_CURRENT"], 70, "PCM5102"], 2: [E["AUDIO_HEADPHONES"], 0, 40, "WH-1000XM5"]}
        self.streams, self.ports = [("player", "Vangelis — Pulstar", 80)], []
        self.apart = 0                                                                  # выход, на который проигрыватель отправил музыку сам
        super().__init__("audio", "audio", self.answer)

    def heard(self) -> int:
        """Какой выход человек слушает."""
        return self.apart or next((n for n, output in self.outputs.items() if output[1] & E["AUDIO_CURRENT"]), 0)

    def answer(self, request, data):
        code, arg = request.code, request.arg
        if code == E["AUDIO_OUTPUTS"]:
            size = E["AUDIO_TITLE_SIZE"]
            return 0, (), b"".join(struct.pack("<IBBBBII", n, kind, flags | E["AUDIO_HEARD"] * (n == self.heard()), volume, 0, 48000, 0) + text(name, size) for n, (kind, flags, volume, name) in self.outputs.items())
        if code == E["AUDIO_STREAMS"]:
            return 0, (), b"".join(struct.pack("<IIIIHBBB3x", n + 1, 9, 44100, 0, E["AUDIO_S16"], E["AUDIO_PLAYS"], 100, level) + text(name, E["OS_NAME_SIZE"]) + text(title, E["AUDIO_TITLE_SIZE"])
                                   for n, (name, title, level) in enumerate(self.streams))
        if code == E["AUDIO_WATCH"]:
            self.ports.append(request.passed)
            return 0, (), b""
        if code == E["AUDIO_WRITE"]:
            self.written += len(data)
            return len(data), (), b""
        names = {E["AUDIO_" + n]: n for n in ("CHOOSE", "VOLUME", "PROGRAM", "OPEN", "DRAIN", "CLOSE")}
        self.calls.append((names.get(code, code), *arg[:3], data.decode()))
        if code == E["AUDIO_VOLUME"] and arg[1] != E["AUDIO_SAME"]:                      # 0 — тот выход, что играет
            self.outputs[arg[0] or self.heard()][2] = arg[1]
        if code == E["AUDIO_VOLUME"] and arg[2] != E["AUDIO_SAME"]:
            for output in self.outputs.values():
                output[1] = output[1] & ~E["AUDIO_MUTED"] | (E["AUDIO_MUTED"] if arg[2] else 0)
        if code == E["AUDIO_CHOOSE"]:
            for n, output in self.outputs.items():
                output[1] = (E["AUDIO_CURRENT"] | E["AUDIO_CHOSEN"] if n == arg[0] else 0) if arg[0] else output[1] & ~E["AUDIO_CHOSEN"]
        self.tell()
        return 0, (5,), b""


    def tell(self) -> None:
        for port in self.ports:
            self.post(port, E["AUDIO_EV_CHANGED"])


class Bluetooth(Service):
    """devices: имя → [адрес, вид, признаки, заряд, причина]."""

    def __init__(self) -> None:
        self.state, self.marks, self.question, self.code, self.ports, self.calls = E["BLUETOOTH_READY"], 0, 0, 0, [], []
        self.devices = {"WH-1000XM5": [1, E["BLUETOOTH_SOUND"], E["BLUETOOTH_KNOWN"] | E["BLUETOOTH_CONNECTED"], 80, 0], "MX Master 3S": [2, E["BLUETOOTH_MOUSE"], E["BLUETOOTH_KNOWN"], 255, E["BLUETOOTH_WHY_SILENT"]]}
        self.near = {"Pixel 9": [3, E["BLUETOOTH_PHONE"], 0, 255, 0], "": [4, 0, 0, 255, 0]}
        super().__init__("bluetooth", "bluetooth", self.answer)

    def tell(self, code: str = "CHANGED", *arg) -> None:
        for port in self.ports:
            self.post(port, E["BLUETOOTH_" + code], *arg)

    def answer(self, request, data):
        code, arg = request.code, request.arg
        if code == E["BLUETOOTH_WATCH"]:
            self.ports.append(request.passed)
            return 0, (), b""
        if code == E["BLUETOOTH_STATE"]:
            return 0, (self.state, self.marks, 1), struct.pack("<6sBBI6sBB", bytes(6), self.question, 0, self.code, bytes(6), 0, 0)
        if code == E["BLUETOOTH_DEVICES"]:
            devices = [*self.devices.items(), *(self.near.items() if self.marks & E["BLUETOOTH_SEARCHING"] else ())]
            return 0, (len(devices),), b"".join(struct.pack("<6sBBBbBB", bytes([a] * 6), 0, kind, flags, -50, battery, why) + text(name, 64) for name, (a, kind, flags, battery, why) in devices)
        names = {E["BLUETOOTH_" + n]: n for n in ("SWITCH", "SEARCH", "PAIR", "ANSWER", "FORGET", "CONNECT", "VISIBLE")}
        name = names[code]
        self.calls.append((name, *arg[:2], data[:1].hex()))
        if name == "SWITCH":
            self.state = E["BLUETOOTH_READY"] if arg[0] else E["BLUETOOTH_OFF"]
        if name in ("SEARCH", "VISIBLE"):
            mark = E["BLUETOOTH_SEARCHING"] if name == "SEARCH" else E["BLUETOOTH_SHOWN"]
            self.marks = self.marks | mark if arg[0] else self.marks & ~mark
        if name == "FORGET":
            self.devices = {n: d for n, d in self.devices.items() if d[0] != data[0]}
        if name == "ANSWER":
            self.question = 0
        self.tell()
        return 0, (), b""


class Clock(Service):
    CITIES = [("Athens", 120, 1), ("London", 0, 1), ("New York", -300, 1), ("Rome", 60, 1), ("Tokyo", 540, 0)] + [(f"Town {n}", 180, 0) for n in range(20)]

    def __init__(self, now: int) -> None:
        self.now, self.source, self.sets = now, E["CLOCK_FROM_NETWORK"], []
        super().__init__("clock", "clock", self.answer)

    def answer(self, request, data):
        if request.code == E["CLOCK_GET"]:
            return 0, (self.now, 0, 60, self.source), b""
        if request.code == E["CLOCK_PLACE"]:
            if request.arg[0] >= len(self.CITIES):
                return MISSING
            name, zone, summer = self.CITIES[request.arg[0]]
            return 0, (zone & 0xFFFFFFFF, summer), name.encode()
        if request.code == E["CLOCK_SET"]:
            self.sets.append(tuple(request.arg[:3]))
        return 0, (), b""


class NetTime(Service):
    def __init__(self) -> None:
        self.asked, self.status, self.when = 0, 0, 0
        super().__init__("nettime", "nettime", self.answer)

    def answer(self, request, data):
        if request.code == E["NETTIME_SYNC"]:
            self.asked += 1
            self.when = 1798117400 if not self.status else 0
            return self.status, (), b""
        return 0, (E["NETTIME_GOOD"] if self.when else E["NETTIME_WAITING"], self.when, 0), b"pool.ntp.org"


class Weather(Service):
    """Служба weather: прогноз для места из настроек и справочник мест. silent — справочник не отвечает."""
    PLACES = [("Тренто", "Трентино-Альто-Адидже, Италия", "IT", 460679, 111211), ("Трентола-Дучента", "Кампания, Италия", "IT", 409759, 141772),
              ("Рим", "Лацио, Италия", "IT", 418919, 125113), ("Рим", "Нью-Йорк, США", "US", 432129, -754557)]

    def __init__(self) -> None:
        self.settings, self.asked, self.refreshed, self.ports, self.silent = None, [], 0, [], False
        self.now = {"temperature": 3, "sky": E["WEATHER_CLOUDY"], "state": E["WEATHER_GOOD"]}
        super().__init__("weather", "weather", self.answer)

    def report(self, place: str) -> bytes:
        """struct weather_report: сейчас и пять дней, начиная с четверга 24 декабря — это «сегодня» на часах стенда."""
        skies = [E["WEATHER_CLOUDY"], E["WEATHER_CLEAR"], E["WEATHER_SNOW"], E["WEATHER_STORM"], E["WEATHER_FOG"]]
        days = b"".join(struct.pack("<BBBBbbH", 24 + n, 12, (3 + n) % 7, sky, -4 + n, 3 + n, 12 * n) for n, sky in enumerate(skies))
        head = struct.pack("<64shBBHHHHHHiI", text(place, 64), self.now["temperature"], self.now["sky"], 1, 74, 0, 1012, 7 * 60 + 52, 16 * 60 + 40, len(skies), 3600, 1798117400)
        return head + days + bytes(8)

    def tell(self) -> None:
        end = time.monotonic() + 5
        while not self.ports and time.monotonic() < end:                                # оболочка ещё не попросила говорить ей о переменах
            time.sleep(0.02)
        for port in self.ports:
            self.post(port, E["WEATHER_CHANGED"], self.now["state"])

    def answer(self, request, data):
        code = request.code
        if code == E["WEATHER_NOW"]:
            place = self.settings.text("weather.place") if self.settings else None
            if not place:
                return 0, (E["WEATHER_NO_PLACE"], 0, 0), b""
            source = 1 if self.settings.text("weather.source") == "wttr.in" else 0
            return 0, (self.now["state"], 1798117400, source), self.report(place) if self.now["temperature"] is not None else b""
        if code == E["WEATHER_FIND"]:
            name = data.decode()
            self.asked.append((name, bytes((request.arg[0] & 255, request.arg[0] >> 8)).decode()))
            if self.silent:
                return E["OS_E_IO"], (), b""
            found = [one for one in self.PLACES if one[0].lower().startswith(name.lower())]
            return 0, (len(found),), b"".join(struct.pack("<64s96s4sii", text(n, 64), text(r, 96), text(c, 4), lat, lon) for n, r, c, lat, lon in found)
        if code == E["WEATHER_WATCH"]:
            self.ports.append(request.passed)
        if code == E["WEATHER_REFRESH"]:
            self.refreshed += 1
        if code == E["WEATHER_SOURCES"]:
            names = [("open-meteo", "Open-Meteo", "open-meteo.com"), ("wttr.in", "wttr.in", "wttr.in")]
            if request.arg[0] >= len(names):
                return MISSING
            key, title, site = names[request.arg[0]]
            return 0, (len(names),), text(key, 24) + text(title, 40) + text(site, 40)
        return 0, (), b""


class Tls(Service):
    """certificates: отпечаток → [признаки, имя, сервер]."""

    def __init__(self) -> None:
        self.certificates = {bytes([n]) * 32: [0, f"CN={name}, O=Trust, C=US", ""] for n, name in enumerate(("ISRG Root X1", "GTS Root R1", "DigiCert Global Root G2"), 1)}
        self.calls = []
        self.flags = 0                                                                  # каков сертификат, который показывают: TLS_CENTER — может подписывать другие
        super().__init__("tls", "tls", self.answer)

    def record(self, mark: bytes) -> bytes:
        flags, name, server = self.certificates[mark]
        return struct.pack("<32sIII", mark, flags, 0, 1893456000) + text(name, 100) + text("CN=Issuer", 100) + text(server, 256)

    def answer(self, request, data):
        code = request.code
        if code == E["TLS_LIST"]:
            marks = list(self.certificates)
            return (0, (), self.record(marks[request.arg[0]])) if request.arg[0] < len(marks) else MISSING
        if code == E["NET_OPEN"]:
            return 0, (3,), b""
        if code == E["NET_CONNECT_TO"]:
            self.calls.append(("connect", data.decode(), request.arg[2]))
            return E["OS_E_IO"], (E["NET_E_TLS"] if "NET_E_TLS" in E else 1,), b""
        if code == E["TLS_PRESENTED"]:
            return (0, (4,), b"cert") if self.calls[-1][1] != "silent" else (E["OS_E_NOT_FOUND"], (), b"")
        if code == E["TLS_LOOK"]:
            if data == b"bad":
                return E["OS_E_BAD_VALUE"], (), b""
            return 0, (), struct.pack("<32sIII", b"\x09" * 32, self.flags, 0, 1893456000) + text("CN=nas.lan, O=Home", 100) + text("CN=nas.lan", 100) + bytes(256)
        if code == E["TLS_TRUST"]:
            server, _, certificate = data.partition(b"\0")
            if certificate == b"bad":
                return E["OS_E_BAD_VALUE"], (), b""
            self.certificates[b"\x09" * 32] = [E["TLS_OWN"], "CN=nas.lan, O=Home", server.decode()]
            return 0, (), self.record(b"\x09" * 32)
        if code == E["TLS_DISTRUST"]:
            server, _, mark = data.partition(b"\0")
            if self.certificates[mark][0] & E["TLS_OWN"]:
                del self.certificates[mark]
            else:
                self.certificates[mark][0] |= E["TLS_OFF"]
        if code == E["TLS_RESTORE"]:
            for mark in [data] if data else self.certificates:
                self.certificates[mark][0] &= ~E["TLS_OFF"]
        return 0, (), b""


class Update(Service):
    def __init__(self) -> None:
        self.phase, self.on, self.code, self.calls, self.fresh, self.fail = E["UPDATE_IDLE"], True, "ABCD2345EFGH6789", [], 1, ""
        self.other, self.version, self.build = E["SLOTS_GOOD"], "0.4.0", 0xDD4FF776
        self.tang, self.written, self.good = E["UPDATE_TANG_SAME"], 0, 1                # какое ядро в Tang; сколько раз его писали и вышло ли
        self.why, self.placed = 0, 1                                                    # чем кончилось последнее дело: UPDATE_E_…; ставили — или только спрашивали сервер
        self.offer = ("0.5.0", 1)                                                       # что на сервере: версия и номер сборки
        super().__init__("update", "update", self.answer)

    def answer(self, request, data):
        code, size = request.code, E["OS_VERSION_SIZE"]
        if code == E["UPDATE_STATE"]:
            out = struct.pack("<IIIiII", self.phase, 1 << 20, 3 << 20, E["OS_E_IO"] if self.why else 0, self.why, 0) + text(self.fail, 120) + text(self.version, size) + struct.pack("<III", self.build, 0xCED582DF, self.other)
            return 0, (), out + text("0.3.0", size) + struct.pack("<II", E["UPDATE_KEPT"], self.build) + text(self.version, size) + bytes(120) + struct.pack("<I", self.placed)
        if code == E["UPDATE_TANG"]:
            if request.arg[0]:
                self.calls.append(("TANG", request.arg[0]))
            if self.phase != E["UPDATE_IDLE"]:
                return E["OS_E_BUSY"], (), b""
            if request.arg[0] == E["UPDATE_TANG_KEEP"]:
                self.tang = E["UPDATE_TANG_KEPT"]
            return 0, (self.tang, self.written, self.good), b""
        if code == E["UPDATE_LAN"]:
            self.calls.append(("LAN", request.arg[0]))
            self.on = {E["UPDATE_LAN_ON"]: True, E["UPDATE_LAN_NEW"]: True, E["UPDATE_LAN_OFF"]: False}.get(request.arg[0], self.on)
            if request.arg[0] == E["UPDATE_LAN_NEW"]:
                self.code = "ZZZZ2222YYYY3333"
            return 0, (self.on, 4818), self.code.encode() if self.on else b""
        if code == E["UPDATE_CHECK"]:
            if self.fail:
                return E["OS_E_IO"], (1,), b""
            return 0, (self.fresh,), text(self.offer[0], size) + struct.pack("<II", self.offer[1], 5 << 20) + text("- Desktop\n- Settings", 1000)
        self.calls.append(({E["UPDATE_INSTALL"]: "INSTALL", E["UPDATE_BACK"]: "BACK"}[code], data.decode(), request.arg[0]))
        return 0, (), b""


class Simple(Service):
    """Служба, от которой нужно одно: помнить, что её звали."""

    def __init__(self, name: str, tells=lambda request: b"", ret=None) -> None:
        self.calls, self.tells, self.ret = [], tells, ret                               # ret — число вместо размера ответа
        super().__init__(name, name, self.answer)

    def answer(self, request, data):
        self.calls.append(request.code)
        out = self.tells(request)
        return 0, (self.ret() if self.ret else len(out),), out


JOURNAL = b"screen: Tang found\nwifi: joined Home\n"


class Apps(Service):
    """Служба programs глазами вкладки «Приложения»."""

    def __init__(self) -> None:
        self.working, self.consents, self.calls = {7: ("Радио", 1500, 125)}, {b"r" * 32: ("Радио", "net programs")}, []
        self.papers = {}                                                                # путь → (имя модуля, права, паспорт)
        # Папка кэша, сколько занимает, КБ, сколько в ней копий, признаки, сколько копий ещё переносится.
        self.cache = [["/tang/SYSTEM31/CACHE", 5120, 4, E["PROGRAMS_CACHE_HOME"], 0]]
        super().__init__("programs", "programs", self.answer)

    def answer(self, request, data):
        code, arg = request.code, request.arg
        if code == E["PROGRAMS_LIST"]:
            number = next((n for n in sorted(self.working) if n > arg[0]), None)
            if number is None:
                return MISSING
            name, kbytes, seconds = self.working[number]
            return 0, (), struct.pack("<IIIIII", number, 0x10000, kbytes, 1, seconds, 0) + text(name, E["OS_NAME_SIZE"]) + text(f"/evo/{name}.app", E["PROGRAMS_PATH_SIZE"])
        if code == E["PROGRAMS_ALLOWED"]:
            marks = list(self.consents)
            return (0, (), marks[arg[0]] + text(self.consents[marks[arg[0]]][0], E["OS_NAME_SIZE"]) + text(self.consents[marks[arg[0]]][1], 256)) if arg[0] < len(marks) else MISSING
        if code in (E["PROGRAMS_ABOUT"], E["PROGRAMS_PASSPORT"]):
            if data.decode() not in self.papers:
                return E["OS_E_NOT_FOUND"], (), b""
            name, rights, papers = self.papers[data.decode()]
            if code == E["PROGRAMS_PASSPORT"]:
                return 0, (), f"name {name}\nversion 1.0.0\n{papers}\n".encode()
            return 0, (), struct.pack("<32sIIII24s256s128s16s", bytes(32), 0x10000, 1000, 100, 0, name.encode(), rights.encode(), b"", b"")
        if code == E["PROGRAMS_CACHE"]:
            return (0, tuple(self.cache[arg[0]][1:]), self.cache[arg[0]][0].encode()) if arg[0] < len(self.cache) else MISSING
        if code == E["PROGRAMS_HOME"]:
            self.calls.append((data.decode(), arg[0]))
            for home in self.cache:
                home[3] = E["PROGRAMS_CACHE_HOME"] if home[0].split("/")[1] == data.decode() else 0
            return 0, (), b""
        if code == E["PROGRAMS_STOP"]:
            self.working.pop(arg[0])
        elif code == E["PROGRAMS_FORGET"]:
            self.consents.pop(data)
        elif code == E["PROGRAMS_CLEAN"]:
            self.calls.append("CLEAN")
            for home in self.cache:
                home[1:3] = 0, 0
            return 0, (3 << 20 >> 10,), b""
        else:
            return E["OS_E_NO_OPERATION"], (), b""
        return 0, (), b""
