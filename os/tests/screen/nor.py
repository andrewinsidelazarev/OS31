"""Микросхема flash платы Tang и мост к ней в TS-Config (fb_flash.sv).

Ведёт себя как настоящая: пишет только ноль поверх единицы и только после разрешения, стирает блоками, пока занята — ничего не слышит, команду
исполняет, когда разговор кончен. За пределы слота 4 писать нельзя: там чужие ядра и настройки TS-Config, поэтому такая попытка — ошибка
проверки, а не отказ.
"""
import random
import time
import zlib

SLOT, ROOM, BLOCK, PAGE = 0x400000, 0x100000, 0x10000, 256


def make_core(seed: int, size: int = 150_000, personality: int = 0x10, back: int = 0) -> bytes:
    """Файл ядра: начало и конец — как у настоящего, середина — что попало."""
    head = b"\xff" * 22 + bytes.fromhex("a5c3 0600 0000 0000 081b 1000 0000 00cc 0000 5100 ffff ffff ffff 0b00 0000 d200 ffff") + back.to_bytes(4, "big") + bytes.fromhex("1200 0000 3b80")
    tail = b"\xff" * 24 + bytes.fromhex("3473 0a00 0000 5644 34") + bytes([personality]) + b"\xff" * 8 + bytes.fromhex("0800 0000") + b"\xff" * 14
    body = bytearray(random.Random(seed).randbytes(size - len(head) - len(tail)))
    body[5000:9000] = b"\xff" * 4000                                                    # целые страницы из единиц: их не пишут
    return head + bytes(body) + tail


def samples(slot: bytes) -> list[int]:
    """Образцы слота, какими их даёт SCREEN_SLOT: CRC-32 от 64 байтов через каждые 32 КБ."""
    slot = slot.ljust(ROOM, b"\xff")
    return [zlib.crc32(slot[at:at + 64]) for at in range(0, ROOM, 0x8000)]


class Flash:
    def __init__(self, slot4: bytes) -> None:
        self.data = bytearray(slot4.ljust(ROOM, b"\xff"))
        self.buffer, self.talk, self.selected = bytearray(64), bytearray(), False
        self.enabled, self.ready_at = False, 0.0
        self.erased = self.programmed = 0
        self.bad: set[int] = set()                                                      # эти места не пишутся: микросхема износилась
        self.left = None                                                                # через столько записей и стираний пропадёт питание

    @property
    def status(self) -> int:
        return 0x05_0400 | 6 | self.selected << 3                                       # занят мост микросекунды: чтения по линии этого не видят

    def command(self, word: int) -> None:
        sent, wanted, keep = min(word & 0x7F, 64), min(word >> 8 & 0x7F, 64), word >> 16 & 1
        self.selected = True
        self.talk += self.buffer[:sent]
        if wanted:
            self.buffer[:wanted] = bytes(self.byte() for _ in range(wanted)) if self.talk[:1] != b"\x03" else self.stream(wanted)
        if not keep:
            self.selected = False
            talk, self.talk = bytes(self.talk), bytearray()
            self.execute(talk)

    def busy(self) -> bool:
        return time.monotonic() < self.ready_at

    def byte(self) -> int:
        return int(self.busy()) | self.enabled << 1 if self.talk[:1] == b"\x05" else 0xFF

    def stream(self, count: int) -> bytes:
        """Чтение: первые четыре байта разговора — команда и адрес, дальше — сколько уже прочитано."""
        if self.busy() or len(self.talk) < 4:
            return b"\xff" * count
        at = int.from_bytes(self.talk[1:4], "big") + len(self.talk) - 4
        self.talk += bytes(count)
        return bytes(self.data[at - SLOT:at - SLOT + count]).ljust(count, b"\xff") if SLOT <= at < SLOT + ROOM else b"\xff" * count

    def execute(self, talk: bytes) -> None:
        if not talk or self.busy() or talk[0] in (0x03, 0x05):
            return
        if talk == b"\x06":
            self.enabled = True
            return
        if not self.enabled or not (talk[0] == 0xD8 and len(talk) == 4 or talk[0] == 0x02 and len(talk) > 4):
            return                                                                      # непонятную команду микросхема пропускает
        self.enabled = False
        at = int.from_bytes(talk[1:4], "big")
        assert SLOT <= at < SLOT + ROOM, f"во flash Tang пишут мимо слота 4: {at:#x}"
        if self.left is not None:
            self.left -= 1
            if self.left < 0:
                return                                                                  # питания уже нет
        at -= SLOT
        if talk[0] == 0xD8:
            at -= at % BLOCK
            self.data[at:at + BLOCK] = b"\xff" * BLOCK
            self.erased += 1
            self.ready_at = time.monotonic() + 0.004
        else:
            for i, value in enumerate(talk[4:]):
                place = at - at % PAGE + (at + i) % PAGE
                if place not in self.bad:
                    self.data[place] &= value
            self.programmed += 1
            self.ready_at = time.monotonic() + 0.0002
