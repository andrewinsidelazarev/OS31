"""Стенд службы bluetooth: настоящие службы bluetooth и input, а контроллер, устройства, настройки и файлы — из Python."""
import struct
import sys
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE)]

import host                                                                             # noqa: E402
from fakes import Crypto, Files, Settings                                               # noqa: E402
from host import ABI, Client, Module, OsError, advance                                  # noqa: E402
from radio import Air, ClassicHid, Device, HidLe, LeDevice, part, word                  # noqa: E402, F401

B = {name[10:]: value for name, value in ABI.items() if name.startswith("BLUETOOTH_")}
I = {name[6:]: value for name, value in ABI.items() if name.startswith("INPUT_")}       # noqa: E741
E = {name[5:]: value for name, value in ABI.items() if name.startswith("OS_E_")}

# Описания кнопок из стандарта USB HID (приложение B) и с настоящих устройств.
KEYBOARD = bytes.fromhex("05010906A101850105071 9E029E715002501750195088102 9501750881 01 9505750105081901290591 02 9501750391 01 9506750815 0025FF05071900 29FF8100 C0".replace(" ", ""))
MEDIA = bytes.fromhex("050C0901A1018502 1500 26FF03 1900 2AFF03 7510 9501 8100 C0".replace(" ", ""))
MOUSE = bytes.fromhex("05010902A1018503 0901A100 0509 1901 2905 1500 2501 9505 7501 8102 9501 7503 8101 0501 0930 0931 1601F8 26FF07 750C 9502 8106 0938 1581 257F 7508 9501 8106 "
                      "050C 0A3802 9501 8106 C0 C0".replace(" ", ""))
PLAIN_MOUSE = bytes.fromhex("05010902A1010901A100 0509 1901 2903 1500 2501 9503 7501 8102 9501 7505 8101 0501 0930 0931 0938 1581 257F 7508 9503 8106 C0 C0".replace(" ", ""))
GAMEPAD = bytes.fromhex("05010905A1018501 0930 0931 0932 0935 1500 27FFFF0000 7510 9504 8102 0502 1500 26FF03 09C5 750A 9501 8102 7506 8103 09C4 750A 8102 7506 8103 "
                        "0501 0939 1501 2508 3500 463B01 6614 7504 9501 8142 7504 8103 6500 0509 1901 290A 1500 2501 7501 950A 8102 7506 9501 8103 C0".replace("6614 ", "661400").replace(" ", ""))


class User(Client):
    """Программа с правом bluetooth: настройки или консоль."""

    def __init__(self, name: str = "console", rights: str = "bluetooth bluetooth.listen bluetooth.data", watch: bool = True) -> None:
        super().__init__(name, host.PROGRAM, rights)
        self.link, self.news = self.open("bluetooth"), self.port()
        if watch and "bluetooth" in rights.split(" "):
            self.call(self.link, B["WATCH"], give=self.news)
        self.kept = []

    def ask(self, name: str, *args, **more):
        return self.call(self.link, B[name], *args, **more)

    def state(self) -> tuple[int, int, int]:
        return tuple(self.ask("STATE")[0][:3])

    def details(self) -> dict:
        address, question, kind, code, device, peer, _ = struct.unpack("<6sBBI6sBB", self.ask("STATE", room=100)[1])
        return dict(address=address, question=question, kind=kind, code=code, device=device + bytes((peer,)))

    def devices(self) -> list[dict]:
        out = []
        while True:
            ret, data = self.ask("DEVICES", len(out), room=5 * 76)
            for at in range(0, len(data), 76):
                address, kind, flags, signal, battery, why, name = struct.unpack_from("<7sBBbBB64s", data, at)
                out.append(dict(peer=address, kind=kind, flags=flags, signal=signal, battery=battery, why=why, name=name.split(b"\0")[0].decode()))
            if len(out) >= ret[0]:
                return out

    def device(self, name: str) -> dict:
        return next((d for d in self.devices() if d["name"] == name), {})

    def event(self, code: int, timeout: float = 10, step: int = 0) -> tuple:
        """Дождаться события. Прочие — отложить. step — сколько мс прибавлять к времени ОС, пока его нет."""
        for index, event in enumerate(self.kept):
            if event[0] == code:
                return self.kept.pop(index)
        end = time.time() + timeout
        while (left := end - time.time()) > 0:
            got = self.receive(self.news, 10 if step else int(left * 1000) + 1)
            if step and not got:
                advance(step)
            if got:
                event = (got[0].code, *got[0].arg)
                if event[0] == code:
                    return event
                if event[0] != B["CHANGED"]:
                    self.kept.append(event)
        raise AssertionError(f"нет события {code}")

    def take(self, number: int) -> list[dict]:
        out = []
        data = self.ask("TAKE", number, room=4096)[1]
        while data:
            peer, signal, moment, value, size = struct.unpack_from("<7sbIHH", data)
            out.append(dict(peer=peer, signal=signal, time=moment, value=value, data=data[16:16 + size]))
            data = data[(16 + size + 3) // 4 * 4:]
        return out


class Listener(Client):
    """Программа, которая слушает клавиатуры и мыши."""

    def __init__(self) -> None:
        super().__init__("listener", host.PROGRAM, "input")
        self.link, self.news = self.open("input"), self.port()
        self.call(self.link, I["LISTEN"], give=self.news)

    def events(self, count: int = 1, timeout: float = 5) -> list[tuple]:
        """Столько событий о клавишах, мышах и геймпадах; появление устройств — не в счёт."""
        out, end = [], time.time() + timeout
        while len(out) < count and time.time() < end:
            got = self.receive(self.news, 50)
            if got and got[0].code not in (I["EV_ATTACHED"], I["EV_DETACHED"]):
                out.append((got[0].code, *got[0].arg))
        return out

    def keys(self, count: int) -> list[tuple]:
        """Клавиши: код, нажата ли, знак."""
        return [(e[2] & 0xFF, bool(e[2] & I["PRESSED"]), chr(e[3]) if e[3] else "") for e in self.events(count)]

    def devices(self) -> list[tuple]:
        out = []
        while True:
            try:
                ret, data = self.call(self.link, I["DEVICES"], len(out), room=64)
            except OsError:
                return out
            out.append((ret[1], data.decode()))


class BluetoothTest(unittest.TestCase):
    settings_at_start: dict = {}

    def setUp(self) -> None:
        self.parts = []
        self.settings = self.add(Settings(**{"bluetooth.on": "1"} | self.settings_at_start))   # само радио не включается
        self.files = self.add(Files())
        self.crypto = self.add(Crypto())
        self.input = self.add(Module("input"))
        self.air = self.add(Air())
        self.service = self.add(Module("bluetooth"))
        self.addCleanup(self.finish)
        self.user = User()
        self.listener = Listener()

    def add(self, one):
        self.parts.append(one)
        return one

    def finish(self) -> None:
        for one in reversed(self.parts):
            one.stop()
        host.forget()
        journal = "\n".join(host.journal())
        print(journal)
        self.assertEqual(self.air.broken, [])
        self.assertNotIn("panicked", journal)

    def until(self, what, why: str = "не дождались", timeout: float = 10, step: int = 0):
        """Дождаться, пока получится; step — сколько мс прибавлять к времени ОС за каждую попытку."""
        end = time.time() + timeout
        while time.time() < end:
            if got := what():
                return got
            if step:
                advance(step)
            time.sleep(0.01)
        self.fail(why)

    def ready(self) -> None:
        self.until(lambda: self.user.state()[0] == B["READY"], "адаптер не включился")

    def pair(self, device: Device, code=None, why: str = "NONE", step: int = 0) -> dict:
        """Сопрячь. code — что сделать, когда спросят о числе."""
        self.ready()
        if device.air is None:
            self.air.add(device)
        elif device.kind and device.handle is None:
            device.call()                                                               # человек нажал на нём кнопку сопряжения
        self.user.ask("PAIR", data=device.peer)
        if code:
            asked = self.user.event(B["ASKS"])
            code(*asked[1:3])
        self.assertEqual(self.user.event(B["PAIRED"], 30, step)[1], B["WHY_" + why])
        return self.user.device(device.name)

    def connected(self, device: Device) -> None:
        self.until(lambda: self.user.device(device.name).get("flags", 0) & B["CONNECTED"], f"{device.name} не соединилось", step=20)

    def type(self, device, text: str, report=1) -> None:
        """Набрать на клавиатуре LE буквы и цифры."""
        for letter in text:
            code = 4 + ord(letter) - 97 if letter.isalpha() else 30 + (int(letter) - 1) % 10
            device.report(report, bytes((0, 0, code, 0, 0, 0, 0, 0)))
            device.report(report, bytes(8))
