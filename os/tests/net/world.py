"""Сеть на другом конце провода: роутер и машины за ним, на чистом Python.

Свой, независимый от lwIP разбор пакетов: ошибку в службе net не скроет такая же ошибка здесь. Кадры приходят в receive(), уходят через send(). Провод
умеет терять, задваивать и переставлять кадры.
"""
import heapq
import itertools
import random
import struct
import threading
import time


def ip(text: str) -> bytes:
    return bytes(int(p) for p in text.split("."))


def checksum(data: bytes) -> int:
    if len(data) % 2:
        data += b"\0"
    total = sum(struct.unpack(f">{len(data) // 2}H", data))
    while total >> 16:
        total = (total & 0xFFFF) + (total >> 16)
    return ~total & 0xFFFF


SYN, FIN, RST, PSH, ACK = 2, 1, 4, 8, 16
MASK = 0xFFFFFFFF


def after(a: int, b: int) -> int:
    """Насколько номер a дальше b: номера TCP ходят по кругу."""
    return (a - b + 0x80000000 & MASK) - 0x80000000


class Peer:
    """Одно соединение TCP со стороны мира."""

    def __init__(self, world, key: tuple, scale: int = 3) -> None:
        self.world, self.key = world, key                                               # (адрес мира, порт мира, адрес ОС, порт ОС)
        self.changed = threading.Condition(world.lock)
        self.iss = random.getrandbits(32)
        self.una = self.next = self.iss                                                 # что подтверждено; что пошлём следующим
        self.out, self.base = bytearray(), self.iss + 1 & MASK                          # данные с номера base
        self.sent_fin = self.closing = self.open = self.reset = self.ended = False
        self.window, self.peer_scale, self.mss, self.scale = 0, 0, 536, scale
        self.expected, self.pieces, self.inbox = None, {}, bytearray()
        self.room = 256 * 1024                                                          # наше окно
        self.timer, self.tries = 0.0, 0
        self.fin_at = None

    # ---- Для проверок ----
    def wait(self, ready, timeout: float = 20) -> None:
        with self.world.lock:
            if not self.changed.wait_for(lambda: ready() or self.reset, timeout):
                raise TimeoutError("мир не дождался")

    def send(self, data: bytes) -> None:
        with self.world.lock:
            self.out += data
            self.pump()

    def receive(self, size: int, timeout: float = 20) -> bytes:
        """Ровно size байтов или меньше, если ОС закончила."""
        data = b""
        while len(data) < size:
            self.wait(lambda: self.inbox or self.ended, timeout)
            with self.world.lock:
                if not self.inbox:
                    break
                part = bytes(self.inbox[:size - len(data)])
                full = self.free() < 2 * self.mss
                del self.inbox[:len(part)]
                data += part
                if full:
                    self.segment(ACK)                                                   # окно снова открыто
        return data

    def close(self) -> None:
        with self.world.lock:
            self.closing = True
            self.pump()

    def abort(self) -> None:
        with self.world.lock:
            self.segment(RST | ACK)
            self.reset = True
            self.world.peers.pop(self.key, None)

    # ---- Протокол ----
    def free(self) -> int:
        return max(0, self.room - len(self.inbox))

    def segment(self, flags: int, data: bytes = b"", number: int | None = None, options: bytes = b"") -> None:
        here, port, there, there_port = self.key
        window = min(self.free() >> (0 if flags & SYN else self.scale), 0xFFFF)
        head = struct.pack(">HHIIBBHHH", port, there_port, self.next if number is None else number, self.expected or 0, (20 + len(options)) << 2, flags, window, 0, 0) + options
        pseudo = here + there + struct.pack(">BBH", 0, 6, len(head) + len(data))
        head = head[:16] + struct.pack(">H", checksum(pseudo + head + data)) + head[18:]
        self.world.send_ip(here, there, 6, head + data)

    def hello(self, flags: int) -> None:
        self.segment(flags, number=self.iss, options=struct.pack(">BBHBBBB", 2, 4, 1460, 1, 3, 3, self.scale))
        self.next = self.iss + 1 & MASK
        self.timer = self.world.now() + 0.3

    def end(self) -> int:
        return self.base + len(self.out) & MASK

    def pump(self) -> None:
        if not self.open or self.reset:
            return
        while not self.sent_fin or after(self.next, self.fin_at + 1) < 0:
            start = after(self.next, self.base)
            ready = min(len(self.out) - start, self.mss, max(0, self.window - after(self.next, self.una)))
            if ready > 0:
                self.segment(ACK | PSH, bytes(self.out[start:start + ready]))
                self.next = self.next + ready & MASK
                self.timer = self.timer or self.world.now() + self.world.patience
            elif self.closing and start == len(self.out):
                self.fin_at, self.sent_fin = self.next, True
                self.segment(ACK | FIN)
                self.next = self.next + 1 & MASK
                self.timer = self.timer or self.world.now() + self.world.patience
            else:
                if len(self.out) > start and not self.timer:
                    self.timer = self.world.now() + self.world.patience                 # окно закрыто: потом спросим
                break

    def tick(self) -> None:
        if not self.timer or self.world.now() < self.timer or self.reset:
            return
        self.timer, self.tries = 0.0, self.tries + 1
        if self.tries > 60:
            self.reset = True
            self.changed.notify_all()
        elif not self.open:
            self.hello(SYN | (ACK if self.expected is not None else 0))
        elif self.next != self.una:                                                     # всё неподтверждённое — заново
            self.world.repeats += 1
            self.next = self.una
            if self.sent_fin and after(self.fin_at, self.una) >= 0:
                self.sent_fin = False
            self.pump()
            self.timer = self.timer or self.world.now() + self.world.patience
        elif len(self.out):                                                             # окно было нулевым: один байт на пробу
            start = after(self.next, self.base)
            self.segment(ACK, bytes(self.out[start:start + 1]))
            self.timer = self.world.now() + self.world.patience

    def input(self, flags: int, number: int, ack: int, window: int, options: bytes, data: bytes) -> None:
        if flags & RST:
            self.reset = True
            self.world.peers.pop(self.key, None)
            self.changed.notify_all()
            return
        if flags & SYN:
            self.expected = number + 1 & MASK
            at = 0
            scaled = False
            while at < len(options) and options[at]:
                if options[at] == 1:
                    at += 1
                    continue
                if options[at] == 2:
                    self.mss = min(1460, struct.unpack(">H", options[at + 2:at + 4])[0])
                if options[at] == 3:
                    self.peer_scale, scaled = options[at + 2], True
                at += options[at + 1]
            if not scaled:
                self.scale = 0
            if not flags & ACK:
                self.hello(SYN | ACK)
                return
        self.window = window << (0 if flags & SYN else self.peer_scale)
        if flags & ACK and after(ack, self.una) > 0:
            if not self.open:
                self.open = True
                self.una = self.iss + 1 & MASK
            gone = after(ack, self.base)
            if 0 < gone <= len(self.out) + 1:
                taken = min(gone, len(self.out))
                del self.out[:taken]
                self.base = self.base + taken & MASK
            self.una = ack
            if after(self.next, ack) < 0:
                self.next = ack
            self.tries = 0
            self.timer = self.world.now() + self.world.patience if self.next != ack else 0.0
        elif flags & ACK and not self.open and ack == self.next:
            self.open = True
        if self.expected is None:
            return
        fin = bool(flags & FIN)
        if data or fin:
            offset = after(number, self.expected)
            if offset > 0:
                self.pieces[number] = (data, fin)
            elif not self.ended:
                self.take(data[-offset:] if offset else data, fin, len(data) + offset >= 0)
                while self.pieces and not self.ended:
                    found = [n for n in self.pieces if after(n, self.expected) <= 0]
                    if not found:
                        break
                    for n in found:
                        piece, last = self.pieces.pop(n)
                        old = -after(n, self.expected)
                        self.take(piece[old:], last, old <= len(piece))
            self.segment(ACK)
        elif flags & SYN:
            self.segment(ACK)
        self.pump()
        if self.ended and self.sent_fin and self.una == self.next:
            self.world.peers.pop(self.key, None)
        self.changed.notify_all()

    def take(self, data: bytes, fin: bool, whole: bool) -> None:
        data = data[:max(0, self.free())] if data else b""
        self.inbox += data
        self.expected = self.expected + len(data) & MASK
        if fin and whole and not self.ended:
            self.expected, self.ended = self.expected + 1 & MASK, True


class World:
    """Сеть 10.0.0.0/24: роутер 10.0.0.1 раздаёт адреса, отвечает на имена и время, знает дорогу ко всем остальным адресам."""

    def __init__(self, send, seed: int = 1) -> None:
        self.send_frame = send
        self.lock = threading.RLock()
        self.random = random.Random(seed)
        self.mac, self.address, self.mask = b"\x02\0\0\0\0\x01", ip("10.0.0.1"), ip("255.255.255.0")
        self.lease, self.lease_time, self.dns_address = ip("10.0.0.77"), 7200, ip("10.0.0.1")
        self.card, self.host = b"\xff" * 6, None                                        # адрес MAC ОС; её имя из DHCP
        self.names = {"example.org": "93.184.216.34", "time.test": "10.0.0.5"}
        self.dhcp, self.dhcp_silent, self.refuse_address, self.dns_silent = [], False, None, False
        self.queries, self.pings, self.datagrams, self.listeners, self.peers = [], [], {}, {}, {}
        self.deaf = set()                                                               # адреса, которые на пробу связи (ping) не отвечают
        self.loss = self.copies = self.shuffle = 0.0
        self.patience, self.repeats, self.parts, self.errors = 0.15, 0, {}, []
        self.reports = []                                                               # IGMP: (вид сообщения, группа) — «я в группе», «я ушёл»
        self.time, self.time_spoil, self.time_asked = time.time, {}, []                 # time_spoil: место в ответе → байты; None — молчать
        self.arrived = threading.Condition(self.lock)
        self.later, self.count, self.running, self.dropped = [], itertools.count(), True, 0
        self.number = 0
        self.thread = threading.Thread(target=self.ticks, daemon=True)
        self.thread.start()

    @staticmethod
    def now() -> float:
        return time.monotonic()

    def stop(self) -> None:
        self.running = False
        self.thread.join()

    def ticks(self) -> None:
        while self.running:
            time.sleep(0.005)
            with self.lock:
                while self.later and self.later[0][0] <= self.now():
                    self.send_frame(heapq.heappop(self.later)[2])
                for peer in list(self.peers.values()):
                    peer.tick()

    def spoiled(self, deliver, frame: bytes) -> None:
        """Провести кадр по плохому проводу."""
        if self.random.random() < self.loss:
            self.dropped += 1
            return
        for _ in range(2 if self.random.random() < self.copies else 1):
            deliver(frame)

    # ---- От мира к ОС ----
    def send(self, frame: bytes) -> None:
        def deliver(f: bytes) -> None:
            if self.random.random() < self.shuffle:
                heapq.heappush(self.later, (self.now() + self.random.random() * 0.02, next(self.count), f))
            else:
                self.send_frame(f)
        self.spoiled(deliver, frame)

    def send_ip(self, source: bytes, target: bytes, protocol: int, data: bytes, card: bytes | None = None) -> None:
        self.number = self.number + 1 & 0xFFFF
        for at in range(0, max(len(data), 1), 1480):
            part, more = data[at:at + 1480], at + 1480 < len(data)
            head = struct.pack(">BBHHHBBH", 0x45, 0, 20 + len(part), self.number, (0x2000 if more else 0) | at // 8, 64, protocol, 0) + source + target
            head = head[:10] + struct.pack(">H", checksum(head)) + head[12:]
            self.send(((card or self.card) + self.mac + b"\x08\0" + head + part).ljust(60, b"\0"))

    def send_udp(self, source: tuple, target: tuple, data: bytes, card: bytes | None = None) -> None:
        head = struct.pack(">HHHH", source[1], target[1], 8 + len(data), 0)
        pseudo = source[0] + target[0] + struct.pack(">BBH", 0, 17, 8 + len(data))
        head = head[:6] + struct.pack(">H", checksum(pseudo + head + data) or 0xFFFF)
        self.send_ip(source[0], target[0], 17, head + data, card)

    # ---- От ОС к миру ----
    def receive(self, frame: bytes) -> None:
        with self.lock:
            self.spoiled(self.take, frame)

    def fail(self, text: str) -> None:
        self.errors.append(text)

    def take(self, frame: bytes) -> None:
        target, self.card, kind = frame[:6], frame[6:12], frame[12:14]
        # Кадр группе идёт на адрес 01:00:5E и младшие 23 разряда адреса группы: его получают все, кто её слушает
        group = target[:3] == b"\x01\x00\x5e"
        if target not in (self.mac, b"\xff" * 6) and not group:
            return self.fail(f"кадр на чужой MAC {target.hex()}")
        if kind == b"\x08\x06":
            operation, sender_mac, sender, _, wanted = struct.unpack(">H6s4s6s4s", frame[20:42])
            if operation == 1 and wanted != self.lease and wanted[:3] == self.address[:3]:
                self.send((sender_mac + self.mac + b"\x08\x06" + struct.pack(">HHBBH", 1, 0x800, 6, 4, 2) + self.mac + wanted + sender_mac + sender).ljust(60, b"\0"))
            return
        if kind != b"\x08\0":
            return
        size = struct.unpack(">H", frame[16:18])[0]
        long = (frame[14] & 15) * 4                                                     # заголовок IP: обычно 20 байтов, у IGMP — 24 (с пометкой для роутеров)
        head, data = frame[14:14 + long], frame[14 + long:14 + size]
        if checksum(head):
            return self.fail("сумма заголовка IP")
        source, target, protocol = head[12:16], head[16:20], head[9]
        place = struct.unpack(">H", head[6:8])[0]
        if place & 0x3FFF:                                                              # посылка по частям
            parts = self.parts.setdefault((source, head[4:6]), {})
            parts[(place & 0x1FFF) * 8] = data, not place & 0x2000
            data, at = b"", 0
            while at in parts:
                data, last = data + parts[at][0], parts[at][1]
                if last:
                    break
                at = len(data)
            else:
                return
            del self.parts[(source, head[4:6])]
        if group and (not 224 <= target[0] <= 239 or target[1] & 0x7F != frame[3] or target[2:] != frame[4:6]):
            return self.fail(f"кадр группы {target.hex()} на MAC {frame[:6].hex()}")
        if protocol == 2:                                                               # IGMP: вступление в группу и выход
            if checksum(data):
                return self.fail("сумма IGMP")
            self.reports.append((data[0], data[4:8]))
            self.arrived.notify_all()
        elif protocol == 1:
            self.icmp(source, target, data)
        elif protocol == 17:
            self.udp(source, target, data)
        elif protocol == 6:
            self.tcp(source, target, data)

    def icmp(self, source: bytes, target: bytes, data: bytes) -> None:
        if checksum(data):
            return self.fail("сумма ICMP")
        if data[0] == 8:                                                                # «эхо»: ОС пробует связь — мир отвечает тем же
            if target not in self.deaf:
                answer = b"\0\0\0\0" + data[4:]
                self.send_ip(target, source, 1, answer[:2] + struct.pack(">H", checksum(answer)) + answer[4:])
            return
        self.pings.append((source, data))
        self.arrived.notify_all()

    def ping(self, data: bytes) -> bytes:
        """Спросить ОС и вернуть её ответ."""
        with self.lock:
            question = struct.pack(">BBHHH", 8, 0, 0, 7, 1) + data
            question = question[:2] + struct.pack(">H", checksum(question)) + question[4:]
            self.send_ip(self.address, self.lease, 1, question)
            self.arrived.wait_for(lambda: self.pings, 5)
            return self.pings.pop()[1] if self.pings else b""

    def udp(self, source: bytes, target: bytes, data: bytes) -> None:
        port, there, size, total = struct.unpack(">HHHH", data[:8])
        if total and checksum(source + target + struct.pack(">BBH", 0, 17, size) + data[:size]):
            return self.fail("сумма UDP")
        body = data[8:size]
        if there == 67:
            return self.lease_out(body)
        if there == 53:
            return self.resolve((source, port), (target, there), body)
        if there == 123:
            return self.tell_time((source, port), (target, there), body)
        handler = self.datagrams.get(there)
        if callable(handler):
            handler((source, port), (target, there), body)
        else:
            self.datagrams.setdefault(there, []).append(((source, port), target, body))
        self.arrived.notify_all()

    def lease_out(self, body: bytes) -> None:
        options, at = {}, 240
        while body[at] != 255:
            if body[at]:
                options[body[at]] = body[at + 2:at + 2 + body[at + 1]]
                at += 2 + body[at + 1]
            else:
                at += 1
        kind = options[53][0]
        self.dhcp.append(kind)
        self.host = options.get(12, b"").decode() or self.host
        if self.dhcp_silent or kind not in (1, 3):
            return
        answer = 2 if kind == 1 else 5
        if kind == 3 and options.get(50, body[12:16]) not in (self.lease, bytes(4)):
            answer = 6                                                                  # этот адрес — не отсюда
        reply = bytearray(body[:240])
        reply[0] = 2
        reply[16:20] = self.lease if answer != 6 else bytes(4)
        reply += bytes([53, 1, answer, 54, 4]) + self.address
        if answer != 6:
            reply += bytes([51, 4]) + struct.pack(">I", self.lease_time) + bytes([1, 4]) + self.mask + bytes([3, 4]) + self.address + bytes([6, 4]) + self.dns_address
        self.send_udp((self.address, 67), (b"\xff" * 4, 68), bytes(reply) + b"\xff", card=b"\xff" * 6)

    def resolve(self, source: tuple, target: tuple, body: bytes) -> None:
        name, at = [], 12
        while body[at]:
            name.append(body[at + 1:at + 1 + body[at]].decode())
            at += 1 + body[at]
        name = ".".join(name)
        self.queries.append((name, source[1], struct.unpack(">H", body[:2])[0]))
        self.arrived.notify_all()
        if self.dns_silent:
            return
        found = self.names.get(name.lower())
        answer = b"\xc0\x0c" + struct.pack(">HHIH", 1, 1, 60, 4) + ip(found) if found else b""
        self.send_udp(target, source, body[:2] + struct.pack(">HHHHH", 0x8180 if found else 0x8183, 1, 1 if found else 0, 0, 0) + body[12:at + 5] + answer)

    def tell_time(self, source: tuple, target: tuple, body: bytes) -> None:
        name = ".".join(map(str, target[0]))
        self.time_asked.append(name)
        self.arrived.notify_all()
        spoil = self.time_spoil.get(name, {})
        if spoil is None:
            return
        now = self.time() + 2208988800
        stamp = struct.pack(">II", int(now) & 0xFFFFFFFF, int(now % 1 * (1 << 32)))
        answer = bytearray(bytes([0x24, 2, 6, 0xEC]) + bytes(8) + b"TEST" + stamp + body[40:48] + stamp + stamp)
        for at, value in spoil.items():
            answer[at:at + len(value)] = value
        self.send_udp(target, source, bytes(answer))

    def tcp(self, source: bytes, target: bytes, data: bytes) -> None:
        if checksum(source + target + struct.pack(">BBH", 0, 6, len(data)) + data):
            return self.fail("сумма TCP")
        port, there, number, ack, length, flags, window = struct.unpack(">HHIIBBH", data[:16])
        length = length >> 4 << 2
        key = target, there, source, port
        peer = self.peers.get(key)
        if peer is None:
            if flags & RST:
                return
            if not flags & SYN or flags & ACK or there not in self.listeners:
                fake = Peer(self, key)
                fake.expected = number + len(data) - length + bool(flags & SYN) + bool(flags & FIN) & MASK
                fake.segment(RST | ACK, number=ack if flags & ACK else 0)
                return
            peer = self.peers[key] = Peer(self, key)
            self.listeners[there].append(peer)
            self.arrived.notify_all()
        peer.input(flags, number, ack, window, data[20:length], data[length:])

    # ---- Для проверок ----
    def listen(self, port: int) -> None:
        self.listeners[port] = []

    def accept(self, port: int, timeout: float = 20) -> Peer:
        with self.lock:
            if not self.arrived.wait_for(lambda: self.listeners[port], timeout):
                raise TimeoutError("к миру никто не пришёл")
            peer = self.listeners[port].pop(0)
        peer.wait(lambda: peer.open)
        return peer

    def connect(self, port: int, address: str = "10.0.0.5", source: int = 0) -> Peer:
        with self.lock:
            key = ip(address), source or self.random.randrange(20000, 60000), self.lease, port
            peer = self.peers[key] = Peer(self, key)
            peer.hello(SYN)
        peer.wait(lambda: peer.open)
        return peer

    def wait(self, ready, timeout: float = 20) -> None:
        with self.lock:
            if not self.arrived.wait_for(ready, timeout):
                raise TimeoutError("мир не дождался")
