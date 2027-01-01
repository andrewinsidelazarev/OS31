"""Стенд службы audio: настоящая служба, а ЦАП, выходы и программы — из Python."""
import math
import struct
import sys
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE)]

import host                                                                             # noqa: E402, F401
from fakes import Settings                                                              # noqa: E402
from host import ABI, Client, Module, OsError, Service, advance                         # noqa: E402, F401

A = {name[6:]: value for name, value in ABI.items() if name.startswith("AUDIO_")}
P = {name[4:]: value for name, value in ABI.items() if name.startswith("PCM_")}
E = {name[5:]: value for name, value in ABI.items() if name.startswith("OS_E_")}
FULL = 2 ** 31
SHIFT = 63                                                                              # на столько кадров вперёд смотрит ограничитель


class Dac(Service):
    """ЦАП: буферы по 5 мс, звучат в настоящем времени."""
    RATES = P["RATE_32000"] | P["RATE_44100"] | P["RATE_48000"] | P["RATE_96000"]

    def __init__(self) -> None:
        self.rate, self.starts, self.frames, self.end, self.missed, self.fault = 0, [], bytearray(), 0.0, 0, 0
        super().__init__("dac", "pcm.dac", self.answer)

    def answer(self, request, data):
        now = time.perf_counter()
        if request.code == P["INFO"]:
            return 0, (self.RATES, self.rate, self.missed), b""
        if self.fault:
            return self.fault, (), b""
        if request.code == P["START"]:
            self.rate, self.end = request.arg[0], now
            self.starts.append(self.rate)
            return 0, (240, 960), b""
        if request.code == P["STOP"]:
            self.rate = 0
            self.starts.append(0)
            return 0, (), b""
        assert len(data) % (240 * 8) == 0
        part = len(data) / 8 / self.rate
        if self.end + 0.001 < now and self.frames:
            self.missed += 1
        self.end = max(self.end, now)
        while self.end + part - time.perf_counter() > 0.015:                            # столько помещается
            time.sleep(0.001)
        self.end += part
        self.frames += data
        return 0, (int((self.end - time.perf_counter()) * self.rate),), b""

    def sound(self) -> list[tuple[int, int]]:
        data = bytes(self.frames)
        return list(struct.iter_unpack("<ii", data[:len(data) // 8 * 8]))


class Player(Client):
    """Программа, которая играет."""

    def __init__(self, name: str = "player", rights: str = "", rate: int = 48000, kind: str = "S16", ms: int = 0, title: str = "", events: bool = False, open_now: bool = True) -> None:
        super().__init__(name, host.PROGRAM, rights)
        self.link, self.news = self.open("audio"), self.port()
        self.rate, self.kind = rate, kind
        if open_now:
            self.number, self.size = self.start(rate, kind, ms, title, events)

    def ask(self, name: str, *args, **more):
        return self.call(self.link, A[name], *args, **more)

    def start(self, rate: int, kind: str = "S16", ms: int = 0, title: str = "", events: bool = False) -> tuple[int, int]:
        what = 0
        for word in kind.split("+"):
            what |= A[word]
        return tuple(self.ask("OPEN", rate, what, ms, data=title.encode(), give=self.news if events else 0)[0][:2])

    def write(self, data: bytes, now: bool = False, timeout: int = 60000) -> int:
        return self.ask("WRITE", self.number, A["NOW"] if now else 0, data=data, timeout=timeout)[0][0]

    def play(self, data: bytes) -> None:
        for at in range(0, len(data), 48000):
            self.write(data[at:at + 48000])

    def state(self) -> dict:
        low, high, ahead, missed = self.ask("STATE", self.number)[0]
        return dict(heard=low | high << 32, ahead=ahead, missed=missed)

    def drain(self) -> None:
        self.ask("DRAIN", self.number)


class Person(Player):
    """Консоль: право audio."""

    def __init__(self, rights: str = "audio") -> None:
        super().__init__("console", rights, open_now=False)

    def outputs(self) -> list[dict]:
        ret, data = self.ask("OUTPUTS", room=4096)
        out = []
        for row in struct.iter_unpack("<IBBBBII48s", data):
            number, kind, flags, volume, _, rate, missed, name = row
            out.append(dict(number=number, kind=kind, current=bool(flags & A["CURRENT"]), heard=bool(flags & A["HEARD"]), chosen=bool(flags & A["CHOSEN"]), muted=bool(flags & A["MUTED"]), volume=volume, rate=rate,
                            missed=missed, name=name.split(b"\0")[0].decode()))
        assert len(out) == ret[0]
        return out

    def streams(self) -> list[dict]:
        ret, data = self.ask("STREAMS", room=8192)
        size = 24 + ABI["OS_NAME_SIZE"] + 48
        out = []
        for at in range(0, len(data), size):
            number, process, rate, missed, kind, state, level, program, even = struct.unpack_from("<IIIIHBBBb", data, at)
            names = data[at + 24:at + size]
            out.append(dict(number=number, process=process, rate=rate, missed=missed, kind=kind, state=state, level=level, program=program, even=even,
                            name=names[:ABI["OS_NAME_SIZE"]].split(b"\0")[0].decode(), title=names[ABI["OS_NAME_SIZE"]:].split(b"\0")[0].decode()))
        return out


class Headphones(Client):
    """Выход, который сам забирает звук. Время для него — сколько забрал, столько и прошло: стенд может играть быстрее настоящего."""

    def __init__(self, id: str = "bt-1", name: str = "Наушники", rate: int = 48000, own_volume: bool = False) -> None:
        super().__init__(id, host.SERVICE, "audio.device")
        self.link, self.news, self.rate = self.open("audio"), self.port(), rate
        self.number, self.volume = self.call(self.link, A["ATTACH"], A["HEADPHONES"], P[f"RATE_{rate}"], int(own_volume), data=f"{id}\0{name}".encode(), give=self.news)[0][:2]

    def event(self, code: str, timeout: int = 3000) -> tuple:
        got = self.receive(self.news, timeout)
        assert got, f"нет события {code}"
        assert got[0].code == A[code], f"событие {got[0].code}, а ждали {code}"
        return tuple(got[0].arg)

    def pull(self, frames: int, ms: int = 0) -> list[tuple[int, int]]:
        return list(struct.iter_unpack("<ii", self.call(self.link, A["PULL"], self.number, ms, room=frames * 8)[1]))

    def gather(self, frames: int, step: int = 480) -> list[tuple[int, int]]:
        out = []
        while len(out) < frames:
            out += self.pull(min(step, frames - len(out)))
        return out


def tone(rate: int, seconds: float, hertz: float, loud: float = 0.5, kind: str = "S16", right: float | None = None) -> bytes:
    """Синусоида: слева hertz, справа right (или та же)."""
    right = hertz if right is None else right
    values = []
    for i in range(int(rate * seconds)):
        for f in (hertz, right):
            values.append(loud * math.sin(2 * math.pi * f * i / rate))
    if kind == "F32":
        return struct.pack(f"<{len(values)}f", *values)
    top = 32767 if kind == "S16" else FULL - 1
    return struct.pack(f"<{len(values)}{'h' if kind == 'S16' else 'i'}", *(round(v * top) for v in values))


def fit(samples: list[float], rate: int, hertz: float) -> tuple[float, float]:
    """Какая синусоида этой частоты здесь есть и что осталось сверх неё: громкость и остаток в децибелах относительно неё."""
    n = len(samples)
    s = [math.sin(2 * math.pi * hertz * i / rate) for i in range(n)]
    c = [math.cos(2 * math.pi * hertz * i / rate) for i in range(n)]
    ss, cc, sc = sum(x * x for x in s), sum(x * x for x in c), sum(x * y for x, y in zip(s, c))
    xs, xc = sum(x * y for x, y in zip(samples, s)), sum(x * y for x, y in zip(samples, c))
    d = ss * cc - sc * sc
    a, b = (xs * cc - xc * sc) / d, (xc * ss - xs * sc) / d
    rest = sum((x - a * p - b * q) ** 2 for x, p, q in zip(samples, s, c)) / n
    loud = math.hypot(a, b)
    return loud, 10 * math.log10(max(rest, 1e-20) / max(loud * loud / 2, 1e-20))


def side(sound: list[tuple[int, int]], number: int = 0) -> list[float]:
    return [frame[number] / FULL for frame in sound]


def begin(sound: list[tuple[int, int]]) -> int:
    """С какого кадра начинается звук."""
    return next((i for i, frame in enumerate(sound) if frame != (0, 0)), len(sound))


class AudioTest(unittest.TestCase):
    settings_at_start: dict = {}
    with_dac = True

    def setUp(self) -> None:
        self.parts = []
        self.settings = self.add(Settings(**self.settings_at_start))
        self.dac = self.add(Dac()) if self.with_dac else None
        self.service = self.add(Module("audio"))
        self.addCleanup(self.finish)
        self.person = Person()

    def add(self, one):
        self.parts.append(one)
        return one

    def finish(self) -> None:
        faults = self.service.faults()
        for one in reversed(self.parts):
            one.stop()
        self.assertEqual(faults, 0, "служба упала")

    def wait(self, look, what: str, seconds: float = 5):
        end = time.time() + seconds
        while time.time() < end:
            if got := look():
                return got
            time.sleep(0.005)
        self.fail(f"не дождались: {what}")

    def refused(self, why: str, call, *args, **more) -> None:
        with self.assertRaises(OsError) as caught:
            call(*args, **more)
        self.assertEqual(caught.exception.status, E[why])
