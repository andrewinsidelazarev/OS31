"""Проверка сети на плате: плата по кабелю USB подключена к модели сети из world.py.

На плате — обычная ОС без консоли, с мостом wire и программой netcheck (папка modules). Собрать и прошить:
  build.ps1 -Extra <копия папки modules в пути без пробелов> -Without console -Flash
"""
import argparse
import struct
import sys
import threading
import time
from pathlib import Path

import serial

from world import World

MARK = 0xB7


class Cable:
    """Кадры и журнал ОС, которые идут по одному кабелю."""

    def __init__(self, port: str) -> None:
        self.port, self.link, self.world, self.log, self.running = port, None, None, "", True
        self.bits = self.count = 0
        self.data = bytearray()
        self.frames = [0, 0, 0]                                                         # к плате, от платы, испорченных
        self.out, self.wake = [], threading.Condition()
        self.restart()
        for work in (self.read, self.write):
            threading.Thread(target=work, daemon=True).start()

    def open(self) -> None:
        self.link = serial.Serial()
        self.link.port, self.link.timeout, self.link.write_timeout, self.link.dtr, self.link.rts = self.port, 0.02, 5, False, False
        self.link.open()
        self.link.set_buffer_size(1 << 20, 1 << 16)

    def restart(self) -> None:
        self.open()
        for pressed in (True, False):                                                   # RTS моста USB — это кнопка RESET платы
            self.link.rts = pressed
            self.link.dtr = False
            time.sleep(0.1)

    def deliver(self, frame: bytes) -> None:
        with self.wake:
            self.out.append(bytes([MARK]) + struct.pack("<H", len(frame)) + frame + bytes([sum(frame) & 255]))
            self.wake.notify()

    def write(self) -> None:
        while self.running:
            with self.wake:
                if not self.out:
                    self.wake.wait(0.1)
                part, self.out = self.out, []
            for frame in part:
                try:
                    self.link.write(frame)
                    self.frames[0] += 1
                except (OSError, serial.SerialException, AttributeError):
                    pass

    def read(self) -> None:
        text = bytearray()
        while self.running:
            try:
                data = self.link.read(65536 if self.link.in_waiting > 65535 else max(1, self.link.in_waiting))
            except (OSError, serial.SerialException):                                   # при сбросе USB платы ненадолго пропадает
                time.sleep(0.05)
                try:
                    self.link.close()
                    self.open()
                except (OSError, serial.SerialException):
                    pass
                continue
            for c in data:
                if c >= 0xF8:
                    self.triple(c & 7)
                else:
                    text.append(c)
            if b"\n" in text:
                whole, _, rest = bytes(text).rpartition(b"\n")
                self.log += whole.decode("utf-8", "replace").replace("\r", "") + "\n"
                text = bytearray(rest)

    def triple(self, bits: int) -> None:
        self.bits, self.count = (self.bits << 3 | bits) & 0xFFFF, self.count + 3
        if self.count < 8:
            return
        self.count -= 8
        value = self.bits >> self.count & 255
        if not self.data and value != MARK:
            return
        self.data.append(value)
        if len(self.data) < 4 or len(self.data) < 4 + (size := struct.unpack_from("<H", self.data, 1)[0]):
            return
        frame, check = bytes(self.data[3:3 + size]), self.data[3 + size]
        self.data.clear()
        self.count = 0                                                                  # последняя тройка дополнена нулями
        if sum(frame) & 255 == check:
            self.frames[1] += 1
            self.world.receive(frame)
        else:
            self.frames[2] += 1


def pattern(size: int) -> bytes:
    return bytes((i * 7 + (i >> 8) * 13 + (i >> 16)) & 255 for i in range(size))


def main() -> int:
    options = argparse.ArgumentParser()
    options.add_argument("--port", default="COM15")
    options.add_argument("--seconds", type=int, default=100)
    options.add_argument("--log", default=r"E:\zx\cache\tmp\s31os\netboard.log")
    args = options.parse_args()
    cable = Cable(args.port)
    world = cable.world = World(cable.deliver)
    world.names["pool.ntp.org"] = "10.0.0.6"
    start = time.time()
    world.time = lambda: 1900000000 + time.time() - start
    world.patience = 1.0                                                                # кабель медленный: не торопиться с повторами

    def echo() -> None:
        world.listen(7)
        peer = world.accept(7, args.seconds)
        while not peer.ended and not peer.reset:
            peer.wait(lambda: peer.inbox or peer.ended, args.seconds)
            with world.lock:
                size = len(peer.inbox)
            peer.send(peer.receive(size))
        peer.close()

    def come(source: tuple, target: tuple, body: bytes) -> None:
        def visit() -> None:
            peer = world.connect(8080)
            peer.send(pattern(200000))
            peer.close()
        if body == b"come":
            threading.Thread(target=visit, daemon=True).start()
    world.datagrams[7000] = come
    threading.Thread(target=echo, daemon=True).start()
    pings = []
    while time.time() - start < args.seconds and "=== DONE" not in cable.log:
        time.sleep(0.2)
        if "адрес выдала сеть" in cable.log and len(pings) < 5:
            began = time.time()
            pings.append((time.time() - began) * 1000 if world.ping(b"x" * 56)[8:] == b"x" * 56 else None)
    cable.running = False
    Path(args.log).write_text(cable.log, encoding="utf-8")
    print(cable.log[max(0, cable.log.find("=== СЕТЬ")):])
    print(f"кадров к плате {cable.frames[0]}, от платы {cable.frames[1]}, испорчено {cable.frames[2]}, повторов {world.repeats}; ошибки модели: {world.errors[:5]}; ping, мс: {[p and round(p, 1) for p in pings]}")
    return 0 if "ошибок 0" in cable.log and not world.errors else 1


if __name__ == "__main__":
    sys.exit(main())
