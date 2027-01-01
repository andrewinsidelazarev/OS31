"""Сочинитель трекерных песен для проверок: случайные ноты, эффекты, огибающие и записи — но файл правильный, во всех четырёх форматах.

Музыки в этом нет, зато за секунды звучат сочетания, которые в настоящих песнях пришлось бы искать годами. Одно и то же число `seed` всегда
даёт одну и ту же песню.
"""
import math
import random
import struct


def wave(rng: random.Random, count: int, top: int) -> list:
    """Запись инструмента: сумма двух волн и немного шума. Числа от -top до top."""
    one, two, noise = rng.randint(1, 9), rng.randint(1, 30), rng.choice((0, 0, .1, .5))
    return [max(-top, min(top, int(top * (.6 * math.sin(one * 6.2832 * i / count) + .3 * math.sin(two * 6.2832 * i / count) + noise * rng.uniform(-1, 1))))) for i in range(count)]


def text(name: str, size: int) -> bytes:
    return name.encode("cp866", "replace")[:size].ljust(size, b"\0")


def loop(rng: random.Random, count: int) -> tuple:
    start = rng.randrange(0, max(1, count - 8))
    return start, rng.randint(start + 4, count)


# ---- MOD ----

PERIODS = [round(13696 / 2 ** (note / 12)) for note in range(36, 84)]


def mod(seed: int, tracks: int = 4) -> bytes:
    rng = random.Random(seed)
    samples, heads = [], b""
    for i in range(31):
        count = rng.choice((0, 64, 300, 2000, 5000)) if i < 12 else 0
        samples.append(bytes(v & 255 for v in wave(rng, count, 127)) if count else b"")
        start, end = loop(rng, count) if count and rng.random() < .6 else (0, 2)
        heads += text(f"sample {i}", 22) + struct.pack(">HBBHH", count // 2, rng.randrange(16), rng.randint(20, 64), start // 2, max(1, (end - start) // 2))
    count = rng.randint(2, 5)
    orders = [rng.randrange(count) for _ in range(rng.randint(2, 6))]
    out = text(f"Проверка {seed}", 20) + heads + bytes([len(orders), 127 if rng.random() < .5 else rng.randrange(len(orders))]) + bytes(orders + [count - 1]).ljust(128, b"\0")
    out += b"M.K." if tracks == 4 else b"%dCHN" % tracks if tracks < 10 else b"%dCH" % tracks
    for _ in range(count):
        for _ in range(64 * tracks):
            period = rng.choice(PERIODS) if rng.random() < .3 else 0
            which = rng.randrange(14) if rng.random() < .35 else 0
            effect, value = (rng.choice((0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 14, 14, 14)), rng.randrange(256)) if rng.random() < .4 else (0, 0)
            if rng.random() < .012:
                effect, value = rng.choice(((11, rng.randrange(len(orders))), (13, rng.randrange(64)), (15, rng.randint(1, 12)), (15, rng.randint(80, 220))))
            out += bytes((which & 0xF0 | period >> 8, period & 255, (which & 15) << 4 | effect, value))
    return out + b"".join(samples)



def big_xm(sound: bytes) -> bytes:
    """XM из одной ноты и одного инструмента с этим звуком: 16 битов, разностями."""
    head = b"Extended Module: " + text("Big", 20) + b"\x1a" + text("OS31", 20) + struct.pack("<HI", 0x104, 276)
    head += struct.pack("<8H", 1, 0, 2, 1, 1, 1, 6, 125) + bytes(256)
    cells = bytes((49, 1, 0, 0, 0)) + bytes(5 * (64 * 2 - 1))
    pattern = struct.pack("<IBHH", 9, 0, 64, len(cells)) + cells
    kind = struct.pack("<I", 263) + text("big", 22) + b"\0" + struct.pack("<HI", 1, 40)
    sample = struct.pack("<IIIBbBBbB", len(sound), 0, 0, 64, 0, 16, 128, 0, 0) + text("big", 22)
    return head + pattern + kind.ljust(263, b"\0") + sample + sound


def many_sounds(count: int, each: int = 36_000) -> bytes:
    """XM из множества небольших звуков: каждый кусок памяти мал, а вместе они заняли бы всё."""
    tone = [round(9000 * math.sin(2 * math.pi * at / 32)) for at in range(32)]
    sound = struct.pack("<h", 0) + struct.pack("<32h", *(tone[(at + 1) % 32] - tone[at] for at in range(32))) * (each // 32)
    sound = sound[:each * 2]
    head = b"Extended Module: " + text("Many", 20) + b"\x1a" + text("OS31", 20) + struct.pack("<HI", 0x104, 276)
    head += struct.pack("<8H", 12, 0, 2, 1, count, 1, 6, 125) + bytes(256)                   # полторы минуты
    cells = b"".join(bytes((49, 1 + row % count, 0, 0, 0)) + bytes(5) for row in range(64))
    one = struct.pack("<I", 263) + text("s", 22) + b"\0" + struct.pack("<HI", 1, 40)
    one = one.ljust(263, b"\0") + struct.pack("<IIIBbBBbB", len(sound), 0, 0, 64, 0, 16, 128, 0, 0) + text("s", 22) + sound
    return head + struct.pack("<IBHH", 9, 0, 64, len(cells)) + cells + one * count


def even_mod(positions: int = 4) -> bytes:
    """MOD без неожиданностей: каждая позиция — 7,68 с, и на каждой дорожке раз в восемь строк вступает нота — на следующей дорожке тише, чем на прежней."""
    sample = bytes(round(100 * math.sin(2 * math.pi * i / 32)) & 255 for i in range(3200))
    heads = b"".join(text(f"voice {i}", 22) + struct.pack(">HBBHH", *((len(sample) // 2, 0, 64 - i * 16, 0, 1) if i < 4 else (0, 0, 0, 0, 1))) for i in range(31))
    out = text("Ровная", 20) + heads + bytes([positions, 127]) + bytes(range(positions)).ljust(128, b"\0") + b"M.K."
    for position in range(positions):
        for row in range(64):
            for track in range(4):
                period = PERIODS[12 + position * 2 + track * 3] if row % 8 == track * 2 else 0
                out += bytes((period >> 8, period & 255, (track + 1) << 4 if period else 0, 0))
    return out + sample * 4


# ---- S3M ----

def s3m(seed: int) -> bytes:
    rng = random.Random(seed)
    tracks, count, patterns = rng.randint(3, 16), rng.randint(3, 9), rng.randint(2, 5)
    orders = [rng.choice([*range(patterns)] * 3 + [254]) for _ in range(rng.randint(2, 7))] + [255]
    orders += [255] * (len(orders) & 1)
    signed, places, body = rng.choice((1, 2, 2)), [], b""
    base = 96 + len(orders) + 2 * (count + patterns) + 32

    def put(data: bytes) -> int:
        nonlocal body
        body += bytes(-(base + len(body)) % 16)
        at = (base + len(body)) // 16
        body += data
        return at

    for i in range(count):
        size, wide, stereo = rng.choice((0, 100, 700, 4000)), rng.random() < .4, rng.random() < .2
        points = wave(rng, size * (2 if stereo else 1), 32767 if wide else 127) if size else []
        shift = 0 if signed == 1 else 32768 if wide else 128
        at = put(struct.pack(f"<{len(points)}{'H' if wide else 'B'}", *((v + shift) & (65535 if wide else 255) for v in points)))
        start, end = loop(rng, size) if size else (0, 0)
        flags = (rng.random() < .6) | stereo << 1 | wide << 2
        places.append(put(b"\1" + text(f"S{i}.SMP", 12) + struct.pack("<BHIIIBBBBI12x", at >> 16, at & 65535, size, start, end, rng.randint(10, 64), 0, 0, flags, rng.choice((8363, 4000, 11025, 22050, 44100, rng.randint(2000, 50000))))
                          + text(f"instrument {i}", 28) + b"SCRS"))
    for _ in range(patterns):
        packed = b""
        for _ in range(64):
            for track in range(tracks):
                what, cell = track, b""
                if rng.random() < .3:
                    what |= 32
                    cell += bytes((rng.choice((rng.randrange(2, 7) << 4 | rng.randrange(12), rng.randrange(2, 7) << 4 | rng.randrange(12), 254, 255)), rng.randrange(count + 2)))
                if rng.random() < .15:
                    what |= 64
                    cell += bytes((rng.randrange(65),))
                if rng.random() < .35:
                    what |= 128
                    letter = rng.choice("DDEEFFGGHHIJKLOQRSSSSUVX")
                    value = rng.randrange(256)
                    if rng.random() < .03:
                        letter, value = rng.choice((("A", rng.randint(1, 12)), ("T", rng.randint(60, 220)), ("B", rng.randrange(len(orders))), ("C", rng.randrange(64))))
                    cell += bytes((ord(letter) - 64, value))
                if what & 224:
                    packed += bytes((what,)) + cell
            packed += b"\0"
        places.append(put(struct.pack("<H", len(packed) + 2) + packed))
    pans = rng.random() < .5
    head = text(f"Проверка {seed}", 28) + b"\x1a\x10\0\0" + struct.pack("<HHHHHH", len(orders), count, patterns, rng.choice((0, 16, 64, 80)), rng.choice((0x1300, 0x1301, 0x1320, 0x3216)), signed) + b"SCRM"
    head += bytes((rng.randint(30, 64), rng.randint(2, 8), rng.randint(90, 170), rng.choice((0xB0, 0x30, 0xFF, 0xA0)), 0, 252 if pans else 0)) + bytes(10)
    head += bytes(rng.choice((i % 8, 8 + i % 8)) if i < tracks else 255 for i in range(32)) + bytes(orders) + struct.pack(f"<{len(places)}H", *places)
    return head + bytes(rng.choice((0, 32 | rng.randrange(16))) for _ in range(32)) + body


# ---- XM ----

def points(rng: random.Random, top: int = 64) -> tuple:
    """Огибающая: точки, сколько их, где держаться и где повтор."""
    count, at, line = rng.randint(1, 12), 0, []
    for _ in range(count):
        line.append((at, rng.randint(0, top)))
        at += rng.randint(1, 30)
    start = rng.randrange(count)
    return line, count, rng.randrange(count), start, rng.randrange(start, count)


def xm(seed: int, version: int = 0x104) -> bytes:
    rng = random.Random(seed)
    tracks, count, patterns = rng.choice((2, 4, 6, 10, 16)), rng.randint(2, 6), rng.randint(2, 5)
    orders = bytes(rng.randrange(patterns) for _ in range(rng.randint(2, 6)))
    out = b"Extended Module: " + text(f"Проверка {seed}", 20) + b"\x1a" + text(rng.choice(("FastTracker v2.00", "OS31")), 20) + struct.pack("<HI", version, 276)
    out += struct.pack("<8H", len(orders), rng.randrange(len(orders)), tracks, patterns, count, rng.randrange(2), rng.randint(2, 8), rng.randint(90, 170)) + orders.ljust(256, b"\0")
    parts = []
    for _ in range(patterns):
        rows, packed = rng.choice((16, 32, 64, 5)), b""
        for _ in range(rows * tracks):
            note = rng.choice((*[rng.randint(20, 90)] * 6, 97)) if rng.random() < .3 else 0
            which = rng.randrange(count + 2) if rng.random() < .35 else 0
            column = rng.randrange(256) if rng.random() < .2 else 0
            effect = rng.choice((0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 6, 7, 8, 9, 10, 12, 14, 14, 14, 16, 17, 20, 21, 25, 27, 29, 33)) if rng.random() < .4 else 0
            value = rng.randrange(256) if effect or rng.random() < .05 else 0
            if rng.random() < .012:
                effect, value = rng.choice(((11, rng.randrange(len(orders))), (13, rng.randrange(20)), (15, rng.randint(1, 12)), (15, rng.randint(80, 220))))
            cell = (note, which, column, effect, value)
            packed += bytes(cell) if rng.random() < .1 else bytes((128 | sum((v != 0) << i for i, v in enumerate(cell)), *(v for v in cell if v)))
        parts.append(struct.pack("<IB", 9, 0) + (struct.pack("<H", rows) if version > 0x102 else bytes((rows - 1,))) + struct.pack("<H", len(packed)) + packed if version > 0x102
                     else struct.pack("<IBBH", 8, 0, rows - 1, len(packed)) + packed)
    instruments, sounds = [], []
    for i in range(count):
        samples = rng.randint(1, 4) if rng.random() < .9 else 0
        head = struct.pack("<I", 263 if samples else 29) + text(f"instrument {i}", 22) + b"\0" + struct.pack("<H", samples)
        if samples:
            head += struct.pack("<I", 40) + bytes(rng.randrange(samples) for _ in range(96))
            two = [points(rng), points(rng)]
            for line, *_ in two:
                head += b"".join(struct.pack("<HH", *p) for p in line).ljust(48, b"\0")
            head += bytes((two[0][1], two[1][1], *two[0][2:], *two[1][2:], rng.randrange(8), rng.randrange(8), rng.randrange(4), rng.randrange(60), rng.randrange(16), rng.randrange(64)))
            head += struct.pack("<H", rng.choice((0, 100, 1000, 4095))) + bytes(22)
        near = []
        for j in range(samples):
            size, wide = rng.choice((0, 80, 900, 4000)), rng.random() < .5
            line = wave(rng, size, 32767 if wide else 127) if size else []
            steps = [b - a for a, b in zip([0, *line], line)]
            near.append(struct.pack(f"<{size}{'H' if wide else 'B'}", *(v & (65535 if wide else 255) for v in steps)))
            start, end = loop(rng, size) if size else (0, 0)
            twice = 2 if wide else 1
            head += struct.pack("<IIIBbBBbB", size * twice, start * twice, (end - start) * twice, rng.randint(10, 64), rng.randint(-128, 127), rng.choice((0, 1, 1, 2)) | wide << 4,
                                rng.randrange(256), rng.randint(-20, 30), 0) + text(f"sample {j}", 22)
        instruments.append(head + (b"".join(near) if version > 0x103 else b""))
        sounds += near
    return out + (b"".join(parts + instruments) if version > 0x103 else b"".join(instruments + parts + sounds))


# ---- IT ----

def pack(rng: random.Random, line: list, wide: bool, twice: bool) -> bytes:
    """Сжать запись, как Impulse Tracker: ширину чисел меняем наугад, лишь бы следующее поместилось."""
    full, size, digits, bits = (17, 0x4000, 4, 16) if wide else (9, 0x8000, 3, 8)
    out = b""
    for begin in range(0, len(line), size):
        steps = line[begin:begin + size]
        for _ in range(2 if twice else 1):
            steps = [b - a for a, b in zip([0, *steps], steps)]
        half = 1 << bits - 1
        steps = [(v + half) % (1 << bits) - half for v in steps]
        width, total, have = full, 0, 0

        def put(value: int, count: int) -> None:
            nonlocal total, have
            total, have = total | value << have, have + count

        def fits(value: int, width: int) -> bool:
            if width == full:
                return True
            if not -(1 << width - 1) <= value < 1 << width - 1:
                return False
            raw = value & (1 << width) - 1
            if width < 7:
                return raw != 1 << width - 1
            edge = ((1 << bits) - 1 >> full - width) + (1 << digits - 1)
            return not edge - (1 << digits) < raw <= edge

        for value in steps:
            others = [w for w in range(1, full + 1) if w != width and fits(value, w)]
            if others and (not fits(value, width) or rng.random() < .05):
                new = rng.choice(others)
                code = new if new < width else new - 1
                if width < 7:
                    put(1 << width - 1, width)
                    put(code - 1, digits)
                elif width < full:
                    put(((1 << bits) - 1 >> full - width) + (1 << digits - 1) - (1 << digits) + code, width)
                else:
                    put(1 << bits | new - 1, width)
                width = new
            put(value & (1 << min(width, bits)) - 1, width)
        block = total.to_bytes(have + 7 >> 3, "little")
        out += struct.pack("<H", len(block)) + block
    return out


def it(seed: int) -> bytes:
    rng = random.Random(seed)
    tracks, samples, patterns = rng.randint(2, 20), rng.randint(2, 8), rng.randint(2, 5)
    count = rng.randint(2, 6) if rng.random() < .75 else 0
    old = count > 0 and rng.random() < .15
    orders = bytes(rng.choice([*range(patterns)] * 3 + [254]) for _ in range(rng.randint(2, 6))) + b"\xff"
    macros = rng.random() < .3
    flags = rng.randrange(2) | (4 if count else 0) | rng.randrange(8) << 3 | (128 if macros else 0)
    base = 192 + len(orders) + 4 * (count + samples + patterns)
    if macros:
        ready = b"".join(text("F0F00%d%s" % (rng.randrange(2), rng.choice(("z", "%02X" % rng.randrange(128)))), 32) for _ in range(16))
        fixed = b"".join(text("F0F00%d%02X" % (i // 16 % 2, i % 16 * 8), 32) for i in range(128))
        body = bytes(9 * 32) + ready + fixed
    else:
        body = b""
    places = []

    def put(data: bytes) -> int:
        nonlocal body
        at = base + len(body)
        body += data
        return at

    for i in range(count):
        table = b"".join(bytes((max(0, min(119, key + rng.choice((0, 0, 0, 12, -5)))), rng.choice((0, *range(1, samples + 1), *range(1, samples + 1))))) for key in range(120))
        if old:
            line, size, hold, start, end = points(rng)
            head = b"IMPI" + text(f"I{i}.ITI", 12) + b"\0" + bytes((rng.randrange(8), start, end, min(hold, end), max(hold, end))) + bytes(2) + struct.pack("<HBB", rng.choice((0, 64, 512)), rng.randrange(4), rng.randrange(2))
            head = head.ljust(32, b"\0") + text(f"instrument {i}", 26) + bytes(6) + table + bytes(200) + b"".join(bytes(p) for p in line if p[0] < 255).ljust(50, b"\xff")
        else:
            head = b"IMPI" + text(f"I{i}.ITI", 12) + b"\0" + bytes((rng.randrange(4), rng.randrange(4), rng.randrange(4))) + struct.pack("<H", rng.choice((0, 32, 256, 1024)))
            head += bytes((rng.randrange(-32, 33) & 255, 60, rng.randint(40, 128), rng.choice((128, rng.randrange(65))), rng.choice((0, 0, rng.randrange(101))), rng.choice((0, 0, rng.randrange(65))))) + bytes(4)
            head += text(f"instrument {i}", 26) + bytes((rng.choice((0, 128 | rng.randrange(128))), rng.choice((0, 128 | rng.randrange(128))), 0, 255, 255, 255)) + table
            for which in range(3):
                line, size, hold, start, end = points(rng)
                shift = 0 if which == 0 else 32
                head += bytes((rng.randrange(16) | (128 if which == 2 and rng.random() < .5 else 0), size, start, end, min(hold, end), max(hold, end)))
                head += b"".join(struct.pack("<bH", value - shift, at) for at, value in line).ljust(75, b"\0") + b"\0"
        places.append(put(head))
    for i in range(samples):
        size, wide, stereo, packed, signed = rng.choice((0, 90, 1000, 5000, 20000)), rng.random() < .5, rng.random() < .25, rng.random() < .5, rng.random() < .8
        sides = [wave(rng, size, 32767 if wide else 127) if size else [] for _ in range(2 if stereo else 1)]
        half = 0 if signed else 32768 if wide else 128
        twice = rng.random() < .5
        raw = b""
        for line in sides:
            if packed:
                raw += pack(rng, [(v + half + (32768 if wide else 128)) % (65536 if wide else 256) - (32768 if wide else 128) for v in line], wide, twice)
            else:
                raw += struct.pack(f"<{size}{'H' if wide else 'B'}", *((v + half) & (65535 if wide else 255) for v in line))
        at = put(raw)
        (start, end), (first, last) = (loop(rng, size), loop(rng, size)) if size else ((0, 0), (0, 0))
        kind = (size > 0) | wide << 1 | stereo << 2 | packed << 3 | rng.choice((0, 1, 1)) << 4 | rng.choice((0, 0, 1)) << 5 | rng.randrange(4) << 6
        places.append(put(b"IMPS" + text(f"S{i}.WAV", 12) + b"\0" + bytes((rng.randint(30, 64), kind, rng.randint(20, 64))) + text(f"sample {i}", 26) + bytes((signed | (4 if twice and packed else 0), rng.choice((0, 128 | rng.randrange(65)))))
                          + struct.pack("<7I", size, start, end, rng.choice((8363, 22050, 44100, rng.randint(3000, 60000))), first, last, at) + bytes((rng.randrange(65), rng.randrange(33), rng.randrange(256), rng.randrange(4)))))
    for _ in range(patterns):
        rows, packed = rng.choice((16, 32, 64, 7)), b""
        for _ in range(rows):
            for track in range(tracks):
                mask, cell = 0, b""
                if rng.random() < .3:
                    mask |= 1
                    cell += bytes((rng.choice((*[rng.randint(30, 90)] * 7, 255, 254, 200)),))
                if rng.random() < .3:
                    mask |= 2
                    cell += bytes((rng.randrange((count or samples) + 2),))
                if rng.random() < .2:
                    mask |= 4
                    cell += bytes((rng.choice((rng.randrange(65), rng.randrange(213))),))
                if rng.random() < .35:
                    mask |= 8
                    letter, value = rng.choice("DDEEFFGGHHIJKLMNOPQRSSSSSSSUVWXYZ"), rng.randrange(256)
                    if rng.random() < .03:
                        letter, value = rng.choice((("A", rng.randint(1, 12)), ("T", rng.randrange(256)), ("B", rng.randrange(len(orders))), ("C", rng.randrange(20)), ("S", 0xE0 | rng.randrange(4))))
                    elif letter == "S" and value >> 4 == 14:
                        value = 0x7F & value
                    cell += bytes((ord(letter) - 64, value))
                if mask or rng.random() < .05:
                    mask |= rng.choice((0, 0, 0, 16, 32, 64, 128, 240))
                    packed += bytes((track + 1 | 128, mask)) + cell
            packed += b"\0"
        places.append(put(struct.pack("<HH4x", len(packed), rows) + packed) if rng.random() < .95 else 0)
    head = b"IMPM" + text(f"Проверка {seed}", 26) + bytes((4, 16)) + struct.pack("<8H", len(orders), count, samples, patterns, 0x214, 0x100 if old else 0x214, flags, 0)
    head += bytes((rng.randint(60, 128), rng.randint(30, 100), rng.randint(2, 8), rng.randint(90, 170), 128, 0)) + bytes(10)
    head += bytes(rng.choice((rng.randrange(65), 100)) if i < tracks else 160 for i in range(64)) + bytes(rng.choice((64, rng.randrange(65))) for _ in range(64))
    return head + orders + struct.pack(f"<{len(places)}I", *places) + body


def far_it(count: int, each: int, wide: bool = True) -> bytes:
    """IT, каким его пишут настоящие редакторы: сначала заголовки всех записей, потом узор, а звук — в самом конце. Записей `count`, в каждой
    `each` отсчётов, и лежат они в файле задом наперёд: порядок звуков в нём любой."""
    orders, places = b"\0\xff", 192 + 2 + 4 * (count + 1)
    cells = b"".join(bytes((129, 3, 48 + row % 24, 1 + row % count, 0)) for row in range(64))
    pattern = struct.pack("<HH4x", len(cells), 64) + cells
    first = places + 80 * count + len(pattern)
    size = each * (2 if wide else 1)
    tone = [round((9000 if wide else 90) * math.sin(2 * math.pi * at / 32)) for at in range(32)]
    line = struct.pack("<32h" if wide else "<32b", *tone) * (each // 32 + 1)
    heads = b"".join(b"IMPS" + text(f"S{i}.WAV", 12) + bytes((0, 64, 1 | wide << 1, 64)) + text(f"sample {i}", 26) + bytes((1, 32))
                     + struct.pack("<7I", each, 0, 0, 22050, 0, 0, first + (count - 1 - i) * size) + bytes(4) for i in range(count))
    head = b"IMPM" + text("Far", 26) + bytes((4, 16)) + struct.pack("<8H", 2, 0, count, 1, 0x214, 0x214, 1, 0) + bytes((128, 48, 6, 125, 128, 0)) + bytes(10)
    head += bytes((32,)).ljust(64, b"\xa0") + bytes([64] * 64)
    return head + orders + struct.pack(f"<{count + 1}I", *(places + 80 * i for i in range(count)), places + 80 * count) + heads + pattern + line[:size] * count


MAKERS = {"mod": mod, "s3m": s3m, "xm": xm, "it": it}
