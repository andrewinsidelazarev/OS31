"""Эфир Bluetooth на ПК: контроллер (интерфейс hci.chip) и устройства вокруг него.

Контроллер ведёт себя по стандарту и строго: приказ раньше ответа на прежний, лишний пакет или пакет без связи — ошибка службы, и
проверка её увидит (Air.broken). Устройства — настоящие собеседники: сопрягаются, шифруются, отвечают на вопросы о себе.
"""
import os
import struct
import sys
import threading
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE)]

import host                                                                             # noqa: E402
import keys                                                                             # noqa: E402
import reference                                                                        # noqa: E402
from host import ABI, Service                                                           # noqa: E402

H = {name[4:]: value for name, value in ABI.items() if name.startswith("HCI_")}
OUR_ADDRESS = bytes.fromhex("021122334456")[::-1]


def word(*numbers: int) -> bytes:
    return struct.pack(f"<{len(numbers)}H", *numbers)


def part(kind: int, data: bytes) -> bytes:
    """Часть объявления: длина, вид, содержимое."""
    return bytes((len(data) + 1, kind)) + data


class Device:
    """Устройство в эфире. kind: 0 — Classic, 1 — LE, 2 — LE с придуманным адресом."""

    count = 0

    def __init__(self, name: str, kind: int) -> None:
        Device.count += 1
        self.address = bytes((Device.count, 0x22, 0x33, 0x44, 0x55, 0xC6))              # младший байт — первый
        self.name, self.kind, self.air, self.handle = name, kind, None, None
        self.secure, self.near = False, True
        self.part = b""
        self.log = []                                                                   # что было: для проверок

    @property
    def peer(self) -> bytes:
        return self.address + bytes((self.kind,))

    def text(self) -> str:
        return ":".join(f"{b:02X}" for b in self.address[::-1])

    # ---- Пакеты ----

    def send(self, channel: int, data: bytes, size: int = 27) -> None:
        whole = word(len(data), channel) + data
        with self.air.lock:
            if self.handle is None:
                return
            for at in range(0, len(whole), size):
                piece = whole[at:at + size]
                self.air.put(bytes((H["DATA"],)) + word(self.handle | (0x1000 if at else 0x2000), len(piece)) + piece)

    def packet(self, head: int, data: bytes) -> None:
        self.part = data if head & 0x3000 != 0x1000 else self.part + data
        if len(self.part) >= 4 and len(self.part) == 4 + struct.unpack_from("<H", self.part)[0]:
            whole, self.part = self.part, b""
            self.receive(struct.unpack_from("<H", whole, 2)[0], whole[4:])

    def receive(self, channel: int, data: bytes) -> None:
        raise NotImplementedError

    def connected(self) -> None:
        pass

    def closed(self) -> None:
        self.handle, self.secure, self.part = None, False, b""

    def leave(self, reason: int = 0x13) -> None:
        """Устройство прощается или пропадает."""
        with self.air.lock:
            if self.handle is not None:
                self.air.hang(self, reason)


class Air(Service):
    """Контроллер. rooms — сколько пакетов помещается: (Classic, LE); lazy — освобождать место, только когда оно кончилось."""

    def __init__(self, *devices, rooms: tuple = (4, 3), lazy: bool = False) -> None:
        self.devices, self.lock, self.rooms, self.lazy = [], threading.RLock(), rooms, lazy
        self.broken, self.commands, self.watcher, self.powers = [], [], 0, 0
        self.trouble = None                                                             # "silent", "broken" — не включается
        self.twice = 0
        self.refused = {}                                                               # приказ → код отказа
        self.reset()
        for device in devices:
            self.add(device)
        super().__init__("hci", "hci.chip", self.answer)

    def add(self, device: Device) -> Device:
        with self.lock:
            device.air = self
            self.devices.append(device)
            self.sound()
        return device

    def reset(self) -> None:
        self.queue, self.scanning, self.once, self.said = [], False, False, set()
        self.dialing, self.page, self.next, self.inside = None, 0, 0x40, {}
        self.inquiring, self.naming = False, None
        self.music, self.policy, self.window = False, {}, 0                             # идёт ли музыка; что разрешено связи; какую долю времени слушает поиск
        self.masters = set()                                                            # чьи связи ведёт само устройство, а не мы
        for device in self.devices:
            if device.handle is not None:
                device.closed()
        self.links = {}

    @property
    def on(self) -> bool:
        return bool(self.watcher)

    # ---- Обмен со службой ----

    def receive(self, *args, **more):
        got = super().receive(*args, **more)
        if got and not got[0].token and got[0].code == host.DISCONNECT:
            with self.lock:
                self.watcher = 0
                self.reset()
        return got

    def put(self, message: bytes) -> None:
        with self.lock:
            self.queue.append(message)
            if len(self.queue) == 1 and self.watcher:
                self.post(self.watcher, H["MESSAGES"])

    def event(self, code: int, body: bytes) -> None:
        self.put(bytes((H["EVENT"], code, len(body))) + body)

    def answer(self, request, data):
        with self.lock:
            if request.code == H["WATCH"]:
                if self.watcher and self.watcher != request.passed:
                    self.close(self.watcher)
                self.watcher = request.passed
                self.powers += 1
                self.reset()
                if self.trouble != "silent":
                    self.post(self.watcher, H["CHANGED"], H["BROKEN"] if self.trouble else H["READY"])
                return 0, (), b""
            if request.code == H["TAKE"]:
                out, count = b"", 0
                while self.queue and len(out) + len(self.queue[0]) + 5 <= request.out_size:
                    message = self.queue.pop(0)
                    out += word(len(message)) + message
                    out += bytes(-len(out) % 4)
                    count += 1
                return 0, (count,), out
            if request.code == H["SEND"]:
                at = 0
                while at < len(data):
                    size, = struct.unpack_from("<H", data, at)
                    self.message(data[at + 2:at + 2 + size])
                    at = (at + 2 + size + 3) // 4 * 4
                return 0, (), b""
            if request.code == H["SOUND"]:
                self.music = bool(request.arg[0])
                return 0, (), b""
        return ABI["OS_E_NO_OPERATION"], (), b""

    def message(self, message: bytes) -> None:
        if message[0] == H["COMMAND"]:
            code, size = struct.unpack_from("<HB", message, 1)
            if size != len(message) - 4:
                self.broken.append(f"длина приказа {code:04x}")
            self.commands.append((code, message[4:]))
            self.command(code, message[4:])
        elif message[0] == H["DATA"]:
            head, size = struct.unpack_from("<HH", message, 1)
            device = self.links.get(head & 0xFFF)
            if device is None:
                return                                                                  # связь только что кончилась
            le = int(device.kind != 0)
            if size != len(message) - 5 or size > (251 if le else 1021):
                self.broken.append(f"длина пакета {size}")
            self.inside.setdefault(device, 0)
            self.inside[device] += 1
            same = [d for d in self.inside if bool(d.kind) == bool(device.kind)]
            if sum(self.inside[d] for d in same) > self.rooms[le]:
                self.broken.append("пакетов больше, чем места")
            if not self.lazy or sum(self.inside[d] for d in same) == self.rooms[le]:
                for one in same:
                    if self.inside[one]:
                        self.event(0x13, b"\1" + word(one.handle, self.inside[one]))
                        self.inside[one] = 0
            device.packet(head, message[5:])

    def nameless(self, why: int = 4) -> None:
        """Устройство, у которого спрашивали имя, так и не ответило."""
        with self.lock:
            address, self.naming = self.naming, None
            if address:
                self.event(0x07, bytes((why,)) + address + bytes(248))

    # ---- Приказы ----

    def done(self, code: int, body: bytes = b"", status: int = 0) -> None:
        self.event(0x0E, b"\1" + word(code) + bytes((status,)) + body)

    def begun(self, code: int, status: int = 0) -> None:
        self.event(0x0F, bytes((status, 1)) + word(code))

    def by_address(self, address: bytes, le: bool) -> Device | None:
        return next((d for d in self.devices if d.address == address and bool(d.kind) == le and d.near), None)

    def command(self, code: int, data: bytes) -> None:
        if code in self.refused:
            self.begun(code, self.refused[code]) if code in (0x0405, 0x0411, 0x0413, 0x200D, 0x2019, 0x0401, 0x0419, 0x0406) else self.done(code, b"", self.refused[code])
        elif code == 0x1009:
            self.done(code, OUR_ADDRESS)
        elif code == 0x1005:
            self.done(code, struct.pack("<HBHH", 1021, 0, self.rooms[0], 0))
        elif code == 0x2002:
            self.done(code, struct.pack("<HB", 251, self.rooms[1]))
        elif code == 0x200B:
            self.window = struct.unpack_from("<HH", data, 1)[::-1]
            self.done(code)
        elif code == 0x0809:
            self.done(code, data + bytes((self.links.get(struct.unpack("<H", data)[0]) in self.masters,)))
        elif code == 0x080B:
            self.begun(code)
            self.masters = {device for device in self.masters if device.address != data[:6]}
            self.event(0x12, b"\0" + data)
        elif code == 0x080D:
            handle, self.policy[handle] = struct.unpack("<HH", data)[0], struct.unpack("<HH", data)[1]
            self.done(code, data[:2])
        elif code == 0x0804:
            self.begun(code)
            self.event(0x14, b"\0" + data + bytes(3))
        elif code == 0x200C:
            self.scanning, self.once, self.said = bool(data[0]), bool(data[1]), set()
            self.done(code)
            self.sound()
        elif code == 0x200D:
            if self.scanning or self.dialing:
                self.broken.append("соединение во время поиска")
            self.begun(code)
            self.dialing = data[6:12] + bytes((1 + data[5],))
            self.sound()
        elif code == 0x200E:
            if not self.dialing:
                self.done(code, b"", 0x0C)
                return
            self.dialing = None
            self.done(code)
            self.event(0x3E, struct.pack("<BBHBB6sHHHB", 1, 2, 0, 0, 0, bytes(6), 0, 0, 0, 0))
        elif code == 0x0406:
            device = self.links.get(struct.unpack_from("<H", data)[0])
            self.begun(code, 0 if device else 2)
            if device:
                self.hang(device, 0x16)
            else:
                self.twice += 1                                                         # связь только что кончилась сама, или её рвут дважды
        elif code == 0x2019:
            handle, mark, ediv, key = struct.unpack("<H8s2s16s", data)
            self.begun(code)
            device = self.links.get(handle)
            if device:
                why = device.encrypt(key, ediv + mark)
                if why is not None:
                    device.secure = not why
                    self.event(0x08, struct.pack("<BHB", why, handle, not why))
                    if not why:
                        device.encrypted()
        elif code == 0x2013:
            self.begun(code)
            device = self.links.get(struct.unpack_from("<H", data)[0])
            if device:
                device.log.append(("темп", struct.unpack_from("<HHHH", data, 2)))
                self.event(0x3E, b"\3\0" + data[:2] + data[4:10])
        elif code == 0x2020:
            self.done(code, data[:2])
            device = self.links.get(struct.unpack_from("<H", data)[0])
            if device:
                device.log.append(("темп", struct.unpack_from("<HHHH", data, 2)))
        # ---- Classic ----
        elif code == 0x0401:
            self.begun(code)
            self.inquiring = True
            for device in [d for d in self.devices if d.near and not d.kind and d.open]:
                device.found()
        elif code == 0x0402:
            self.inquiring = False
            self.done(code)
        elif code in (0x0405, 0x0419) and self.naming:                                   # звать он умеет только одного: и ради имени, и ради связи
            self.begun(code, 0x0C)
        elif code == 0x041A:
            self.done(code, data[:6], 0 if self.naming == data[:6] else 0x12)
            self.nameless(2)
        elif code == 0x0419:
            self.begun(code)
            device = self.by_address(data[:6], False)
            if device and not device.listening:                                         # не слышит нас: контроллер зовёт его несколько секунд
                self.naming = data[:6]
                return
            self.event(0x07, bytes((0 if device else 4,)) + data[:6] + (device.name.encode() if device else b"").ljust(248, b"\0"))
        elif code == 0x0C1A:
            self.page = data[0]
            self.done(code)
        elif code == 0x0405:
            self.begun(code)
            device = self.by_address(data[:6], False)
            if device and device.listening:
                self.join(device)
            else:
                self.event(0x03, struct.pack("<BH6sBB", 4, 0, data[:6], 1, 0))
        elif code in (0x0409, 0x040A):
            self.begun(code)
            device = self.by_address(data[:6], False)
            if code == 0x0409 and device:
                self.join(device)
            else:
                self.event(0x03, struct.pack("<BH6sBB", data[6], 0, data[:6], 1, 0))
                if device:
                    device.log.append("не пустили")
        elif code in (0x0411, 0x0413):
            handle, = struct.unpack_from("<H", data)
            device = self.links.get(handle)
            self.begun(code, 0 if device else 2)
            if device and code == 0x0411:
                self.event(0x17, device.address)
            elif device:
                device.secure = device.known is not None and device.trusted
                self.event(0x08, struct.pack("<BHB", 0 if device.secure else 0x05, handle, device.secure))
        elif code == 0x1408:
            device = self.links.get(struct.unpack_from("<H", data)[0])
            self.done(code, data[:2] + bytes((device.key_size if device else 16,)))
        elif code in (0x040B, 0x040C, 0x040D, 0x040E, 0x042B, 0x0434, 0x042C, 0x042D):
            self.done(code, data[:6])
            device = self.by_address(data[:6], False)
            if device:
                device.told(code, data[6:])
        else:
            self.done(code)

    # ---- Соединения ----

    def join(self, device: Device) -> None:
        self.next += 1
        device.handle = self.next | (0 if device.kind else 0x800)
        self.links[device.handle] = device
        if device.kind:
            self.event(0x3E, struct.pack("<BBHBB6sHHHB", 1, 0, device.handle, 0, device.kind - 1, device.address, 12, 0, 300, 0))
        else:
            self.event(0x03, struct.pack("<BH6sBB", 0, device.handle, device.address, 1, 0))
        device.connected()

    def hang(self, device: Device, reason: int) -> None:
        handle = device.handle
        self.links.pop(handle, None)
        self.inside.pop(device, None)
        device.closed()
        self.event(0x05, struct.pack("<BHB", 0, handle, reason))
        self.sound()

    def sound(self) -> None:
        """Кто сейчас объявляет о себе, того услышать; кого звали — соединить."""
        with self.lock:
            for device in self.devices:
                if not device.kind or not device.near or device.handle is not None or not device.calling:
                    continue
                if self.dialing == device.peer and device.joins:
                    self.dialing = None
                    self.join(device)
                elif self.scanning and device not in self.said:
                    self.said.add(device)
                    self.advertise(device)

    def advertise(self, device: Device, data: bytes | None = None) -> None:
        with self.lock:
            if not self.scanning:
                return
            for event, body in [(device.event, device.advert if data is None else data), (4, device.answer)][:1 if data is not None or not device.answer else 2]:
                self.event(0x3E, bytes((2, 1, event, device.kind - 1)) + device.address + bytes((len(body),)) + body + bytes((device.signal & 0xFF,)))


class LeDevice(Device):
    """Устройство LE. able — чем сверять число: 3 — нечем, 2 — клавиши, 0 — экран, 1 — экран и «да», 4 — экран и клавиши. new — умеет новый
    способ сопряжения. private — меняет адрес."""

    def __init__(self, name: str, look: int = 0, able: int = 3, new: bool = True, private: bool = False, advert: bytes = b"", title: str | None = None) -> None:
        super().__init__(name, 2)
        self.able, self.new, self.private, self.signal = able, new, private, -50
        self.calling, self.joins, self.event = True, True, 0
        self.advert = part(1, b"\6") + (part(0x19, word(look)) if look else b"") + advert
        self.answer = part(9, (name if title is None else title).encode())
        self.bond, self.resolve, self.identity = None, os.urandom(16), self.peer
        self.table, self.mtu, self.size = [], 247, 16
        self.code = None                                                                # что набрал человек
        self.shown = None                                                               # что на экране устройства
        self.lies = None                                                                # как ведёт себя обманщик
        self.keys_gone = False
        if private:
            self.move()
        self.service(0x1800)
        self.value(0x2A00, 0x02, name.encode())
        self.value(0x2A01, 0x02, word(look))

    def move(self) -> None:
        """Придумать новый адрес, по которому узнает только тот, у кого есть ключ."""
        number = bytearray(os.urandom(3))
        number[0] = number[0] & 0x3F | 0x40
        self.address = (bytes(number) + keys.ah(self.resolve, bytes(number)))[::-1]

    def call(self) -> None:
        """Проснуться и объявить о себе."""
        with self.air.lock:
            self.calling = True
            self.air.said.discard(self)
            self.air.sound()

    # ---- Таблица величин ----

    def row(self, uuid: bytes, value) -> int:
        self.table.append([uuid, value])
        return len(self.table)

    def service(self, uuid: int | bytes) -> None:
        self.row(word(0x2800), word(uuid) if isinstance(uuid, int) else uuid)

    def value(self, uuid: int | bytes, abilities: int, value, notes=()) -> int:
        uuid = word(uuid) if isinstance(uuid, int) else uuid
        number = len(self.table) + 2
        self.row(word(0x2803), bytes((abilities,)) + word(number) + uuid)
        self.row(uuid, value)
        self.abilities = getattr(self, "abilities", {})
        self.abilities[number] = abilities
        if abilities & 0x30:
            self.row(word(0x2902), b"\0\0")
        for note, data in notes:
            self.row(word(note), data)
        return number

    def notify(self, number: int, data: bytes, code: int = 0x1B) -> None:
        self.send(4, bytes((code,)) + word(number) + data)

    def att(self, data: bytes) -> None:
        code, rows = data[0], self.table
        fail = lambda number, why: self.send(4, bytes((1, code)) + word(number, why)[:3])   # noqa: E731
        if code == 0x02:
            self.mtu = min(247, struct.unpack_from("<H", data, 1)[0])
            self.send(4, b"\3" + word(247))
        elif code in (0x10, 0x08):
            first, last = struct.unpack_from("<HH", data, 1)
            found, size = [], 0
            for number in range(first, min(last, len(rows)) + 1):
                uuid, value = rows[number - 1]
                if uuid != data[5:]:
                    continue
                end = next((n - 1 for n in range(number + 1, len(rows) + 1) if rows[n - 1][0] == word(0x2800)), 0xFFFF)
                line = word(number) + (word(end) if code == 0x10 else b"") + value
                if found and (len(line) != size or 2 + size * (len(found) + 1) > self.mtu):
                    break
                size = len(line)
                found.append(line)
            self.send(4, bytes((code + 1, size)) + b"".join(found)) if found else fail(first, 0x0A)
        elif code == 0x04:
            first, last = struct.unpack_from("<HH", data, 1)
            found = [word(n) + rows[n - 1][0] for n in range(first, min(last, len(rows)) + 1)]
            found = [line for line in found if len(line) == len(found[0])][:(self.mtu - 2) // (len(found[0]) if found else 1)]
            self.send(4, bytes((5, 1 if len(found[0]) == 4 else 2)) + b"".join(found)) if found else fail(first, 0x0A)
        elif code in (0x0A, 0x0C):
            number = struct.unpack_from("<H", data, 1)[0]
            at = struct.unpack_from("<H", data, 3)[0] if code == 0x0C else 0
            if not 0 < number <= len(rows):
                return fail(number, 0x01)
            value = rows[number - 1][1]
            value = value() if callable(value) else value
            if isinstance(value, int):
                return fail(number, value)                                              # вместо значения — код отказа
            if at > len(value):
                return fail(number, 0x07)
            self.send(4, bytes((code + 1,)) + value[at:at + self.mtu - 1])
        elif code in (0x12, 0x52):
            number = struct.unpack_from("<H", data, 1)[0]
            self.log.append(("запись", number, data[3:]))
            if code == 0x12:
                if self.abilities.get(number, 8) & 8:
                    rows[number - 1][1] = data[3:]
                    self.send(4, b"\x13")
                else:
                    fail(number, 0x03)
        elif code == 0x1E:
            self.log.append("получили")
        elif code & 1:
            self.log.append(("ответ", data))

    # ---- Сопряжение ----

    def receive(self, channel: int, data: bytes) -> None:
        if channel == 4:
            self.att(data)
        elif channel == 6:
            self.smp(data)
        else:
            self.log.append(("служебное", data))

    def say(self, code: int, data: bytes) -> None:
        self.send(6, bytes((code,)) + data)

    def type(self, code: int) -> None:
        """Человек набрал число и нажал Enter."""
        with self.air.lock:
            self.code = code
            waiting, self.waiting = self.waiting, None
            if waiting:
                waiting()

    def with_code(self, action) -> None:
        """Продолжить, когда число набрано или показано."""
        if self.way == "trust" or self.code is not None:
            action()
        else:
            self.waiting = action

    def smp(self, data: bytes) -> None:
        code, body = data[0], data[1:]
        me, you = bytes((self.kind - 1,)) + self.address[::-1], b"\0" + OUR_ADDRESS[::-1]
        if code == 1:
            self.request, self.waiting, self.code, self.round, self.shown = data, None, None, 0, None
            io, _, auth, size, first, second = body
            new = self.new and bool(auth & 8)
            self.response = bytes((2, self.able, 0, 5 | (8 if new else 0), self.size, first & 1, second & 3))
            self.fresh = new
            self.way = {3: "trust", 2: "keys", 0: "screen", 1: "compare" if new else "screen", 4: "compare" if new else "keys"}[self.able]
            if self.way == "screen":
                self.shown = self.code = int.from_bytes(os.urandom(4), "big") % 1000000
            if self.lies == "huge keys":
                self.response = self.response[:5] + b"\7\7"
            self.say(2, self.response[1:])
        elif code == 5:
            self.log.append(("отказ", body[0]))
        elif code == 0x0C:                                                              # новый способ: обмен открытыми ключами
            self.secret = int.from_bytes(os.urandom(31), "big") + 1
            point = reference.multiply(32, self.secret, reference.CURVES[32][3])
            other = int.from_bytes(body[:32], "little"), int.from_bytes(body[32:], "little")
            assert reference.on_curve(32, other)
            mine = reference.little(32, *point)
            if self.lies == "not on curve":
                mine = bytes((mine[0] ^ 1,)) + mine[1:]
            if self.lies == "mirror":
                mine = body
            self.shared = reference.multiply(32, self.secret, other)[0].to_bytes(32, "big")
            self.pa, self.pb = body[31::-1], mine[31::-1]
            self.say(0x0C, mine)
            if self.way in ("trust", "compare"):
                self.nb = os.urandom(16)
                self.say(3, keys.f4(self.pb, self.pa, self.nb, 0)[::-1])
        elif code == 3:
            self.theirs = body[::-1]
            def confirm() -> None:
                self.nb = os.urandom(16)
                if self.fresh:
                    self.say(3, keys.f4(self.pb, self.pa, self.nb, 0x80 | self.code >> self.round & 1)[::-1])
                else:
                    self.say(3, self.c1(self.nb)[::-1])
            self.with_code(confirm)
        elif code == 4:
            na = body[::-1]
            if not self.fresh:
                if self.c1(na) != self.theirs:
                    self.say(5, b"\4")
                    return
                self.say(4, self.nb[::-1])
                self.expect = keys.s1((self.code or 0).to_bytes(16, "big"), self.nb, na)[-self.size:].rjust(16, b"\0"), bytes(10)
                return
            if self.way in ("keys", "screen"):
                if keys.f4(self.pa, self.pb, na, 0x80 | self.code >> self.round & 1) != self.theirs:
                    self.say(5, b"\4")
                    return
                self.round += 1
            self.na = na
            if self.way == "compare":
                self.shown = keys.g2(self.pa, self.pb, na, self.nb) % 1000000
            self.say(4, (bytes((self.nb[0] ^ 1,)) + self.nb[1:] if self.lies == "wrong number" else self.nb)[::-1])
        elif code == 0x0D:
            number = ((self.code or 0) if self.way in ("keys", "screen") else 0).to_bytes(16, "big")
            check, key = keys.f5(self.shared, self.na, self.nb, you, me)
            if keys.f6(check, self.na, self.nb, number, self.request[3:0:-1], you, me)[::-1] != body:
                self.say(5, b"\x0B")
                return
            self.expect = key, bytes(10)
            self.say(0x0D, keys.f6(check, self.nb, self.na, number, self.response[3:0:-1], me, you)[::-1])
        elif code in (6, 7):
            self.log.append(("ключ", code))

    def c1(self, number: bytes) -> bytes:
        return keys.c1((self.code or 0).to_bytes(16, "big"), number, self.request[::-1], self.response[::-1], 0, self.kind - 1, OUR_ADDRESS[::-1], self.address[::-1])

    def encrypt(self, key: bytes, mark: bytes) -> int | None:
        """Чем кончилось включение шифрования: 0 — получилось."""
        self.pairing = getattr(self, "expect", None) is not None
        want = self.expect if self.pairing else self.bond
        if not self.pairing and (self.keys_gone or not want):
            return 0x06
        return 0 if (key[::-1], mark) == want else 0x3D

    def encrypted(self) -> None:
        if not self.pairing:
            self.ready()
            return
        if self.fresh:
            self.bond = self.expect
        else:
            key, mark = os.urandom(self.size).rjust(16, b"\0"), os.urandom(10)
            self.bond = key, mark
            self.say(6, key[::-1])
            self.say(7, mark)
        self.expect, self.keys_gone = None, False
        self.say(8, self.resolve[::-1] if self.private else bytes(16))
        self.say(9, bytes((self.identity[6] - 1,)) + self.identity[:6])
        self.ready()

    def ready(self) -> None:
        pass

    def closed(self) -> None:
        super().closed()
        self.expect = None
        for row in self.table:
            if row[0] == word(0x2902):
                row[1] = b"\0\0"
        self.calling = self.stays
    stays = False                                                                       # после разрыва звать снова сразу


class HidLe(LeDevice):
    """Клавиатура, мышь или геймпад LE. reports — номера входящих отчётов, lights — номер исходящего."""

    def __init__(self, name: str, look: int, map: bytes, reports=(1,), lights: int | None = None, **more) -> None:
        super().__init__(name, look, advert=part(3, word(0x1812)), **more)
        self.battery = [87]
        self.service(0x180F)
        self.battery_row = self.value(0x2A19, 0x12, lambda: bytes(self.battery))
        self.service(0x1812)
        self.value(0x2A4A, 0x02, b"\x11\1\0\3")
        self.value(0x2A4B, 0x02, map)
        self.value(0x2A4E, 0x06, b"\1")
        self.inputs = {number: self.value(0x2A4D, 0x12, bytes(8), [(0x2908, bytes((number, 1)))]) for number in reports}
        self.output = self.value(0x2A4D, 0x0E, b"\0", [(0x2908, bytes((lights, 2)))]) if lights is not None else None
        self.value(0x2A4C, 0x04, b"\0")

    def report(self, number: int, data: bytes) -> None:
        self.notify(self.inputs[number], data)

    def lit(self) -> list:
        return [entry[2] for entry in self.log if entry[0] == "запись" and entry[1] == self.output]


class ClassicHid(Device):
    """Клавиатура или мышь Classic. old — сопряжение по старинке, общим числом."""

    def __init__(self, name: str, look: int, map: bytes, able: int = 3, old: bool = False, tell_name: bool = True) -> None:
        super().__init__(name, 0)
        self.look, self.map, self.able, self.old, self.tell_name = look, map, able, old, tell_name
        self.open = self.listening = True                                               # видно при поиске; откликается на вызов
        self.known, self.trusted, self.key_size, self.signal = None, False, 16, -40
        self.code, self.pin, self.channels, self.order, self.waits = None, None, {}, 0, []
        self.hid, self.group = True, 5                                                  # 5 — «периферия» в классе устройства
        self.psms = (1, 0x11, 0x13)
        self.unencrypted = False                                                        # самозванец: шлёт нажатия, не шифруясь

    def found(self) -> None:
        look = bytes((self.look, self.group, 0))
        if self.tell_name:
            body = b"\1" + self.address + b"\1\0" + look + word(0x1234) + bytes((self.signal & 0xFF,)) + part(9, self.name.encode())
            self.air.event(0x2F, body.ljust(255, b"\0"))
        else:
            self.air.event(0x22, b"\1" + self.address + b"\1\0" + look + word(0x1234) + bytes((self.signal & 0xFF,)))

    # ---- Сопряжение: его ведут контроллеры, хозяин лишь отвечает на вопросы ----

    def told(self, code: int, data: bytes) -> None:
        event = self.air.event
        if code == 0x040B:                                                              # вот ключ
            self.finish(0 if self.known == data and not self.unencrypted else 0x06 if self.known is None else 0x05)
        elif code == 0x040C:                                                            # ключа нет: сопрягаться
            if not self.pairing_mode:
                self.finish(0x06)
            elif self.old:
                event(0x16, self.address)
            else:
                event(0x31, self.address)
        elif code == 0x042B:
            assert data == b"\1\0\5"
            event(0x32, self.address + bytes((self.able, 0, 5)))
            self.number = int.from_bytes(os.urandom(4), "big") % 1000000
            if self.able == 2:
                event(0x3B, self.address + struct.pack("<I", self.number))
            else:
                event(0x33, self.address + struct.pack("<I", self.number))
        elif code == 0x042C:
            self.agree()
        elif code == 0x042D:
            event(0x36, b"\5" + self.address)
            self.finish(5)
        elif code == 0x040D:
            self.pin = data[1:1 + data[0]].decode()
            if self.look & 0x40 == 0:
                self.agree(self.pin == "0000")
        else:
            self.log.append(("отказ", code))
            self.finish(0x18)
    pairing_mode = True

    def type(self, code: int) -> None:
        with self.air.lock:
            self.agree(code == (int(self.pin) if self.old else self.number))

    def agree(self, good: bool = True) -> None:
        if not self.old:
            self.air.event(0x36, bytes((0 if good else 5,)) + self.address)
        if good:
            self.known = os.urandom(16)
            self.air.event(0x18, self.address + self.known + bytes((0 if self.old else 5 if self.able != 3 else 4,)))
        self.finish(0 if good else 5)

    def finish(self, why: int) -> None:
        self.trusted = why == 0
        if self.handle is not None:
            self.air.event(0x06, struct.pack("<BH", why, self.handle))

    # ---- Каналы ----

    def come(self) -> None:
        """Проснуться и позвать самому."""
        with self.air.lock:
            self.air.event(0x04, self.address + bytes((self.look, self.group, 0, 1)))
            self.calls = True

    calls = False

    def connected(self) -> None:
        if self.calls:
            self.calls = False
            if self.unencrypted:
                self.ask(0x11)
            else:
                self.waits.append(0x11)
                self.ask(0x11)

    def ask(self, psm: int) -> None:
        self.order += 1
        mine = 0x70 + self.order
        self.channels[mine] = {"psm": psm, "theirs": 0, "ready": 0}
        self.signal_out(2, self.order, word(psm, mine))

    def signal_out(self, code: int, order: int, data: bytes) -> None:
        self.send(1, bytes((code, order)) + word(len(data)) + data)

    def closed(self) -> None:
        super().closed()
        self.channels, self.trusted = {}, False

    def channel(self, psm: int) -> int | None:
        return next((mine for mine, one in self.channels.items() if one["psm"] == psm and one["ready"] == 3), None)

    def receive(self, channel: int, data: bytes) -> None:
        if channel != 1:
            one = self.channels.get(channel)
            if one and one["psm"] == 1:
                self.sdp(one, data)
            elif one:
                self.log.append((one["psm"], data))
            return
        while data:
            code, order, size = struct.unpack_from("<BBH", data)
            body, data = data[4:4 + size], data[4 + size:]
            self.signal_in(code, order, body)

    def signal_in(self, code: int, order: int, body: bytes) -> None:
        if code == 2:
            psm, theirs = struct.unpack("<HH", body)
            if psm != 1 and not self.secure:
                self.log.append("канал без шифрования")
            if psm not in self.psms:
                self.signal_out(3, order, word(0, theirs, 2, 0))
                return
            self.order += 1
            mine = 0x70 + self.order
            self.channels[mine] = {"psm": psm, "theirs": theirs, "ready": 0}
            self.signal_out(3, order, word(mine, theirs, 1, 2))                         # «подождите» — и сразу «можно»
            self.signal_out(3, order, word(mine, theirs, 0, 0))
            self.signal_out(4, 50 + self.order, word(theirs, 0) + b"\1\2" + word(672) + b"\3\x16" + bytes(22))
        elif code == 3:
            theirs, mine, result, _ = struct.unpack("<HHHH", body)
            if result == 0:
                self.channels[mine]["theirs"] = theirs
                self.signal_out(4, 90 + self.order, word(theirs, 0))
            elif result != 1:
                self.log.append(("канал не открыли", self.channels.pop(mine)["psm"]))
        elif code == 4:
            mine, _ = struct.unpack_from("<HH", body)
            one = self.channels[mine]
            self.signal_out(5, order, word(one["theirs"], 0, 0))
            self.agreed(one, 1)
        elif code == 5:
            mine, _, result = struct.unpack_from("<HHH", body)
            assert result == 0, body
            self.agreed(self.channels[mine], 2)
        elif code == 6:
            mine, theirs = struct.unpack("<HH", body)
            self.channels.pop(mine, None)
            self.signal_out(7, order, body)
        else:
            self.log.append(("служебное", code, body))

    def agreed(self, one: dict, side: int) -> None:
        one["ready"] |= side
        if one["ready"] == 3:
            self.opened(one)
        if one["ready"] == 3 and self.waits and one["psm"] == 0x11:
            self.waits.pop()
            self.ask(0x13)

    def opened(self, one: dict) -> None:
        """Канал готов."""

    def sdp(self, one: dict, data: bytes) -> None:
        def element(kind: int, body: bytes) -> bytes:
            return (bytes((kind << 3 | 5, len(body))) if len(body) < 256 else bytes((kind << 3 | 6,)) + struct.pack(">H", len(body))) + body
        number = lambda value: b"\x09" + struct.pack(">H", value)                       # noqa: E731
        whole = self.records(int.from_bytes(data[8:10], "big"))
        if self.hid and data[8:10] == b"\x11\x24":
            service = number(0) + b"\x0A\0\1\0\1" + number(1) + element(6, b"\x19\x11\x24") + number(0x0100) + element(4, self.name.encode())
            service += number(0x0202) + b"\x08\x40" + number(0x0204) + b"\x28\1" + number(0x0206) + element(6, element(6, b"\x08\x22" + element(4, self.map)))
            whole = element(6, service)
        whole = element(6, whole)
        at = int.from_bytes(data[20:20 + data[19]], "big")                              # перед этим — вопрос, всегда одинаковой длины
        piece = whole[at:at + 90]                                                       # отвечает кусками: так делают настоящие
        rest = b"\2" + struct.pack(">H", at + 90) if at + 90 < len(whole) else b"\0"
        answer = struct.pack(">H", len(piece)) + piece + rest
        self.send(one["theirs"], b"\7" + data[1:3] + struct.pack(">H", len(answer)) + answer)

    def records(self, service: int) -> bytes:
        """Другие услуги."""
        return b""

    def report(self, data: bytes) -> None:
        with self.air.lock:
            self.send(self.channels[self.channel(0x13)]["theirs"], b"\xA1" + data)
