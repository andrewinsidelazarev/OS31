"""Сочинитель песен MoonBlaster: MWM (волны), MFM (FM и волны) и наборов звуков MWK.

Клетка узора — {(строка, дорожка): число}. Числа: 1–96 — нота, 97 — отпустить, дальше у волн и у FM своё (formats/opl/src/moon).
Дорожка 24 — команды всей песне.
"""
import random
import struct

MWM = {"head": b"MBMS\x10\x08", "size": 278, "sides": 2, "speed": 26, "timer": 27, "detune": 28, "shake": 52, "begin": 100, "numbers": 124, "volumes": 172, "name": 220, "kit": 270}
MFM = {"head": b"MBMS\x10\x01", "size": 812, "fm": 2, "paired": 0x10A, "sides": 0x212, "speed": 0x22A, "timer": 0x22B, "drums": 0x22C, "detune": 0x22D, "pairs": 0x245,
       "shake": 0x246, "begin": 0x276, "numbers": 0x28E, "volumes": 0x2AE, "name": 718}
COMMAND = 24
SKIP = 24                                                                               # узор кончился раньше


def pattern(cells: dict) -> bytes:
    out = bytearray()
    for line in range(16):
        row = [cells.get((line, track), 0) for track in range(25)]
        if not any(row):
            out.append(0xFF)
            continue
        out.append(row[0])
        out += sum(1 << 23 - i for i, value in enumerate(row[1:]) if value).to_bytes(3, "big") + bytes(value for value in row[1:] if value)
    return bytes(out)


def song(form: dict, patterns: list, order=(0,), loop: int = 255, second: bool = False, **settings) -> bytes:
    """Настройка — число, список чисел или строка. `second` — узоры лежат не в первом куске, а во втором."""
    head = bytearray(form["size"])
    head[form["name"]:form["name"] + 50] = b" " * 50
    if "kit" in form:
        head[form["kit"]:form["kit"] + 8] = b"NONE    "
    head[0], head[1] = len(order) - 1, loop
    for name, value in ({"speed": 6, "sides": [0] * 24} | settings).items():
        data = value.encode().ljust(8 if name == "kit" else 50) if isinstance(value, str) else bytes(value) if isinstance(value, (list, tuple, bytes)) else bytes((value,))
        head[form[name]:form[name] + len(data)] = data
    body, places, start = bytearray(), [], 0 if second else len(head) + len(order) + 2 * len(patterns)
    for cells in patterns:
        places.append((1 << 14 if second else 0) | start + len(body))
        body += pattern(cells)
    chunk = lambda data: struct.pack("<HB", len(data), 1) + data
    return form["head"] + bytes(head) + bytes(order) + struct.pack(f"<{len(places)}H", *places) + (chunk(b"\0") if second else b"") + chunk(bytes(body)) + bytes(3)


def kit(sounds: dict, instruments: list) -> bytes:
    """`sounds`: номер → (род, девять байтов заголовка микросхемы, отсчёты). Инструмент: (сдвигать ли, [(граница, звук, нота), …])."""
    kinds, body = bytearray(64), bytearray()
    for number, (kind, head, data) in sorted(sounds.items()):
        kinds[number] = kind | 1
        body += bytes(2) + head + struct.pack("<H", len(data)) + data
    records = b"".join(bytes((moves,)) + b"".join(map(bytes, parts)).ljust(24, b"\xff") for moves, parts in instruments)
    return b"MBMS\x10\x0d" + sum(len(data) for *_, data in sounds.values()).to_bytes(3, "little") + bytes((len(instruments),)) + bytes(kinds) + records + bytes(body)


def loop(samples: int, start: int = 0) -> bytes:
    """Заголовок звука: повторяется с этого отсчёта, огибающая — сразу и до конца."""
    return struct.pack(">HH", start, 0x10000 - samples) + bytes((0x00, 0xF0, 0x00, 0x0F, 0x00))


# Случайные песни: в них есть все события. Записи, которые из них выходят, сверены с проигрывателем Moonsoft.

# Таблицы инструментов у двух его проигрывателей разошлись: в той, что для MFM, есть опечатки, и мы берём другую. Эти инструменты в песнях MFM
# для сверки не годятся.
TYPOS = {0, 1, 4, 8, 73, 88, 95, 101, 104, 107, 161, 166, 167, 168}

def some_kit() -> bytes:
    rng = random.Random(7)
    sounds = {number: (rng.choice((0, 2, 4)) | rng.choice((0, 0x40, 0x80)), loop(60), rng.randbytes(120)) for number in (0, 1, 2, 5)}
    return kit(sounds, [(1, [(40, 0, 50), (60, 1, 55), (255, 2, 60)]), (0, [(255, 5, 12)]), (1, [(30, 1, 40), (255, 0, 35)])])


def wave_event(rng: random.Random, plain: bool = False) -> int:
    return rng.choice((rng.randrange(25, 73), rng.randrange(25, 73), 97, rng.randrange(98, 104), rng.randrange(146, 178), rng.randrange(178, 193), rng.randrange(200, 205), rng.randrange(212, 231),
                       97 if plain else rng.randrange(231, 238), rng.randrange(238, 241), 241))


def fm_event(rng: random.Random) -> int:
    return rng.choice((rng.randrange(25, 73), rng.randrange(25, 73), 97, rng.randrange(98, 106), rng.randrange(122, 186), rng.randrange(186, 189), rng.randrange(196, 201), rng.randrange(208, 227),
                       rng.randrange(227, 240), rng.randrange(240, 247), rng.randrange(247, 250)))


def shakes(rng: random.Random) -> list:
    """Три таблицы дрожи: прибавки по очереди, а десять — «сначала»."""
    return [value for _ in range(3) for value in ([rng.choice((1, 2, 3, 125, 126, 127)) for _ in range(rng.randrange(2, 12))] + [10] * 16)[:16]]


def some(form: dict, seed: int, own: bool = True) -> bytes:
    rng, fm = random.Random(seed), form is MFM
    patterns = []
    for number in range(4):
        cells = {(0, track): rng.randrange(30, 60) for track in range(24)} if number == 0 else {}
        for line in range(16):
            for track in range(24):
                if rng.random() < .25 and (line or number):
                    cells[line, track] = fm_event(rng) if fm and track < 18 else wave_event(rng, fm)
        cells[rng.randrange(8, 16), COMMAND] = rng.choice((SKIP, 25 - rng.randrange(3, 8), 52 + rng.randrange(-12, 13)))
        patterns.append(cells)
    pick = lambda count, *most: [rng.randrange(*most) for _ in range(count)]
    common = dict(order=(0, 1, 2, 3, 1), speed=rng.randrange(3, 9), timer=rng.choice((0, 1, 220)), shake=shakes(rng), begin=pick(24, 1, 4), second=bool(seed & 1), volumes=pick(6, 32))
    if not fm:
        return song(MWM, patterns, sides=pick(24, 16), detune=pick(24, 9), numbers=[*pick(3, 175), 175] + ([176, 178] if own else pick(2, 175)), kit="SOME" if own else "NONE", **common)
    return song(MFM, patterns, sides=pick(18, 1, 4) + pick(6, 16), detune=pick(18, 5) + [0] * 6, numbers=[*(number for number in pick(40, 175) if number not in TYPOS)][:5] + [175], pairs=rng.randrange(7), drums=rng.choice((0, 0xC0)),
                fm=rng.randbytes(264), paired=rng.randbytes(264), **common)
