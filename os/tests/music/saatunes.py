"""Сочинитель песен E-Tracker (SAM Coupé, SAA1099): одно и то же число даёт одну и ту же песню.

Песни нарочно пёстрые: сжатые образцы, орнаменты с повтором, огибающие, шум, прыжки темпа — чтобы пройти все ветви разбора.
"""
import random
import struct


def sample(rng: random.Random, marker: int, times: dict) -> bytes:
    """Образец: высота и громкость сжаты порознь. Поэтому сначала сочиняем ход, а потом пишем его вперемежку, как читает проигрыватель."""
    out, bends, louds, count, loop = b"", 0, 0, 0, rng.random() < .6
    length, again = rng.randint(1, 40), 0
    if loop:
        again = rng.randrange(length)
    while True:
        if bends == 0:
            if loop and count >= again:
                out, loop = out + b"\xFE", False
            if count >= length:
                return out + b"\xFC"
            bends = 1
            if rng.random() < .5:
                bends = rng.choice((2, 3, 5, 9, 30))
                out += bytes([(bends - 2) << 1])
            out += bytes([1 | rng.choice((0, 0, 2, 14)) | rng.choice((0x10, 0x10, 0x10, 0x20, 0x30, 0x70, 0xF0, 0)), rng.randrange(256)])
        if louds == 0:
            kind, loud = rng.randrange(3), rng.randrange(256)
            if kind == 0 and times:
                code = rng.choice(sorted(times))
                louds, out = times[code], out + bytes([code, loud])
            elif kind == 1:
                louds = rng.randint(1, 20)
                out += bytes([marker, louds, loud])
            else:
                while loud == marker or loud in times:
                    loud = rng.randrange(256)
                louds, out = 1, out + bytes([loud])
        step = min(bends, louds)
        bends, louds, count = bends - step, louds - step, count + step


def ornament(rng: random.Random) -> bytes:
    out = b""
    again = rng.randrange(6) if rng.random() < .7 else -1
    for i in range(rng.randint(1, 8)):
        if i == again:
            out += b"\xFE"
        if rng.random() < .4:
            out += bytes([0x60 + rng.randrange(12)])
        out += bytes([rng.choice((0, 3, 4, 7, 12, 19, 0x54))])
    return out + b"\xFF"


def voice(rng: random.Random, rows: int, samples: int, ornaments: int, first: bool) -> bytes:
    """Дорожка одного голоса: до байта «жди столько строк» идёт сколько угодно команд."""
    out, row = b"", 0
    while row < rows:
        if first and row == 0:
            out += bytes([rng.randrange(2, 8)])                                         # темп
        if row == 0:
            out += bytes([0x52 + rng.randrange(samples), 0x72 + rng.randrange(20, 60)])
        else:
            pick = rng.random()
            out += b"\x50" if pick < .1 else bytes([0x72 + rng.randrange(0x5F)]) if pick < .8 else b""
            for chance, low, high in ((.3, 0x52, 0x52 + samples), (.25, 0x30, 0x30 + ornaments), (.05, 0x2E, 0x30), (.12, 0x21, 0x2E), (.2, 0x11, 0x18), (.08, 0x0F, 0x11), (.03, 1, 8)):
                if rng.random() < chance:
                    out += bytes([rng.randrange(low, high)])
        wait = min(rng.choice((0, 0, 1, 1, 3, 7)), rows - row - 1)
        out += bytes([0xD2 + wait])
        row += wait + 1
    return out + b"\x51"


def etracker(seed: int) -> bytes:
    rng = random.Random(seed)
    marker, times = 0x55, {code: rng.randint(1, 12) for code in rng.sample([c for c in range(1, 256) if c != 0x55], rng.randrange(6))}
    samples, ornaments, patterns = rng.randint(2, 8), rng.randint(1, 5), rng.randint(1, 4)
    data = bytearray(b"\0" * 10 + b"ETracker (C) BY ESI.")

    def add(block: bytes) -> int:
        data.extend(block)
        return len(data) - len(block)
    places = [add(sample(rng, marker, times)) for _ in range(samples)]
    jumps = [add(ornament(rng)) for _ in range(ornaments)]
    voices = []
    for _ in range(patterns):
        rows = rng.choice((8, 16, 31, 64))
        voices += [add(voice(rng, rows, samples, ornaments, number == 0)) for number in range(6)]
    packing = add(bytes([marker]) + b"".join(bytes(pair) for pair in times.items()) + b"\0")
    order, count = b"", rng.randint(1, 6)
    again = rng.randrange(count)
    for number in range(count):
        order += b"\xFE" if number == again else b""
        order += bytes([0x60 + rng.randrange(12)]) if rng.random() < .3 else b""
        order += bytes([3 * rng.randrange(patterns)])
    order = add(order + b"\xFF")
    # У таблицы образцов 32 места, но занятых меньше: на остальные никто не ссылается.
    tables = [add(struct.pack(f"<{len(table)}H", *table)) for table in (voices, places, jumps)]
    data[:10] = struct.pack("<5H", order, *tables, packing)
    return bytes(data)


MAKERS = {"saa": etracker}
