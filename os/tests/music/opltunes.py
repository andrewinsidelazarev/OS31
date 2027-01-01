"""Сочинитель песен для микросхем OPL: одно и то же число даёт одну и ту же песню.

Песни нарочно пёстрые: случайные инструменты, все связи операторов, ударные, дрожь, волны OPL4 и записанный звук Y8950 — чтобы пройти все ветви.
"""
import gzip
import random
import struct

RATE = 44100
# Микросхема: где в заголовке VGM её такты, сколько их и какими командами в неё пишут — по одной на половину.
CHIPS = {"ym2413": (0x10, 3579545, (0x51,)), "vrc7": (0x10, 3579545 | 1 << 31, (0x51,)), "ym3812": (0x50, 3579545, (0x5A,)), "ym3526": (0x54, 3579545, (0x5B,)),
         "y8950": (0x58, 3579545, (0x5C,)), "ymf262": (0x5C, 14318180, (0x5E, 0x5F)), "ymf278b": (0x60, 33868800, (0xD0,))}


class Vgm:
    """Собрать файл VGM: записи и паузы одна за другой."""

    def __init__(self, *chips: str, version: int = 0x171) -> None:
        self.version, self.body, self.clocks, self.time, self.again = version, bytearray(), {}, 0, None
        for name in chips:
            place, clock, _ = CHIPS[name]
            self.clocks[place] = self.clocks[place] | 1 << 30 if place in self.clocks else clock

    def write(self, chip: str, register: int, value: int, half: int = 0, second: int = 0) -> None:
        if chip == "ymf278b":
            self.body += bytes((0xD0, half | second << 7, register, value))
        else:
            self.body += bytes((CHIPS[chip][2][half] + 0x50 * second, register, value))

    def wait(self, samples: int) -> None:
        self.time += samples
        while samples:
            now = min(samples, 65535)
            self.body += b"\x61" + struct.pack("<H", now)
            samples -= now

    def block(self, kind: int, data: bytes, place: int = 0) -> None:
        self.body += struct.pack("<BBBIII", 0x67, 0x66, kind, len(data) + 8, len(data), place) + data

    def loop(self) -> None:
        self.again = len(self.body), self.time

    def done(self, title: str = "", artist: str = "", album: str = "", date: str = "") -> bytes:
        size = 0x100
        head = bytearray(size)
        body = bytes(self.body) + b"\x66"
        names = "".join(f"{line}\0" for line in (title, "", album, "", "", "", artist, "", date, "", "")).encode("utf-16-le")
        tail = b"Gd3 " + struct.pack("<II", 0x100, len(names)) + names if title else b""
        struct.pack_into("<4sII", head, 0, b"Vgm ", size + len(body) + len(tail) - 4, self.version)
        struct.pack_into("<II", head, 0x14, size + len(body) - 0x14 if tail else 0, self.time)
        if self.again:
            struct.pack_into("<II", head, 0x1C, size + self.again[0] - 0x1C, self.time - self.again[1])
        struct.pack_into("<I", head, 0x34, size - 0x34)
        for place, clock in self.clocks.items():
            struct.pack_into("<I", head, place, clock)
        return bytes(head) + body + tail


def notes(rng: random.Random, count: int):
    """Когда и что происходит: (пауза, голос, нота или None)."""
    for _ in range(count):
        yield rng.choice((0, 0, 367, 735, 2205, 5000, 11025)), rng.random() < .75


def opl(rng: random.Random, put, wait, chip: str) -> None:
    """Музыка для OPL, OPL2, Y8950, OPL3 и для FM-половины OPL4."""
    new = chip in ("ymf262", "ymf278b")
    halves = 2 if new else 1
    if new:
        put(5, 1 if chip == "ymf262" else 3, 1)
        put(4, rng.choice((0, 0, 0x3F, rng.randrange(64))), 1)
    put(1, 0x20)
    put(8, rng.choice((0, 0x40)))

    def instrument(half: int, voice: int) -> None:
        for operator in (0, 3):
            place = voice // 3 * 8 + voice % 3 + operator
            put(0x20 + place, rng.choice((0x01, 0x21, 0x22, 0xE4, 0x31, 0xB2, rng.randrange(256))), half)
            put(0x40 + place, rng.randrange(48) if operator == 0 else rng.randrange(20) | rng.choice((0, 0x40, 0x80, 0xC0)), half)
            put(0x60 + place, rng.choice((0xF0, 0xA4, 0x73, 0xF8, rng.randrange(256))), half)
            put(0x80 + place, rng.choice((0x07, 0x35, 0xF4, 0x2C, rng.randrange(256))), half)
            put(0xE0 + place, rng.randrange(8 if new else 4), half)
        put(0xC0 + voice, rng.randrange(16) | (rng.choice((0x10, 0x20, 0x30, 0x30)) if new else 0), half)
    for half in range(halves):
        for voice in range(9):
            instrument(half, voice)
    drums = 0x20 if rng.random() < .5 else 0
    for pause, on in notes(rng, 160):
        half, voice = rng.randrange(halves), rng.randrange(9)
        if rng.random() < .1:
            instrument(half, voice)
        pitch = rng.randrange(0x150, 0x2B0) | rng.randrange(1, 7) << 10
        put(0xA0 + voice, pitch & 255, half)
        put(0xB0 + voice, pitch >> 8 | (0x20 if on else 0), half)
        if drums and rng.random() < .3:
            put(0xBD, drums | rng.choice((0, 0x40, 0x80, 0xC0)))
            wait(100)
            put(0xBD, drums | rng.randrange(32))
        wait(pause)


def opll(rng: random.Random, put, wait, voices: int) -> None:
    for register in range(8):
        put(register, rng.randrange(256))
    drums = 0x20 if voices == 9 and rng.random() < .5 else 0
    if drums:
        for register, value in ((0x16, 0x20), (0x17, 0x50), (0x18, 0xC0), (0x26, 5), (0x27, 5), (0x28, 1), (0x36, 0), (0x37, 0x11), (0x38, 0x22)):
            put(register, value)
        voices = 6
    for pause, on in notes(rng, 160):
        voice, pitch = rng.randrange(voices), rng.randrange(0xAC, 0x157) | rng.randrange(1, 7) << 9
        if rng.random() < .4:
            put(0x30 + voice, rng.randrange(16) << 4 | rng.randrange(8))
        put(0x10 + voice, pitch & 255)
        put(0x20 + voice, pitch >> 8 | (0x10 if on else 0) | rng.choice((0, 0x20)))
        if drums and rng.random() < .3:
            put(0x0E, drums)
            wait(100)
            put(0x0E, drums | rng.randrange(32))
        wait(pause)


def adpcm(rng: random.Random, song: Vgm) -> None:
    """Записанный звук Y8950: он лежит в памяти микросхемы."""
    song.block(0x88, bytes(rng.randrange(256) if i % 64 > 8 else 0x08 for i in range(0x4000)))
    start, end = rng.randrange(0x40), rng.randrange(0x80, 0x1FF)
    step = rng.randrange(0x3000, 0xC000)
    for register, value in ((8, rng.choice((0, 2))), (9, start & 255), (10, start >> 8), (11, end & 255), (12, end >> 8), (16, step & 255), (17, step >> 8), (18, 0xC0), (7, 0xB0)):
        song.write("y8950", register, value)


def waves(rng: random.Random, song: Vgm) -> None:
    """Волны OPL4: таблица из шести звуков, а за ней — сами звуки: восемь, двенадцать и шестнадцать бит."""
    table, sounds = bytearray(), bytearray()
    for number in range(6):
        kind, length = number % 3, rng.randrange(200, 900)
        data = rng.randbytes(length * (2, 3, 4)[kind] // 2 + 4)
        again = rng.randrange(length // 2)
        place = 0x200 + len(sounds)
        table += struct.pack(">I", place | kind << 22)[1:] + struct.pack(">HH", again, 0x10000 - length)
        table += bytes((rng.randrange(64), 0xF0 | rng.randrange(8), rng.randrange(256), rng.randrange(256), rng.randrange(8)))
        sounds += data
    song.block(0x84, bytes(table).ljust(0x200, b"\0") + bytes(sounds))

    def put(register: int, value: int) -> None:
        song.write("ymf278b", register, value, 2)
    put(0xF9, 0)
    for pause, on in notes(rng, 200):
        voice = rng.randrange(24)
        if on:
            pitch, octave = rng.randrange(1024), rng.choice((0, 0, 1, 15, 14, 2))
            put(0x20 + voice, pitch << 1 & 0xFE)
            put(0x38 + voice, octave << 4 | rng.choice((0, 0, 8)) | pitch >> 7)
            put(0x50 + voice, rng.randrange(60) << 1 | rng.randrange(2))
            put(0x08 + voice, rng.randrange(6))
        put(0x68 + voice, (0x80 if on else rng.choice((0, 0x40))) | rng.randrange(16))
        song.wait(pause)


ALL = (("ym3812",), ("ymf262",), ("ym2413",), ("ym3526",), ("ymf278b",), ("y8950",), ("vrc7",), ("ym3812", "ym3812"), ("ymf262",), ("ym2413", "y8950"))


def vgm(seed: int) -> bytes:
    rng = random.Random(seed)
    chips = ALL[seed % len(ALL)]
    song = Vgm(*chips)
    if "ymf278b" in chips:
        song.write("ymf278b", 5, 3, 1)
        waves(rng, song)
    if "y8950" in chips:
        adpcm(rng, song)
    if seed % 3 == 1:
        song.loop()
    for number, chip in enumerate(chips):
        second = number and chips[0] == chip
        put = lambda register, value, half=0: song.write(chip, register, value, half, second)
        if chip in ("ym2413", "vrc7"):
            opll(rng, put, song.wait, 9 if chip == "ym2413" else 6)
        else:
            opl(rng, put, song.wait, chip)
    return song.done(f"Song {seed}", "Nobody") if seed % 2 else gzip.compress(song.done(), mtime=0)


class Dro:
    """Запись DOSBox. Старые версии пишут регистр и число, вторая — номер регистра в таблице."""

    def __init__(self, version: int, chip: int) -> None:
        self.version, self.chip, self.body, self.table, self.time, self.half = version, chip, bytearray(), bytearray(), 0, 0

    def write(self, register: int, value: int, half: int = 0) -> None:
        if self.version == 2:
            if register not in self.table:
                self.table.append(register)
            self.body += bytes((self.table.index(register) | half << 7, value))
            return
        if half != self.half:
            self.body.append(2 + half)
            self.half = half
        self.body += bytes((4, register, value) if register < 5 else (register, value))

    def wait(self, ms: int) -> None:
        self.time += ms
        while ms > 0:
            if ms > 256:
                now = min(ms // 256, 256) * 256 if self.version == 2 else min(ms, 65536)
                self.body += bytes((0xFE, now // 256 - 1)) if self.version == 2 else b"\1" + struct.pack("<H", now - 1)
            else:
                now = ms
                self.body += bytes((0xFD if self.version == 2 else 0, now - 1))
            ms -= now

    def done(self, title: str = "", artist: str = "") -> bytes:
        tail = b"\xFF\xFF\x1A" + title.encode() + b"\0\x1B" + artist.encode() + b"\0" if title else b""
        if self.version == 2:
            return b"DBRAWOPL" + struct.pack("<IIIBBBBBB", 2, len(self.body) // 2, self.time, self.chip, 0, 0, 0xFD, 0xFE, len(self.table)) + self.table + self.body + tail
        head = struct.pack("<I", 0x10000) if self.version else b""
        return b"DBRAWOPL" + head + struct.pack("<III" if self.version else "<IIB", self.time, len(self.body), self.chip) + self.body + tail


def dro(seed: int) -> bytes:
    rng = random.Random(seed)
    version = (2, 1, 0)[seed % 3]
    three = seed % 2
    song = Dro(version, {2: 2, 1: 1, 0: 1}[version] if three else 0)
    opl(rng, song.write, lambda samples: song.wait(samples * 1000 // RATE), "ymf262" if three else "ym3812")
    return song.done("DOS", "Box") if version else song.done()


def imf(seed: int) -> bytes:
    rng, body = random.Random(seed), bytearray()

    def wait(samples: int) -> None:
        body[-2:] = struct.pack("<H", min(65535, struct.unpack("<H", body[-2:])[0] + samples * 560 // RATE))
    opl(rng, lambda register, value, _half=0: body.extend((register, value, 0, 0)), wait, "ym3812")
    if seed % 3 == 0:
        return bytes(4) + bytes(body)
    if seed % 3 == 1:
        return struct.pack("<H", len(body)) + bytes(body) + b"\x1AKeen\0id\0"
    return b"ADLIB\1Title\0Game\0\0" + struct.pack("<I", len(body)) + bytes(body)


MAKERS = {"vgm": vgm, "dro": dro, "imf": imf}
