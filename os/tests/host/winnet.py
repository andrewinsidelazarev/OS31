"""Служба net на сокетах Windows: сервер ОС принимает настоящие соединения с этого же ПК.

Названный порт ОС — на самом деле случайный: ports[21]. Свободный порт (0) такой, какой достался.
"""
import ctypes as ct
import random
import select
import socket
import struct
import threading
import time

import host
from host import ABI, FOREVER, Service

N = {name[4:]: value for name, value in ABI.items() if name.startswith("NET_")}
E = {name[5:]: value for name, value in ABI.items() if name.startswith("OS_E_")}


def now() -> float:
    """Секунды по часам ОС: их двигает advance()."""
    return time.time() + host.shift


def pack(address: tuple) -> bytes:
    return bytes(map(int, address[0].split("."))) + bytes(12) + struct.pack("<HH", address[1], 4)


def unpack(data: bytes) -> tuple:
    return ".".join(map(str, data[:4])), struct.unpack_from("<H", data, 16)[0]


class Net(Service):
    def __init__(self, name: str = "os31") -> None:
        self.sockets, self.next, self.ports, self.name_, self.alive, self.taken = {}, random.getrandbits(30), {}, name, True, set()
        self.slow = 0                                                                   # секунд на каждую отправку: медленная сеть
        self.groups = []                                                                # посылки группам: (адрес, порт, данные). В настоящую сеть не идут
        self.joined = {}                                                                # сокет → группа, в которую он вступил (NET_JOIN)
        super().__init__("net", "net", self.answer)

    def stop(self, restart: bool = False) -> None:
        self.alive = False
        super().stop(restart)
        self.forget()

    def forget(self) -> None:
        for s in self.sockets.values():
            s.close()
        self.sockets, self.ports = {}, {}

    def add(self, s: socket.socket) -> int:
        self.sockets[self.next] = s
        self.next += 1
        return self.next - 1

    def ready(self, wants: list, ms: int) -> list | None:
        """Что готово у каждого; None — вышло время. Ждать недолгими шагами: сокет могут закрыть."""
        end = now() + (1e9 if ms == FOREVER else ms / 1000)
        while self.alive:
            try:
                known = [self.sockets.get(n) for n, _ in wants]
                out = [0 if s else N["FAILED"] for s in known]
                if not any(out):
                    get, put, _ = select.select([s for s, (_, w) in zip(known, wants) if w & N["CAN_RECEIVE"]], [s for s, (_, w) in zip(known, wants) if w & N["CAN_SEND"]], [], 0.02 if ms else 0)
                    out = [(N["CAN_RECEIVE"] if s in get else 0) | (N["CAN_SEND"] if s in put else 0) for s in known]
            except (OSError, ValueError):
                continue                                                                # сокет закрыли на ходу: в следующий раз его уже не будет
            if any(out):
                return out
            if now() >= end:
                return None
        return None

    def later(self, work, request) -> None:
        def run() -> None:
            try:
                out = work()
            except (OSError, ValueError):
                out = E["IO"], (N["E_RESET"],), b""
            if self.alive:
                self.reply(request, *out)
        threading.Thread(target=run, daemon=True).start()

    def answer(self, request, data):
        code, arg = request.code, request.arg
        if code == N["INFO"]:
            if arg[0]:
                return E["NOT_FOUND"], (), b""
            head = struct.pack("<24s33s6sxI", b"link.wifi", self.name_.encode(), b"\x02\x11\x22\x33\x44\x55", N["ONLINE"])
            return 0, (), (head + bytes((127, 0, 0, 1, 255, 0, 0, 0))).ljust(100, b"\0")
        if code == N["WATCH"] and not arg[0]:
            self.post(request.passed, N["CHANGED"], N["ONLINE"])
            return 0, (), b""
        if code == N["OPEN"]:
            return 0, (self.add(socket.socket(socket.AF_INET, socket.SOCK_STREAM if arg[0] == N["TCP"] else socket.SOCK_DGRAM)),), b""
        if code == N["READY"]:
            wants, ms = [struct.unpack_from("<II", data, at) for at in range(0, len(data), 8)], arg[0]

            def wait_ready():
                masks = self.ready(wants, ms) or [0] * len(wants)                       # срок вышел — это не ошибка, а «готовых ноль»
                return 0, (sum(map(bool, masks)),), struct.pack(f"<{len(masks)}I", *masks)
            return self.later(wait_ready, request)
        s, number, ms, want = self.sockets.get(arg[0]), arg[0], arg[1], request.out_size
        if s is None:
            return E["BAD_HANDLE"], (), b""
        if code == N["CLOSE"]:
            del self.sockets[number]
            s.close()
        elif code == N["BIND"]:
            if arg[1] in self.taken:
                return E["IO"], (N["E_PORT_BUSY"],), b""
            s.bind(("127.0.0.1", 0))
            if arg[1]:
                self.ports[arg[1]] = s.getsockname()[1]
        elif code == N["LISTEN"]:
            s.listen(arg[1])
        elif code == N["FINISH"]:
            s.shutdown(socket.SHUT_WR)
        elif code == N["ADDRESS"]:
            return 0, (), pack(s.getpeername() if arg[1] else s.getsockname())
        elif code == N["SEND_TO"]:
            if 224 <= data[0] <= 239:                                                   # группе: запомнить, а соседей по сети ПК не тревожить
                self.groups.append((*unpack(data), bytes(data[20:])))
            else:
                s.sendto(data[20:], unpack(data))
        elif code == N["SET"] and arg[1] == N["JOIN"]:
            self.joined[number] = ".".join(map(str, arg[2].to_bytes(4, "little")))
        elif code == N["CONNECT"]:
            def connect():
                s.settimeout(ms / 1000)
                s.connect(unpack(data))
                s.settimeout(None)
                return 0, (), b""
            return self.later(connect, request)
        elif code == N["SEND"]:
            whole = data if request.in_size == len(data) else self.fetch(request)

            def send():
                time.sleep(self.slow)
                done, end = 0, now() + (1e9 if ms == FOREVER else ms / 1000)
                while done < len(whole):
                    left = max(0, int((end - now()) * 1000))
                    masks = self.ready([(number, N["CAN_SEND"])], min(left, FOREVER - 1))
                    if masks is None:
                        return (0, (done,), b"") if done else (E["TIMEOUT"], (), b"")
                    if masks[0] & N["FAILED"]:
                        return E["BAD_HANDLE"], (), b""
                    done += s.send(whole[done:done + 65536])
                return 0, (done,), b""
            return self.later(send, request)
        elif code in (N["ACCEPT"], N["RECEIVE"], N["RECEIVE_FROM"]):
            def receive():
                masks = self.ready([(number, N["CAN_RECEIVE"])], ms)
                if masks is None:
                    return E["TIMEOUT"], (), b""
                if masks[0] & N["FAILED"]:
                    return E["BAD_HANDLE"], (), b""
                if code == N["ACCEPT"]:
                    guest, who = s.accept()
                    return 0, (self.add(guest),), pack(who)
                if code == N["RECEIVE_FROM"]:
                    body, who = s.recvfrom(65536)
                    return 0, (len(body),), pack(who) + body
                part = s.recv(want)
                return 0, (len(part),), part
            return self.later(receive, request)
        return 0, (), b""

    def fetch(self, request) -> bytes:
        """Данные вызова целиком: receive() отдаёт только первые 32 КБ."""
        out = (ct.c_char * request.in_size)()
        host.host().host_fetch(self.pointer, request.token, 0, out, request.in_size)
        return out.raw
