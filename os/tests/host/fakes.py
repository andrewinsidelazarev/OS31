"""Службы-заменители на Python, нужные разным проверкам."""
import random
import struct
import sys
import threading
import time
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
        self.refused = None                                                             # какую не записать: на диске нет места
        self.unread = set()                                                             # какие не читаются: диск с настройками отвечает ошибкой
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
            if key == self.refused:
                return ABI["OS_E_NO_SPACE"], (), b""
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
            if key in self.unread:
                return ABI["OS_E_IO"], (), b""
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
    """Служба clock. now=0 — времени ОС не знает. Часы стоят, пока их не попросят идти."""

    def __init__(self, now: int = 0) -> None:
        self.now, self.watchers, self.started, self.zone = now, [], None, 0             # zone — пояс, минуты
        super().__init__("clock", "clock", self.answer)

    def set(self, now: int) -> None:
        self.now = now
        for port in self.watchers:
            self.post(port, ABI["CLOCK_CHANGED"], ABI["CLOCK_FROM_NETWORK"], ABI["CLOCK_TIME"])

    def run(self) -> None:
        """Пойти. Служба files между вопросами отсчитывает время сама, и у долгой проверки её часы убежали бы от стоящих."""
        self.started = time.monotonic()

    def answer(self, request, data):
        if request.code == ABI["CLOCK_WATCH"]:
            self.watchers.append(request.passed)
        elif request.code == ABI["CLOCK_GET"]:
            passed = int(time.monotonic() - self.started) if self.started else 0
            return 0, (self.now + passed, 0, self.zone, ABI["CLOCK_FROM_NETWORK"] if self.now else 0), b""
        return 0, (), b""


class Files(Service):
    """Служба files с одним томом в памяти. fail=True — запись не получается."""

    def __init__(self, **files) -> None:
        self.files, self.open_files, self.fail, self.next = dict(files), {}, False, 1
        self.asked = []                                                                 # что читали: путь, с какого байта, сколько
        self.read_modes = []                                                            # режим отдельного FILES_READ
        self.broken = set()                                                             # файлы, которые сейчас не читаются
        self.slow, self.emptied = {}, set()                                             # путь → сколько секунд диск читает один кусок; папки, из которых всё убрали
        super().__init__("files", "files", self.answer)

    def answer(self, request, data):
        F, E = {k[6:]: v for k, v in ABI.items() if k.startswith("FILES_")}, ABI
        code, arg = request.code, request.arg
        if code == F["GUARD"]:
            return (E["OS_E_NOT_FOUND"] if arg[0] == F["GUARD_LOOK"] else 0), (), b""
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
        if code == F["FOLDER"]:                                                         # папка — это просто начало пути её файлов
            return 0, (), b""
        if code == F["REMOVE"]:
            path = data.decode()
            if self.files.pop(path, None) is not None:                                  # папки остались, хотя, может быть, уже пустые
                self.emptied.update(path[:at] for at, letter in enumerate(path) if letter == "/" and at)
                return 0, (), b""
            if any(other.startswith(path + "/") for other in self.files):
                return E["OS_E_EXISTS"], (), b""
            if path in self.emptied:
                self.emptied.discard(path)
                return 0, (), b""
            return E["OS_E_NOT_FOUND"], (), b""
        if code == F["VOLUME"]:                                                         # тома — первые части путей; все на месте
            names = sorted({path.split("/")[1] for path in self.files if path.count("/") >= 2})
            if arg[0] >= len(names):
                return E["OS_E_NOT_FOUND"], (), b""
            return 0, (), struct.pack("<4I32s48s48s", F["VOLUME_READY"], 0, 0, 1024, names[arg[0]].encode(), b"", b"")
        if code == F["STAT"]:
            path = data.decode()
            if path in self.files:
                return 0, (F["IS_FILE"], len(self.files[path]), 0, 0), b""
            inside = any(other.startswith(path + "/") for other in self.files)
            return (0, (F["IS_FOLDER"], 0, 0, 0), b"") if inside else (E["OS_E_NOT_FOUND"], (), b"")
        if code == F["LIST"]:
            path, out = data.decode(), b""
            names = sorted({other[len(path) + 1:].split("/")[0] for other in self.files if other.startswith(path + "/")})
            if not names:
                return E["OS_E_NOT_FOUND"], (), b""
            more = 0
            for at, name in enumerate(names[arg[0]:], arg[0]):                           # запись — struct files_entry и имя с нулём
                kind, size = (F["IS_FILE"], len(self.files[f"{path}/{name}"])) if f"{path}/{name}" in self.files else (F["IS_FOLDER"], 0)
                raw = name.encode() + b"\0"
                raw += bytes(-(16 + len(raw)) % 4)
                if len(out) + 16 + len(raw) > request.out_size:                         # остальное — со следующим вызовом
                    more = at
                    break
                out += struct.pack("<HHIII", 16 + len(raw), kind, size, 0, 0) + raw
            return 0, (more,), out
        path = self.open_files.get(arg[0])
        if path is None:
            return E["OS_E_BAD_HANDLE"], (), b""
        if code == F["READ"]:
            if path in self.broken:
                return E["OS_E_IO"], (), b""
            got = 0, (), self.files[path][arg[1]:arg[1] + request.out_size]
            self.asked.append((path, arg[1], len(got[2])))
            self.read_modes.append((path, arg[1], arg[3]))
            if path in self.slow:                                                       # остальных файлов эта задержка не касается
                timer = threading.Timer(self.slow[path], lambda: self.reply(request, *got))
                timer.daemon = True
                return timer.start()
            return got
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


class Cards(Service):
    """Служба evo.sound: звуковые карты Evo. Записи не играет, а складывает: `songs` — по списку записей на каждую песню, как её услышала бы
    карта, — и после каждой перемотки. `kinds` — какую музыку карты играют, `speed` — во сколько раз быстрее настоящего, `room` — сколько записей
    берёт наперёд, `memory` — сколько байтов помещается в General Sound. `flows` снято — записей не берёт."""

    def __init__(self, kinds: int, speed: float = 1, room: int = 400) -> None:
        self.kinds, self.speed, self.room = kinds, speed, room
        self.blind = ABI["EVO_CARDS_BLIND"]                                             # карты, о которых знает только человек
        self.old = 0                                                                    # карты, для которых OS.SPG в Evo стара
        self.found = threading.Event()                                                  # карты в Evo ищут не мгновенно: снять — ещё ищет
        self.found.set()
        self.flows = threading.Event()
        self.flows.set()
        self.songs, self.orders, self.owner, self.broken, self.level, self.memory = [], [], 0, False, 100, 1 << 19
        self.loaded = False                                                             # General Sound получила весь файл
        self.state, self.items, self.rate, self.past, self.since = "CLOSED", [], 1, 0.0, 0.0
        self.lock = threading.RLock()
        super().__init__("evosound", "evo.sound", self.answer)

    def now(self) -> tuple[float, int]:
        """Сколько секунд песни прошло и сколько её записей уже сыграно."""
        clock = time.monotonic()
        if self.state == "PLAYING":
            self.past += (clock - self.since) * self.speed
        self.since = clock
        length = 0.0
        for number, (chip, register, value, extra) in enumerate(self.items):
            if chip == ABI["SOUND_END"] and length <= self.past:
                self.state, self.past = "FINISHED", length
                return length, number + 1
            if chip == ABI["SOUND_WAIT"]:
                length += (register | value << 8 | extra << 16) / self.rate
                if length > self.past:
                    return self.past, number
        self.past = min(self.past, length)
        return self.past, len(self.items)

    def answer(self, request, data):
        name = next((n for n in ("CARDS", "OPEN", "PUT", "PLAY", "PAUSE", "CLOSE", "STATE", "LEVEL", "FLUSH") if ABI[f"SOUND_{n}"] == request.code), "")
        if name == "CARDS":
            self.found.wait()
        with self.lock:
            if name == "CARDS":
                return 0, (self.kinds, 1, 0, self.blind & ~self.kinds & ~self.old | self.old << 8), b""
            if name == "STATE":
                past, played = self.now()
                state = "FAILED" if self.broken else self.state
                return 0, (ABI[f"SOUND_IS_{state}"], int(past * 1000), 0, self.room - len(self.items) + played), b""
            if self.owner and self.owner != request.client:
                return ABI["OS_E_FULL"], (), b""
            if self.broken:
                return ABI["OS_E_IO"], (3,), b""
            self.orders.append(name)
            if name == "OPEN":
                if not request.arg[0] & (self.kinds | self.blind & ~self.old):
                    return ABI["OS_E_BAD_VALUE"], (), b""
                self.owner, self.state, self.items, self.rate, self.past, self.loaded = request.client, "PAUSED", [], request.arg[1], 0.0, False
                self.songs.append((request.arg[0], request.arg[1], request.arg[2], self.items))
            elif name == "CLOSE":
                self.owner, self.state, self.level = 0, "CLOSED", 100
            elif name == "LEVEL":
                self.level = request.arg[0]
            elif name == "FLUSH":
                if self.songs[-1][0] == ABI["EVO_CARD_GS"] and not self.loaded:
                    return ABI["OS_E_BAD_VALUE"], (), b""
                self.state, self.items, self.past = "PAUSED", [], 0.0
                self.songs.append((*self.songs[-1][:3], self.items))
            elif name == "PUT":
                if not self.flows.is_set():
                    return 0, (0,), b""
                _, played = self.now()
                taken = [tuple(data[at:at + 4]) for at in range(0, len(data), 4)][:max(0, self.room - len(self.items) + played)]
                if any(item[0] == ABI["SOUND_GS_SIZE"] and int.from_bytes(bytes(item[1:]), "little") > self.memory for item in taken):
                    self.broken = True
                    return ABI["OS_E_IO"], (ABI["EVO_E_MEMORY"],), b""
                self.loaded |= any(item[0] == ABI["SOUND_GS_PLAY"] for item in taken)
                self.items += taken
                return 0, (len(taken),), b""
            elif name in ("PLAY", "PAUSE"):
                self.now()
                if self.state in ("PLAYING", "PAUSED"):
                    self.state = "PLAYING" if name == "PLAY" else "PAUSED"
            else:
                return ABI["OS_E_NO_OPERATION"], (), b""
            return 0, (), b""


class Audio(Service):
    """Служба звука: ничего не слышно, но всё, что прозвучало бы, записано в `heard()`. `speed` — во сколько раз быстрее настоящего."""

    def __init__(self, speed: float = 1) -> None:
        self.speed, self.streams, self.past, self.opened, self.last, self.level = speed, {}, [], [], 0, 100
        self.outputs = {1: ("DAC", "VDAC4 DAC")}                                        # номер: вид и имя; звук ОС идёт в последний
        self.even = []                                                                  # приказы нормализатору: после какого кадра, включён ли, признаки
        self.watchers, self.direct = [], 0                                              # direct — выход, который попросила программа
        self.shake = 0.0                                                                # на столько секунд ошибается ответ «что звучит»: так у наушников
        self.lock = threading.RLock()
        super().__init__("audio", "audio", self.answer)

    def frames(self, stream: dict) -> int:
        """Сколько кадров потока уже прозвучало."""
        now = time.monotonic()
        if not stream["paused"]:
            stream["heard"] = min(stream["heard"] + (now - stream["clock"]) * stream["rate"] * self.speed, len(stream["sound"]) // stream["frame"])
        stream["clock"] = now
        return int(stream["heard"])

    def cut(self, stream: dict) -> None:
        self.past.append((stream["rate"], bytes(stream["sound"][:self.frames(stream) * stream["frame"]])))
        stream.update(sound=bytearray(), heard=0.0)

    def heard(self) -> list:
        """Что прозвучало: куски (частота, отсчёты). Новый кусок — после перемотки или в новом потоке."""
        with self.lock:
            now = [(s["rate"], bytes(s["sound"][:self.frames(s) * s["frame"]])) for s in self.streams.values()]
            return [piece for piece in self.past + now if piece[1]]

    def move(self, lost: bool) -> None:
        """Звук перешёл на другой выход; lost — потому что прежний пропал."""
        with self.lock:
            for number, stream in self.streams.items():
                if stream["port"]:
                    self.post(stream["port"], ABI["AUDIO_EV_MOVED"], number, int(lost))

    def plug(self, number: int, kind: str = "", name: str = "") -> None:
        """Выход появился; без имени — пропал."""
        with self.lock:
            if name:
                self.outputs[number] = (kind, name)
            else:
                del self.outputs[number]
            for port in self.watchers:
                self.post(port, ABI["AUDIO_EV_CHANGED"])

    def answer(self, request, data):
        name = next((n for n in ("OPEN", "WRITE", "PAUSE", "FLUSH", "STATE", "LEVEL", "CLOSE", "OUTPUTS", "WATCH", "DIRECT", "EVEN") if ABI[f"AUDIO_{n}"] == request.code), "")
        with self.lock:
            if name == "OUTPUTS":
                rows = [struct.pack("<IBBBBII48s", number, ABI[f"AUDIO_{kind}"], (ABI["AUDIO_CURRENT"] | ABI["AUDIO_HEARD"]) * (number == max(self.outputs)), 100, 0, 0, 0, title.encode())
                        for number, (kind, title) in self.outputs.items()]
                return 0, (len(rows),), b"".join(rows)
            if name == "WATCH":
                self.watchers.append(request.passed)
                return 0, (), b""
            if name == "OPEN":
                rate, form, ms = request.arg[:3]
                self.last += 1
                frame = (2 if form & 0xFF == ABI["AUDIO_S16"] else 4) * (1 if form & ABI["AUDIO_MONO"] else 2)
                self.streams[self.last] = dict(rate=rate, form=form, frame=frame, room=rate * ms // 1000, sound=bytearray(), heard=0.0, clock=time.monotonic(), paused=False, port=request.passed)
                self.opened.append((rate, form, data.decode()))
                return 0, (self.last, rate * ms // 1000), b""
            stream = self.streams.get(request.arg[0])
            if not stream:
                return ABI["OS_E_NOT_FOUND"], (), b""
            if name == "WRITE":
                room = (stream["room"] - len(stream["sound"]) // stream["frame"] + self.frames(stream)) * stream["frame"]
                stream["sound"] += data[:room]
                return 0, (min(room, len(data)) // stream["frame"],), b""
            if name == "PAUSE":
                self.frames(stream)
                stream["paused"] = bool(request.arg[1])
            elif name == "FLUSH":
                self.cut(stream)
            elif name == "STATE":
                heard = self.frames(stream)
                if self.shake and heard > stream["rate"] // 4:
                    heard += int(random.uniform(-self.shake, self.shake) * stream["rate"])
                return 0, (heard, 0, 0, 0), b""
            elif name == "LEVEL":
                self.level = request.arg[1]
            elif name == "DIRECT":
                self.direct = request.arg[1]
            elif name == "EVEN":
                self.even.append((len(stream["sound"]) // stream["frame"], *request.arg[1:3]))
            elif name == "CLOSE":
                self.cut(stream)
                del self.streams[request.arg[0]]
            else:
                return ABI["OS_E_NO_OPERATION"], (), b""
            return 0, (), b""
