"""Стенд службы net: служба на ядре-заменителе, адаптер на Python, а за ним — модель сети из world.py."""
import struct
import sys
import threading
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "host")]

import host                                                                             # noqa: E402
from fakes import Settings                                                              # noqa: E402
from host import ABI, FOREVER, Client, Module, OsError, Service, advance                # noqa: E402,F401
from world import World, ip                                                             # noqa: E402

N = {name[4:]: value for name, value in ABI.items() if name.startswith("NET_")}         # N["OPEN"] — это NET_OPEN
E = {name[5:]: value for name, value in ABI.items() if name.startswith("OS_E_")}
TCP, UDP = N["TCP"], N["UDP"]


class Link(Service):
    """Сетевой адаптер (abi/link.h)."""

    def __init__(self, interface: str = "link.wifi", mac: bytes = b"\x02\x11\x22\x33\x44\x55", up: bool = True) -> None:
        self.mac, self.up, self.lock = mac, up, threading.Lock()
        self.queue, self.watcher, self.world = [], 0, None
        self.budget = None                                                              # сколько кадров ещё возьмём; None — все
        self.sent = 0
        super().__init__(interface.replace(".", "-"), interface, self.answer)

    def deliver(self, frame: bytes) -> None:
        with self.lock:
            first = not self.queue
            if len(self.queue) < 400:
                self.queue.append(frame)
        if first and self.watcher:
            self.post(self.watcher, ABI["LINK_FRAMES"])

    def set_up(self, up: bool) -> None:
        self.up = up
        self.post(self.watcher, ABI["LINK_CHANGED"], int(up))

    def give_room(self, budget: int | None = None) -> None:
        self.budget = budget
        self.post(self.watcher, ABI["LINK_ROOM"])

    def answer(self, request, data):
        if request.code == ABI["LINK_WATCH"]:
            self.watcher = request.passed
        elif request.code == ABI["LINK_INFO"]:
            return 0, (int(self.up), 0), self.mac
        elif request.code == ABI["LINK_SEND"]:
            assert request.in_size == len(data) and len(data) <= ABI["LINK_BATCH"]
            at = taken = 0
            while at < len(data):
                if self.budget is not None:
                    if not self.budget:
                        break
                    self.budget -= 1
                size = struct.unpack_from("<H", data, at)[0]
                assert 14 <= size <= ABI["LINK_FRAME"] and at + 2 + size <= len(data), size
                self.sent += 1
                if self.world and self.up:
                    self.world.receive(data[at + 2:at + 2 + size])
                at += -(-(size + 2) // 4) * 4
                taken += 1
            return 0, (taken,), b""
        elif request.code == ABI["LINK_TAKE"]:
            out, count = b"", 0
            with self.lock:
                while self.queue and len(out) + 1516 <= request.out_size:
                    frame = self.queue.pop(0)
                    out += (struct.pack("<H", len(frame)) + frame).ljust(-(-(len(frame) + 2) // 4) * 4, b"\0")
                    count += 1
            return 0, (count,), out
        return 0, (), b""


class App(Client):
    """Программа со своей связью со службой net."""

    def __init__(self, rights: str = "net net.listen", name: str = "app", kind: int = host.PROGRAM) -> None:
        super().__init__(name, kind, rights)
        self.net = self.open("net")

    def do(self, name: str, *args, **more) -> tuple[list, bytes]:
        return self.call(self.net, N[name], *args, timeout=FOREVER, **more)

    @staticmethod
    def pack(address: str, port: int) -> bytes:
        return ip(address).ljust(16, b"\0") + struct.pack("<HH", port, 4)

    @staticmethod
    def unpack(data: bytes) -> tuple[str, int]:
        assert len(data) == 20 and data[18:] == b"\4\0", data
        return ".".join(map(str, data[:4])), struct.unpack_from("<H", data, 16)[0]

    def socket(self, kind: int = TCP) -> int:
        return self.do("OPEN", kind)[0][0]

    def connect(self, address: str, port: int, ms: int = 20000, kind: int = TCP) -> int:
        number = self.socket(kind)
        self.do("CONNECT", number, ms, data=self.pack(address, port))
        return number

    def listen(self, port: int, queue: int = 4) -> int:
        number = self.socket()
        self.do("BIND", number, port)
        self.do("LISTEN", number, queue)
        return number

    def accept(self, number: int, ms: int = 20000) -> tuple[int, tuple]:
        ret, data = self.do("ACCEPT", number, ms, room=20)
        return ret[0], self.unpack(data)

    def send(self, number: int, data: bytes, ms: int = 30000) -> int:
        return self.do("SEND", number, ms, data=data)[0][0]

    def receive_some(self, number: int, room: int = 65536, ms: int = 30000, flags: int = 0) -> bytes:
        ret, data = self.do("RECEIVE", number, ms, flags, room=room)
        assert ret[0] == len(data), (ret, len(data))
        return data

    def receive_all(self, number: int, size: int | None = None, room: int = 65536) -> bytes:
        out = b""
        while size is None or len(out) < size:
            part = self.receive_some(number, room if size is None else min(room, size - len(out)))
            if not part:
                break
            out += part
        return out

    def send_to(self, number: int, address: str, port: int, data: bytes) -> int:
        return self.do("SEND_TO", number, data=self.pack(address, port) + data)[0][0]

    def receive_from(self, number: int, ms: int = 20000, room: int = 65535) -> tuple[bytes, tuple]:
        ret, data = self.do("RECEIVE_FROM", number, ms, 0, room=20 + room)
        assert ret[0] == len(data) - 20
        return data[20:], self.unpack(data[:20])

    def address(self, number: int, whose: int = 0) -> tuple[str, int]:
        return self.unpack(self.do("ADDRESS", number, whose, room=20)[1])

    def find(self, name: str, ms: int = 20000) -> str:
        ret, data = self.do("FIND", ms, data=name.encode(), room=20)
        assert ret[0] == 1
        return self.unpack(data)[0]

    def ready(self, wants: list, ms: int = 0) -> list:
        ret, data = self.do("READY", ms, data=b"".join(struct.pack("<II", *w) for w in wants), room=4 * len(wants))
        masks = list(struct.unpack(f"<{len(wants)}I", data))
        assert ret[0] == sum(m != 0 for m in masks)
        return masks

    def info(self, index: int = 0) -> dict:
        data = self.do("INFO", index, room=200)[1]
        text = lambda part: part.split(b"\0")[0].decode()                               # noqa: E731
        flags, *rest = struct.unpack_from("<I4s4s4s4s4s3I", data, 64)
        names = ("address", "mask", "gateway", "dns", "dns_second")
        return {"link": text(data[:24]), "name": text(data[24:57]), "mac": data[57:63], "flags": flags, "counts": rest[5:],
                **{name: ".".join(map(str, value)) for name, value in zip(names, rest)}}


class NetTest(unittest.TestCase):
    """Общая обстановка: адаптер link.wifi, за ним мир, служба net и программа. online=False — адреса не ждать."""
    online = True
    settings_values = {}

    def setUp(self) -> None:
        self.settings = Settings(**self.settings_values)
        self.link = Link()
        self.world = World(self.link.deliver)
        self.link.world = self.world
        self.prepare()
        self.module = Module("net")
        self.apps = []
        self.app = self.make_app()
        if self.online:
            self.wait_online()
        self.world_checked = True

    def prepare(self) -> None:
        pass

    def make_app(self, **more) -> App:
        app = App(**more)
        self.apps.append(app)
        return app

    def tearDown(self) -> None:
        journal = [line for line in host.journal() if "lwIP" in line]
        for part in [*self.apps, self.module, self.world, self.link, self.settings]:
            part.stop()
        self.assertEqual(journal, [])
        if self.world_checked:
            self.assertEqual(self.world.errors, [])

    def wait_for(self, ready, timeout: float = 20, text: str = "не дождались") -> None:
        end = time.time() + timeout
        while not ready():
            if time.time() > end:
                self.fail(text)
            time.sleep(0.01)

    def wait_online(self, index: int = 0) -> None:
        self.wait_for(lambda: self.app.info(index)["flags"] & N["ONLINE"], text="сеть не поднялась")

    def refused(self, status: str, why: str | None, action, *args, **more) -> OsError:
        with self.assertRaises(OsError) as caught:
            action(*args, **more)
        self.assertEqual(caught.exception.status, E[status])
        if why:
            self.assertEqual(caught.exception.ret[0], N["E_" + why])
        return caught.exception

    @staticmethod
    def aside(action, *args) -> "Aside":
        return Aside(action, *args)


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
