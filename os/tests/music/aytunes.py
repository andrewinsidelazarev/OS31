"""Сочинитель песен для AY и YM2203: случайные ноты и команды — но файл правильный, во всех видах, которые здесь есть.

Музыки в этом нет, зато за секунды звучат сочетания, которые в настоящих песнях пришлось бы искать годами. Одно и то же число `seed` всегда
даёт одну и ту же песню.
"""
import random
import struct


def text(name: str, size: int) -> bytes:
    return name.encode("cp866", "replace")[:size].ljust(size, b" ")


def word(value: int) -> bytes:
    return struct.pack("<H", value & 65535)


def split(rng: random.Random, rows: int) -> list:
    """Разбить узор на куски: в начале каждого голос читает команды, остальные строки только звучит."""
    parts = []
    while rows:
        parts.append(min(rows, rng.choice((1, 1, 2, 2, 3, 4, 8))))
        rows -= parts[-1]
    return parts


# ---- Pro Tracker 3 ----

def pt3_line(rng: random.Random, rows: int, samples: int, ornaments: int, tempo: bool) -> bytes:
    """Лента одного голоса. Числа медленных команд стоят после ноты и в обратном порядке."""
    out = b""
    for part in split(rng, rows):
        sample, ornament, shape = rng.randrange(1, samples), rng.randrange(ornaments), rng.randint(1, 14)
        period = struct.pack(">H", rng.choice((rng.randrange(20, 600), rng.randrange(65536))))
        out += bytes((0xB1, part))
        roll = rng.random()
        if roll < .15:
            out += bytes((0xF0 + ornament, sample * 2))
        elif roll < .25:
            out += bytes((0x10 + shape,)) + period + bytes((sample * 2,))
        elif roll < .3:
            out += bytes((0x10, sample * 2))
        else:
            out += bytes((0xD0 + min(sample, 31),)) if rng.random() < .4 else b""
            out += bytes((0x40 + ornament,)) if rng.random() < .3 else b""
            out += bytes((0xB1 + shape,)) + period if rng.random() < .15 else b""
            out += b"\xB0" if rng.random() < .1 else b""
        out += bytes((0xC0 + rng.randint(1, 15),)) if rng.random() < .4 else b""
        out += bytes((0x20 + rng.randrange(32),)) if rng.random() < .15 else b""
        slow = [code for code in (1, 2, 3, 4, 5, 8, 9) if rng.random() < .1 and (code != 9 or tempo)]
        if 1 in slow and 2 in slow:
            slow.remove(1)
        rng.shuffle(slow)
        numbers = {1: bytes((rng.randrange(4),)) + word(rng.randint(-60, 60)), 2: bytes((rng.randint(1, 3),)) + word(rng.randrange(65536)) + word(rng.randint(-60, 60)),
                   3: bytes((rng.randrange(3),)), 4: bytes((rng.randrange(3),)), 5: bytes((rng.randint(1, 6), rng.randint(1, 6))),
                   8: bytes((rng.randrange(5),)) + word(rng.randint(-40, 40)), 9: bytes((rng.randint(2, 8),))}
        out += bytes(slow)
        out += bytes((0x50 + rng.randrange(8, 90),)) if 2 in slow or rng.random() < .7 else rng.choice((b"\xC0", b"\xD0"))
        out += b"".join(numbers[code] for code in reversed(slow))
    return out + b"\0"


def pt3(seed: int, six: bool = False) -> bytes:
    """`six` — шесть голосов под одним порядком: песня сразу для двух микросхем."""
    rng = random.Random(seed)
    pairs = rng.randint(2, 4)
    patterns = pairs * (2 if six else 1)
    order = [rng.randrange(pairs) for _ in range(rng.randint(2, 5))]
    samples, ornaments = rng.randint(3, 12), rng.randint(2, 8)
    head = (f"ProTracker 3.{rng.randrange(3, 8)} compilation of " if rng.random() < .7 else "Vortex Tracker II 1.0 module: ").encode().ljust(30)[:30]
    head += text(f"Проверка {seed}", 32) + b" by " + text("Сочинитель", 32) + bytes((patterns if six else 32, rng.randrange(4), rng.randint(2, 7), len(order), rng.randrange(len(order))))
    place = 201 + len(order) + 1
    body = b"".join([b"\0" * 6 * patterns])
    rows = [rng.choice((16, 24, 32)) for _ in range(pairs)]
    lines = []
    for number in range(patterns):
        count = rows[number] if number < pairs else rows[patterns - 1 - number]            # вторая тройка берёт узоры с конца
        for voice in range(3):
            lines.append(place + len(body))
            body += pt3_line(rng, count, samples, ornaments, tempo=number < pairs)
    where = [0] * 32
    for number in range(1, samples):
        where[number] = place + len(body)
        size = rng.randint(1, 12)
        body += bytes((rng.randrange(size), size))
        for _ in range(size):
            body += bytes((rng.choice((rng.randrange(256), rng.randrange(32) * 2 + 1)), rng.randrange(256) if rng.random() < .3 else rng.choice((0, 0x10, 0x80, 0x90)) | rng.randint(4, 15)))
            body += word(rng.randint(-20, 20) if rng.random() < .3 else 0)
    found = [place + len(body)] + [0] * 15
    body += b"\0\1\0"
    for number in range(1, ornaments):
        found[number] = place + len(body)
        size = rng.randint(1, 8)
        body += bytes((rng.randrange(size), size)) + bytes(rng.randint(-12, 24) & 255 for _ in range(size))
    body = b"".join(map(word, lines)) + body[len(lines) * 2:] + bytes(1200)                # с чужого места образец может уйти далеко за край
    return head + word(place) + b"".join(map(word, where + found)) + bytes(number * 3 for number in order) + b"\xFF" + body


def pair(one: bytes, two: bytes, kinds: tuple = ("PT3", "PT3")) -> bytes:
    """TurboSound: две песни подряд и подпись."""
    return one + two + kinds[0].encode() + b"!" + word(len(one)) + kinds[1].encode() + b"!" + word(len(two)) + b"02TS"


# ---- Pro Tracker 2 ----

def pt2(seed: int) -> bytes:
    rng = random.Random(seed)
    patterns, samples, ornaments = rng.randint(2, 4), rng.randint(3, 10), rng.randint(2, 6)
    order = [*range(patterns), *(rng.randrange(patterns) for _ in range(rng.randint(0, 2)))]
    rng.shuffle(order)
    place = 131 + len(order) + 1
    body, lines = bytes(6 * patterns + 2), []
    for _ in range(patterns):
        rows = rng.choice((16, 24, 32))
        for voice in range(3):
            lines.append(place + len(body))
            for part in split(rng, rows):
                body += bytes((0x20 + part - 1,))
                body += bytes((0xE0 + rng.randrange(1, samples),)) if rng.random() < .5 else b""
                body += bytes((0x60 + rng.randrange(ornaments),)) if rng.random() < .3 else b""
                body += bytes((0x10 + rng.randint(3, 15),)) if rng.random() < .3 else b""
                body += rng.choice((b"\x7F", bytes((0x70 + rng.randint(1, 14),)) + word(rng.randrange(20, 900)))) if rng.random() < .25 else b""
                body += bytes((0x0F, rng.randint(2, 7))) if rng.random() < .04 else b""
                roll = rng.random()
                step = rng.randint(-20, 20) or 3
                if roll < .1:
                    body += bytes((0x0E, step & 255))
                elif roll < .2:
                    body += bytes((0x0D, step & 255)) + word(rng.randrange(200))
                body += bytes((0x80 + rng.randrange(8, 90),)) if roll < .2 or rng.random() < .7 else rng.choice((b"\xE0", b"\x70"))
            body += b"\0"
    where = [0] * 32
    for number in range(1, samples):
        where[number] = place + len(body)
        size = rng.randint(1, 12)
        body += bytes((size, rng.randrange(size)))
        for _ in range(size):
            body += bytes((rng.randrange(256) & (~3 if rng.random() < .8 else 255), rng.randint(3, 15) << 4 | (rng.random() < .1), rng.randrange(30) if rng.random() < .3 else 0))
    found = [place + len(body)] + [0] * 15
    body += b"\1\0\0"
    for number in range(1, ornaments):
        found[number] = place + len(body)
        size = rng.randint(1, 8)
        body += bytes((size, rng.randrange(size))) + bytes(rng.randint(-12, 24) & 255 for _ in range(size))
    body = b"".join(map(word, lines)) + body[len(lines) * 2:] + bytes(1200)
    head = bytes((rng.randint(2, 7), len(order), rng.randrange(len(order)))) + b"".join(map(word, where + found)) + word(place) + text(f"Проверка {seed}", 30)
    return head + bytes(order) + b"\xFF" + body


# ---- Sound Tracker ----

def stc(seed: int) -> bytes:
    rng = random.Random(seed)
    patterns, samples, ornaments = rng.randint(2, 4), rng.randint(2, 8), rng.randint(2, 6)
    body = b""
    for number in range(1, samples):
        body += bytes((number,))
        for _ in range(32):
            level, detune = rng.randint(4, 15), rng.randrange(256) if rng.random() < .15 else 0
            body += bytes((level, (0x80 if rng.random() < .8 else rng.randrange(32)) | (0x40 if rng.random() < .1 else 0) | rng.choice((0, 0x20)), detune))
        body += bytes((rng.randrange(33), rng.randint(1, 16))) if rng.random() < .7 else bytes(2)
    positions = 0x1B + len(body)
    order = [(rng.randint(1, patterns), rng.randint(-5, 5) & 255) for _ in range(rng.randint(2, 5))]
    body += bytes((len(order) - 1,)) + b"".join(map(bytes, order))
    shifts = 0x1B + len(body)
    body += bytes(33) + b"".join(bytes((number,)) + bytes(rng.randrange(13) for _ in range(32)) for number in range(1, ornaments))
    table = 0x1B + len(body)
    at, lines, rows = table + 7 * patterns + 1, b"", []
    for number in range(1, patterns + 1):
        places, count = [], rng.choice((16, 32))
        for voice in range(3):
            places.append(at + len(lines))
            for part in split(rng, count):
                lines += bytes((0xA1 + part - 1,))
                lines += bytes((0x60 + rng.randrange(1, samples),)) if rng.random() < .5 or len(lines) + at == places[-1] + 1 else b""
                lines += rng.choice((bytes((0x70 + rng.randrange(ornaments),)), b"\x82", bytes((0x83 + rng.randrange(12), rng.randrange(256))))) if rng.random() < .3 else b""
                lines += bytes((rng.randrange(8, 85),)) if rng.random() < .75 else rng.choice((b"\x80", b"\x81"))
            lines += b"\xFF"
        rows.append(bytes((number,)) + b"".join(map(word, places)))
    head = bytes((rng.randint(2, 7),)) + word(positions) + word(shifts) + word(table) + text(f"Проверка {seed}", 18) + bytes(2)
    return head + body + b"".join(rows) + b"\xFF" + lines


# ---- запись регистров AY ----

def psg(seed: int, ticks: int = 400) -> bytes:
    rng = random.Random(seed)
    out = b"PSG\x1A" + bytes(12)
    left = ticks
    while left > 0:
        out += b"\xFF"
        left -= 1
        for register in rng.sample(range(14), rng.randrange(14)):
            top = (255, 15, 255, 15, 255, 15, 31, 63, 31, 31, 31, 255, 255, 15)[register]
            out += bytes((register, rng.randint(0, top) if register not in (3, 5, 1) else rng.randrange(4)))
        if rng.random() < .1:
            count = rng.randint(1, 5)
            out += bytes((0xFE, count))
            left -= 4 * count
    return out + b"\xFD"


# ---- TurboSound FM: две YM2203 ----

def instrument(rng: random.Random, voice: int) -> list:
    """Записи, из которых получается звук одного голоса: у каждого из четырёх операторов множитель, громкость и огибающая."""
    out = []
    for operator in range(4):
        at = 4 * operator + voice
        out += [(0x30 + at, rng.randrange(128)), (0x40 + at, rng.randrange(60)), (0x50 + at, rng.randrange(4) << 6 | rng.randint(8, 31)), (0x60 + at, rng.randrange(20)),
                (0x70 + at, rng.randrange(16)), (0x80 + at, rng.randrange(256)), (0x90 + at, rng.choice((0, 0, rng.randint(8, 15))))]
    return out + [(0xB0 + voice, rng.randrange(64))]


def pitch(rng: random.Random) -> int:
    return rng.randint(1, 6) << 11 | rng.randint(617, 1240)


def tfd(seed: int, ticks: int = 400) -> bytes:
    rng = random.Random(seed)
    out = b"TFMD" + f"Проверка {seed}".encode("cp866") + b"\0" + "Сочинитель".encode("cp866") + b"\0\0\xFF"
    again, left = rng.randrange(ticks), ticks
    while left > 0:
        for chip in range(2):
            out += bytes((0xFC + chip,))
            for voice in range(3):
                if left == ticks or rng.random() < .03:
                    out += b"".join(map(bytes, instrument(rng, voice)))
                if rng.random() < .1:
                    note = pitch(rng)
                    out += bytes((0x28, voice, 0xA4 + voice, note >> 8, 0xA0 + voice, note & 255, 0x28, 0xF0 | voice))
                elif rng.random() < .1:
                    out += bytes((0x28, voice))
            if rng.random() < .02:                                                       # третий голос: у каждого оператора своя высота
                out += bytes((0x27, rng.choice((0, 0x40)), 0xAD, 0x22, 0xA9, 0x69, 0xAE, 0x23, 0xAA, 0x11, 0xAC, 0x1A, 0xA8, 0xAA))
        if left <= again:
            out, again = out + b"\xFA", -1
        out += b"\xFF"
        left -= 1
        if rng.random() < .1:
            count = rng.randrange(6)
            out += bytes((0xFE, count))
            left -= 3 + count
    return out + b"\xFB"


def tfc(seed: int) -> bytes:
    """Шесть лент, у каждой своя длина и своё место повтора. Есть все виды команд, и ссылки на уже сыгранное тоже."""
    rng = random.Random(seed)
    strings = f"Проверка {seed}".encode("cp866") + b"\0" + "Сочинитель".encode("cp866") + b"\0\0"
    start, body, lines = 34 + len(strings), b"", []

    def record(voice: int, key: bool, more: list = ()) -> bytes:
        """Запись: нажать клавишу или отпустить, новая высота и сколько угодно (до 31) других регистров."""
        return bytes(((0x80 if key else 0x40) | 1 | len(more) << 1,)) + struct.pack(">H", pitch(rng)) + b"".join(map(bytes, more))

    for number in range(6):
        voice, line = number % 3, b""
        lines.append(start + len(body))
        tools = instrument(rng, voice)
        steps, borrow = [], []
        for part in range(0, 29, 15):
            steps.append(record(voice, part > 0, tools[part:part + 15]))
        for _ in range(rng.randint(30, 80)):
            roll = rng.random()
            if roll < .35:
                steps.append(bytes((0xFF - rng.randint(1, 12),)))                          # пауза
            elif roll < .6:
                steps.append(record(voice, True))
            elif roll < .65:
                steps.append(b"\x40")                                                      # отпустить клавишу
            elif roll < .85:
                steps.append(bytes((0xC0 + rng.randrange(16),)))                           # чуть сдвинуть высоту
            elif roll < .92:
                steps.append("near" if rng.random() < .5 else "far")
            else:
                steps.append("borrow")
        again, records, plain = rng.randrange(2, len(steps)), [], []
        for i, step in enumerate(steps):
            at = len(line)
            if i == again:
                line += b"\x7E"
                at += 1
                plain = []                                                               # через место повтора ссылок не делаем
            if step == "near" and (near := [place for place in records if 2 <= at + 2 - place <= 256]):
                line += bytes((0xFF, rng.choice(near) - at - 2 + 256))
            elif step in ("near", "far"):
                line += b"\xBF" + struct.pack(">h", rng.choice(records) - at - 3)
            elif step == "borrow" and len(plain) > 4:
                first = rng.randrange(len(plain) - 3)
                line += bytes((0xD0, rng.randint(2, 3))) + struct.pack(">h", plain[first] - at - 4)
                plain = []
            elif step != "borrow":
                if step[0] < 0xBF:
                    records.append(at)
                line += step
                plain.append(at)
                if 0xE0 <= step[0]:
                    plain = []                                                           # пауза внутри ссылки считается по-своему
        body += line + b"\x7F"
    head = b"TFMcom" + bytes(3) + bytes((rng.choice((50, 50, 60)),)) + b"".join(map(word, lines)) + bytes(12)
    return head + strings + body


# ---- VTX: запись регистров, сжатая способом LH5 ----

def lh5(data: bytes) -> bytes:
    """Сжать. Все коды здесь одной длины: так таблицы получаются самыми простыми, а повторы работают как у настоящего архиватора."""
    bits, codes, at, seen = [], [], 0, {}
    while at < len(data):
        key, best = data[at:at + 3], 0
        if len(key) == 3 and (back := at - seen.get(key, -1 << 20)) <= 8000:
            while best < 256 and at + best < len(data) and data[at + best] == data[at + best - back]:
                best += 1
        if best >= 3:
            far = back - 1
            width = far.bit_length()
            codes.append(f"{253 + best:09b}{width:04b}" + (f"{far & (1 << width - 1) - 1:0{width - 1}b}" if width > 1 else ""))
        else:
            best = 1
            codes.append(f"{data[at]:09b}")
        for place in range(at, at + best):
            seen[data[place:place + 3]] = place
        at += best
    for first in range(0, len(codes), 3000):
        part = codes[first:first + 3000]
        # Число кодов; длины длин — одна на всех, 9 + 2; 510 кодов; 14 кодов расстояния по 4 бита.
        bits.append(f"{len(part):016b}{0:05b}{11:05b}{510:09b}{14:04b}" + "100" * 14 + "".join(part))
    whole = "".join(bits)
    whole += "0" * (-len(whole) % 8)
    return int(whole, 2).to_bytes(len(whole) // 8, "big")


def vtx_of(ticks: list, chip: bytes = b"ay", places: int = 1, again: int = 0, clock: int = 1773400, rate: int = 50, title: str = "", author: str = "") -> bytes:
    """`ticks` — регистры по тикам, по четырнадцать чисел; 255 в последнем — «форму огибающей не трогать»."""
    data = bytes(tick[register] for register in range(14) for tick in ticks)
    head = chip + bytes((places,)) + struct.pack("<HIBHI", again, clock, rate, 2005, len(data))
    return head + title.encode("cp866") + b"\0" + author.encode("cp866") + b"\0Editor\0Test\0Note\0" + lh5(data)


def vtx(seed: int) -> bytes:
    rng, regs, ticks = random.Random(seed), [0] * 13, []
    for _ in range(300):
        for register in range(13):
            if rng.random() < .1:
                regs[register] = rng.randrange({1: 16, 3: 16, 5: 16, 6: 32, 7: 64, 8: 32, 9: 32, 10: 32}.get(register, 256))
        ticks.append([*regs, rng.randrange(16) if rng.random() < .05 else 255])
    return vtx_of(ticks, rng.choice((b"ay", b"ym")), rng.randrange(7), rng.randrange(300))


# ---- FXM: у каждого голоса своя программа ----

def fxm_of(*voices: list, parts: dict | None = None, address: int = 0xC000) -> bytes:
    """Голос — список из байтов и имён. Имя — это адрес куска из `parts` или начала самого голоса («a», «b», «c»)."""
    pieces = {**dict(zip("abc", voices)), **(parts or {})}
    size = lambda piece: sum(2 if isinstance(step, str) else 1 for step in piece)
    places, at = {}, address + 6
    for name, piece in pieces.items():
        places[name], at = at, at + size(piece)
    body = b"".join(word(places[step]) if isinstance(step, str) else bytes((step,)) for piece in pieces.values() for step in piece)
    return b"FXSM" + word(address) + b"".join(word(places[name]) for name in "abc") + body


def fxm(seed: int) -> bytes:
    rng, voices = random.Random(seed), []
    for name in "abc":
        voice = [0x87, "loud", 0x86, "bend"]
        for _ in range(rng.randint(3, 9)):
            voice += rng.choice(([0x81, "tune"], [0x82, rng.randint(2, 4), rng.randint(1, 80), 6, 0x83], [0x84, rng.randrange(32)], [0x85, rng.choice((0, 1, 8, 9))], [0x88, rng.randrange(6)],
                                 [0x8F, 0x8E, 12, rng.randint(1, 60), 9, 0x90], [0x8D, rng.randrange(8)], [0x86, "sharp"], [rng.randint(1, 84), rng.randint(1, 30)], [0, rng.randint(1, 20)]))
        voices.append([*voice, rng.randint(1, 84), 5, 0x80, name])
    parts = {"loud": [15, 3, 12, 4, 0x32 + 9, 0x32 + 8, 6, 200, 0x80, "loud"], "bend": [2, 254, 0, 0x80, "bend"], "sharp": [0x82, 12, 0x83, 1, 255, 0x80, "bend"],
             "tune": [30, 5, 34, 5, 37, 10, 0x89]}
    return fxm_of(*voices, parts=parts)


# ---- Flash Tracker ----

def fls_of(tempo: int, order: list, patterns: list, samples: list, ornaments: list, base: int = 0x9C40) -> bytes:
    """Узор — три ленты. Образец — место повтора, его длина и 32 шага по три байта. Орнамент — 32 сдвига."""
    table = 6 + 6 * len(patterns)
    positions = table + 2 * len(ornaments) + 4 * len(samples)
    at = positions + len(order) + 2
    rows, lines = b"", b""
    for pattern in patterns:
        for line in pattern:
            rows += word(base + at + len(lines))
            lines += line + b"\xFF"
    shifts = at + len(lines)
    waves = shifts + 32 * len(ornaments)
    head = word(base + positions) + word(base + table) + word(base + table + 2 * len(ornaments)) + rows
    head += b"".join(word(base + shifts + 32 * number) for number in range(len(ornaments)))
    head += b"".join(bytes(sample[:2]) + word(base + waves + 96 * number) for number, sample in enumerate(samples))
    return head + bytes((tempo, *order, 0)) + lines + b"".join(map(bytes, ornaments)) + b"".join(bytes(sample[2]) for sample in samples)


def fls(seed: int) -> bytes:
    rng = random.Random(seed)
    samples = [(rng.randrange(33), rng.randint(1, 32), [value for _ in range(32) for value in (rng.randint(4, 15), rng.choice((0x80, 0xC0, 0xA0, rng.randrange(32))), rng.randrange(4))])
               for _ in range(rng.randint(2, 8))]
    ornaments = [[rng.choice((0, 0, 3, 7, 12, 244)) for _ in range(32)] for _ in range(rng.randint(2, 6))]
    patterns = []
    for _ in range(rng.randint(2, 4)):
        count, lines = rng.choice((16, 32)), []
        for _ in range(3):
            line = b""
            for part in split(rng, count):
                line += bytes((0xA0 + part,))
                line += bytes((0x60 + rng.randrange(len(samples)),)) if rng.random() < .5 else b""
                line += rng.choice((bytes((0x70 + rng.randrange(len(ornaments) + 1),)), bytes((0x82 + rng.randrange(13), rng.randrange(256))))) if rng.random() < .3 else b""
                line += bytes((rng.randrange(8, 85),)) if rng.random() < .75 else rng.choice((b"\x80", b"\x81"))
            lines.append(line)
        patterns.append(lines)
    return fls_of(rng.randint(2, 7), [rng.randint(1, len(patterns)) for _ in range(rng.randint(2, 5))], patterns, samples, ornaments)


# ---- AY: программа для ZX Spectrum или Amstrad CPC ----

def ay_of(songs: list, author: str = "", first: int = 0, kind: bytes = b"ZXAYEMUL") -> bytes:
    """Песня — словарь: `name`, `length` и `fade` в тиках, `high` и `low` для регистров, `points` — стек, начало, проигрыватель, `blocks` — {адрес: байты}. Все ссылки
    отсчитываются от того места, где записаны."""
    out, links = bytearray(kind + bytes((0, 3, 0, 0)) + bytes(4) + bytes((len(songs) - 1, first)) + bytes(2)), []

    def put(at: int, data: bytes) -> None:                                               # записать `data` в конец, а в `at` — ссылку на них
        links.append((at, len(out)))
        out.extend(data)

    put(12, author.encode("cp866") + b"\0")
    put(18, bytes(4 * len(songs)))
    table = len(out) - 4 * len(songs)
    for number, song in enumerate(songs):
        put(table + 4 * number, song.get("name", "").encode("cp866") + b"\0")
        put(table + 4 * number + 2, song.get("data") or bytes(4) + struct.pack(">HHBB", song.get("length", 0), song.get("fade", 0), song.get("high", 0), song.get("low", 0)) + bytes(4))
        if "data" in song:
            continue
        body = len(out) - 14
        put(body + 10, struct.pack(">3H", *song["points"]))
        blocks, list_at = song["blocks"], len(out)
        put(body + 12, b"".join(struct.pack(">HHH", at, len(data), 0) for at, data in blocks.items()) + bytes(2))
        for place, data in enumerate(blocks.values()):
            put(list_at + 6 * place + 4, data)
    for at, to in links:
        struct.pack_into(">h", out, at, to - at)
    return bytes(out)


def z80_player(table: bytes, amstrad: bool = False) -> bytes:
    """Программа для Z80, адрес 32768: `начало` — взять таблицу, `32768 + 16` — проигрыватель. Таблица — пары «регистр, значение»; 255 — конец тика, 254 — сначала."""
    if amstrad:                                                                          # регистр и значение кладут в порт F4, что с ними делать — в F6
        out = bytes.fromhex("06F4 ED79 06F6 3EC0 ED79 AF ED79 06F4 7E 23 ED79 06F6 3E80 ED79 AF ED79")
    else:
        out = bytes.fromhex("01FDFF ED79 7E 23 06BF ED79")
    begin = bytes.fromhex("210081 2200FF C9").ljust(16, b"\0")                           # LD HL,table / LD (ptr),HL / RET
    loop = bytes.fromhex("7E 23 FEFF") + bytes((0x28, len(out) + 2)) + out               # LD A,(HL) / INC HL / CP 255 / JR Z,end
    loop += bytes((0x18, 254 - len(loop)))
    end = bytes.fromhex("2200FF 7E FEFE C0 210081 2200FF C9")                             # LD (ptr),HL / LD A,(HL) / CP 254 / RET NZ / сначала
    return (begin + bytes.fromhex("2A00FF") + loop + end).ljust(256, b"\0") + table


def zxay(seed: int) -> bytes:
    rng, songs = random.Random(seed), []
    for number in range(rng.randint(1, 3)):
        table = b""
        for _ in range(rng.randint(20, 90)):
            table += b"".join(bytes((register, rng.randrange({1: 3, 3: 3, 5: 3, 6: 32, 7: 64, 8: 17, 9: 17, 10: 17, 13: 16}.get(register, 256)))) for register in range(14) if rng.random() < .3) + b"\xFF"
        songs.append({"name": f"Песня {number}", "length": rng.randint(100, 400), "fade": rng.choice((0, 50)), "points": (0xF000, 0x8000, 0x8010), "blocks": {0x8000: z80_player(table + b"\xFE", seed % 3 == 0)}})
    return ay_of(songs, "Сочинитель")


# ---- TFM Music Maker ----

def tfe_of(order: list, patterns: dict, instruments: list, speeds: tuple = (6, 6, 1), again: int = 0, title: str = "", author: str = "") -> bytes:
    """`patterns` — {номер: (строк, {(голос, строка): (нота, громкость, инструмент, команда, число, …)})}. Нота — полутонов от самой низкой, -1 — отпустить, None — нет."""
    raw = bytearray(4341209)
    raw[:8] = b"TFMfmtV2"
    raw[8:13] = bytes((*speeds, len(order) & 255, again))
    raw[19:19 + len(author)] = author.encode("cp866")
    raw[83:83 + len(title)] = title.encode("cp866")
    raw[531:531 + len(order)] = bytes(order)
    for number, instrument in enumerate(instruments):
        raw[4867 + 42 * number:4867 + 42 * number + 42] = bytes(instrument)
    for number, (lines, cells) in patterns.items():
        raw[15577 + number] = lines & 255
        for (voice, line), (note, *rest) in cells.items():
            first = 15833 + 16896 * number + 2816 * voice + line
            raw[first] = 0 if note is None else 1 if note < 0 else 255 - 12 - note
            for column, value in enumerate(rest, 1):
                raw[first + 256 * column] = value
    # Сжатие: повторы — «128, на один больше, чем надо добавить», длинные числа — по семь битов, конец отмечен старшим.
    out, at = bytearray(raw[:8]), 8
    while at < len(raw):
        value, count = raw[at], 1
        while at + count < len(raw) and raw[at + count] == value:
            count += 1
        out += bytes((value,)) if value != 128 else b"\x80\x80"
        if value == 128:
            count = 1
        elif count > 1:
            left, number = count, bytearray()
            while left > 127:
                number.append(left & 127)
                left >>= 7
            out += b"\x80" + number + bytes((left | 128,))
        at += count
    return bytes(out)


def voice_of(algorithm: int = 7, feedback: int = 0, total: int = 100, multiple: int = 1, detune: int = 0) -> list:
    """Инструмент: четыре одинаковых оператора. Громкость и скорости записаны наоборот."""
    return [algorithm, feedback] + [multiple, detune & 255, total, 0, 0, 31 - 5, 31 - 2, 15 - 7, 2, 0] * 4


def tfe(seed: int) -> bytes:
    rng, patterns = random.Random(seed), {}
    numbers = rng.sample(range(256), 3)
    for number in numbers:
        lines, cells = rng.choice((8, 16, 20)), {}
        for voice in range(6):
            for line in range(lines):
                if rng.random() < .3:
                    commands = [value for _ in range(4) for value in ((rng.randrange(16), rng.randrange(256)) if rng.random() < .3 else (0, 0))]
                    commands = [0 if place % 2 == 0 and value == 15 else value for place, value in enumerate(commands)]
                    cells[voice, line] = (rng.choice((None, -1, rng.randrange(96), rng.randrange(20, 70))), rng.randrange(32), rng.randrange(5), *commands)
        patterns[number] = (lines, cells)
    instruments = [[rng.randrange(8), rng.randrange(8)] + [value for _ in range(4) for value in (rng.randrange(16), rng.choice((0, 1, 3, 253, 255)), rng.randrange(60, 128), rng.randrange(4),
                    *(rng.randrange(32) for _ in range(3)), rng.randrange(16), rng.randrange(16), 0)] for _ in range(4)]
    return tfe_of([rng.choice(numbers) for _ in range(4)], patterns, instruments, (rng.randint(1, 6), rng.randint(1, 6), rng.randrange(4)), rng.randrange(4), "Проверка", "Сочинитель")


# ---- сундук ----

def chest(title: str, author: str, *tracks: tuple) -> bytes:
    """MTC. Дорожка — имя файла и его байты."""
    def block(name: bytes, data: bytes) -> bytes:
        return name + struct.pack(">I", len(data)) + data + bytes(len(data) & 1)

    inside = block(b"NAME", title.encode("cp866")) + block(b"AUTH", author.encode("cp866"))
    inside += b"".join(block(b"TRCK", block(b"DATA", data) + block(b"PROP", b"Filename=" + name.encode())) for name, data in tracks)
    return block(b"MTC1", inside)


def both(seed: int) -> bytes:
    """AY и FM сразу: на карте TurboSound FM у каждой YM2203 есть и свой AY."""
    return chest(f"Проверка {seed}", "Сочинитель", ("a.pt3", pt3(seed)), ("b.pt3", pt3(seed + 100)), ("c.tfd", tfd(seed)))


MAKERS = {"pt3": pt3, "pt2": pt2, "stc": stc, "psg": psg, "tfd": tfd, "tfc": tfc, "ts": lambda seed: pair(pt3(seed), pt3(seed + 50)), "six": lambda seed: pt3(seed, six=True), "mtc": both,
          "vtx": vtx, "fxm": fxm, "fls": fls, "ay": zxay, "tfe": tfe}
