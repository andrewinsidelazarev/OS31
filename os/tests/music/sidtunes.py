"""Сочинитель песен Commodore 64: одно и то же число даёт одну и ту же песню — настоящий файл SID с программой для процессора 6510.

  psid — один, два или три голосистых SID: подпрограмма много раз в секунду пишет в их регистры случайное, но похожее на музыку;
  rsid — то же, но программа сама завела таймер и прерывание, а половина песен ещё и играет запись, меняя громкость тысячи раз в секунду;
  cpu  — случайные команды процессора, все, какие бывают, и недокументированные тоже: что вышло, слышно в высоте голосов.
"""
import random
import struct

LOAD, TABLE = 0x1000, 0x2000
SID, SECOND, THIRD = 0xD400, 0xD420, 0xD440


def word(value: int) -> bytes:
    return struct.pack("<H", value)


def store(address: int, value: int) -> bytes:
    """LDA #value, STA address"""
    return bytes([0xA9, value & 0xFF, 0x8D]) + word(address)


def header(real: bool, start: int, play: int, songs: int = 1, first: int = 1, timers: int = 0, models: int = 0x10, more: tuple = (), american: bool = False,
           title: str = "", author: str = "", released: str = "", load: int = 0, flags: int = 0) -> bytes:
    """Заголовок файла. `models` — биты моделей микросхем, `more` — адреса второй и третьей, как их пишут в файл."""
    text = b"".join(name.encode("latin-1")[:32].ljust(32, b"\0") for name in (title, author, released))
    second, third = (*more, 0, 0)[:2]
    flags |= (8 if american else 4) | models
    head = (b"RSID" if real else b"PSID") + struct.pack(">7HI", 3 + bool(third), 0x7C, load, start, play, songs, first, timers)
    return head + text + struct.pack(">HBBBB", flags, 0, 0, second, third)


def frames(rng: random.Random, count: int, chips: list) -> bytes:
    """Таблица песни: сколько записей в этом вызове, потом сами записи — адрес и число. Ноль записей — песня сначала."""
    out = b""
    waves = (0x11, 0x21, 0x41, 0x81, 0x41, 0x21, 0x51, 0x61, 0x31, 0x71, 0x15, 0x13, 0x43, 0x45, 0x23, 0x17, 0x57, 0x08, 0x09, 0x49, 0x91, 0x01)
    for frame in range(count):
        writes = []
        for base in chips:
            if frame == 0 or rng.random() < .06:
                writes += [(base + 21, rng.randrange(8)), (base + 22, rng.randrange(256)), (base + 23, rng.choice((0, 1, 2, 4, 7, 3, 5)) | rng.randrange(16) << 4)]
                writes += [(base + 24, rng.choice((0x0F, 0x1F, 0x2F, 0x4F, 0x5F, 0x3F, 0x7F, 0x9F, 0x18, 0x6C)))]
            elif rng.random() < .3:
                writes += [(base + 22, rng.randrange(256))]
            for voice in range(3):
                at = base + 7 * voice
                if frame == 0 or rng.random() < .12:                                      # новая нота
                    pitch = int(rng.choice((55, 110, 146.8, 220, 329.6, 440, 987, 2637)) * rng.uniform(.98, 1.02) * 17.03)
                    writes += [(at + 5, rng.randrange(256)), (at + 6, rng.randrange(256)), (at, pitch & 255), (at + 1, pitch >> 8)]
                    writes += [(at + 4, rng.choice(waves))]
                elif rng.random() < .1:
                    writes += [(at + 4, rng.choice(waves) & 0xFE)]                        # отпустить
                elif rng.random() < .3:
                    writes += [(at + 2, rng.randrange(256)), (at + 3, rng.randrange(16))]
        writes = writes[:80]
        out += bytes([len(writes)]) + b"".join(word(address) + bytes([value]) for address, value in writes)
    return out + b"\0"


def player(at: int) -> bytes:
    """Подпрограмма, которую зовут много раз в секунду: переписать очередную порцию таблицы в регистры. Место в таблице — в ячейках $FB–$FC."""
    head = bytes([0xA0, 0, 0xB1, 0xFB, 0xD0, 10]) + bytes([0xA9, TABLE & 255, 0x85, 0xFB, 0xA9, TABLE >> 8, 0x85, 0xFC, 0xB1, 0xFB]) + bytes([0xAA, 0xC8])
    loop = at + len(head)
    put = loop + 15                                                                       # STA, у которой адрес вписан из таблицы
    body = bytes([0xB1, 0xFB, 0x8D]) + word(put + 1) + bytes([0xC8, 0xB1, 0xFB, 0x8D]) + word(put + 2) + bytes([0xC8, 0xB1, 0xFB, 0xC8]) + bytes([0x8D, 0, 0xD4, 0xCA])
    assert len(body) == 19 and body[15] == 0x8D
    body += bytes([0xD0, -(len(body) + 2) & 0xFF])
    return head + body + bytes([0x98, 0x18, 0x65, 0xFB, 0x85, 0xFB, 0x90, 2, 0xE6, 0xFC, 0x60])


def program(code: bytes, table: bytes) -> bytes:
    assert len(code) <= TABLE - LOAD
    return word(LOAD) + code.ljust(TABLE - LOAD, b"\xEA") + table


def psid(seed: int) -> bytes:
    rng = random.Random(seed)
    chips = [SID, SECOND, THIRD][:1 + seed % 3]
    timed = seed % 4 == 1
    init = store(0xFB, TABLE & 255) + store(0xFC, TABLE >> 8)
    if timed:
        period = rng.randrange(0x1800, 0x5000)
        init += store(0xDC04, period & 255) + store(0xDC05, period >> 8)
    init += b"\x60"
    play = LOAD + len(init)
    models = rng.choice((0x10, 0x20)) | rng.choice((0, 0x40, 0x80)) | rng.choice((0, 0x100, 0x200))
    head = header(False, LOAD, play, timers=timed, models=models, more=tuple(chip >> 4 & 0xFF for chip in chips[1:]), american=seed % 5 == 3,
                  title=f"Song {seed}", author="OS31", released="2026 Tests")
    return head + program(init + player(play), frames(rng, rng.randrange(60, 160), chips))


def rsid(seed: int) -> bytes:
    """Прерывание от таймера CIA 1 зовёт песню; у нечётных таймер CIA 2 ещё и пишет в громкость запись: четыре бита на отсчёт."""
    rng = random.Random(1000 + seed)
    digi = seed % 2 == 1
    size = 5 * (8 + 9 * digi) + 3 + 2 * digi
    routine = LOAD + size
    song = player(routine)
    handler = routine + len(song)
    irq = b"\x20" + word(routine) + b"\xAD\x0D\xDC" + b"\x4C\x81\xEA"                     # вызвать песню, принять прерывание, уйти в ПЗУ
    nmi = handler + len(irq)
    record = nmi + 24
    # Запомнить A и X, взять число записи, сыграть его, шагнуть, принять прерывание.
    sample = bytes([0x48, 0x8A, 0x48, 0xA6, 0xFD, 0xBD]) + word(record) + bytes([0x8D, 0x18, 0xD4, 0xE6, 0xFD, 0xAD, 0x0D, 0xDD, 0x68, 0xAA, 0x68, 0x40])
    period = rng.randrange(0x2000, 0x5000)
    init = b"\x78" + b"".join(store(*pair) for pair in ((0xFB, TABLE & 255), (0xFC, TABLE >> 8), (0x314, handler & 255), (0x315, handler >> 8),
                                                         (0xDC04, period & 255), (0xDC05, period >> 8), (0xDC0D, 0x81), (0xDC0E, 0x11)))
    if digi:
        speed = rng.randrange(120, 400)
        init += b"".join(store(*pair) for pair in ((0xFD, 0), (0x318, nmi & 255), (0x319, nmi >> 8), (0xDD04, speed & 255), (0xDD05, speed >> 8),
                                                    (0xDD0D, 0x7F), (0xDD0D, 0x81), (0xDD0E, 0x11), (0xD020, 0)))
    init += b"\x58\x60"
    code = init.ljust(size, b"\xEA") + song + irq + sample.ljust(24, b"\xEA") + bytes(rng.randrange(16) | 0x10 for _ in range(256))
    head = header(True, LOAD, 0, models=rng.choice((0x10, 0x20)), title=f"Real {seed}")
    return head + program(code, frames(rng, rng.randrange(60, 160), [SID]))


# Команды и сколько байтов у каждой: 1 — без числа, 2 — число или ячейка нулевой страницы, 3 — полный адрес.
ONE = (0xAA, 0x8A, 0xA8, 0x98, 0xE8, 0xCA, 0xC8, 0x88, 0x0A, 0x4A, 0x2A, 0x6A, 0x18, 0x38, 0xB8, 0xEA, 0x1A, 0x3A, 0x5A, 0x7A, 0xDA, 0xFA)
NUMBER = (0xA9, 0xA2, 0xA0, 0x69, 0xE9, 0xEB, 0x29, 0x09, 0x49, 0xC9, 0xE0, 0xC0, 0x0B, 0x2B, 0x4B, 0x6B, 0xCB, 0x80, 0x82)
CELL = (0xA5, 0xA6, 0xA4, 0x85, 0x86, 0x84, 0x65, 0xE5, 0x25, 0x05, 0x45, 0xC5, 0xE4, 0xC4, 0x24, 0xE6, 0xC6, 0x06, 0x46, 0x26, 0x66, 0xA7, 0x87, 0x07, 0x27, 0x47, 0x67, 0xC7, 0xE7,
        0x04, 0xB5, 0xB4, 0xB6, 0x95, 0x94, 0x96, 0x75, 0xF5, 0x35, 0x15, 0x55, 0xD5, 0xF6, 0xD6, 0x16, 0x56, 0x36, 0x76, 0xB7, 0x97, 0x17, 0x37, 0x57, 0x77, 0xD7, 0xF7, 0x14)
POINTER = (0xA1, 0x81, 0x61, 0xE1, 0x21, 0x01, 0x41, 0xC1, 0xA3, 0x83, 0x03, 0x23, 0x43, 0x63, 0xC3, 0xE3, 0xB1, 0x91, 0x71, 0xF1, 0x31, 0x11, 0x51, 0xD1, 0xB3, 0x13, 0x33, 0x53, 0x73, 0xD3, 0xF3)
FULL = (0xAD, 0xAE, 0xAC, 0x8D, 0x8E, 0x8C, 0x6D, 0xED, 0x2D, 0x0D, 0x4D, 0xCD, 0xEC, 0xCC, 0x2C, 0xEE, 0xCE, 0x0E, 0x4E, 0x2E, 0x6E, 0xAF, 0x8F, 0x0F, 0x2F, 0x4F, 0x6F, 0xCF, 0xEF, 0x0C,
        0xBD, 0xBC, 0x9D, 0x7D, 0xFD, 0x3D, 0x1D, 0x5D, 0xDD, 0xFE, 0xDE, 0x1E, 0x5E, 0x3E, 0x7E, 0x1C, 0x1F, 0x3F, 0x5F, 0x7F, 0xDF, 0xFF,
        0xB9, 0xBE, 0x99, 0x79, 0xF9, 0x39, 0x19, 0x59, 0xD9, 0xBF, 0x1B, 0x3B, 0x5B, 0x7B, 0xDB, 0xFB)
JUMPS = (0x10, 0x30, 0x50, 0x70, 0x90, 0xB0, 0xD0, 0xF0)


def cpu(seed: int) -> bytes:
    """Ячейки $10–$8F и страницы с $3000 — для чисел; указатели в них смотрят туда же, поэтому программа себя не портит."""
    rng = random.Random(2000 + seed)
    init = b"".join(store(SID + register, value) for register, value in ((24, 15), (5, 0), (6, 0xF0), (4, 0x21), (12, 0), (13, 0xF0), (11, 0x11), (19, 0), (20, 0xF0), (18, 0x41), (17, 8)))
    init += b"\x60"
    work = b""
    while len(work) < 900:
        kind = rng.random()
        if kind < .22:
            work += bytes([rng.choice(ONE)])
        elif kind < .4:
            work += bytes([rng.choice(NUMBER), rng.randrange(256)])
        elif kind < .6:
            code = rng.choice(CELL)
            # Со сдвигом на X или Y ячейка может оказаться любой: сначала ставим их сами.
            work += (bytes([0xA2, rng.randrange(0x30), 0xA0, rng.randrange(0x30)]) if code & 0x10 else b"") + bytes([code, rng.randrange(0x10, 0x60)])
        elif kind < .75:
            code, cell = rng.choice(POINTER), rng.randrange(0x90, 0xF0, 2)
            work += store(cell, rng.randrange(256)) + store(cell + 1, rng.randrange(0x30, 0x3E))
            work += bytes([code, cell]) if code & 0x10 else bytes([0xA2, 4, code, cell - 4])
        elif kind < .92:
            work += bytes([rng.choice(FULL)]) + word(rng.randrange(0x3000, 0x3E00))
        else:
            work += bytes([rng.choice(JUMPS), 2, 0x49, rng.randrange(256)])
        if rng.random() < .04:
            work += b"\x08\x68\x29\xCF\x45\x10\x85\x10"                                   # признаки — тоже ответ: копим их в ячейке
    # Что вышло — в высоту и ширину волн.
    work += bytes([0x8D]) + word(SID) + bytes([0x8E]) + word(SID + 7) + bytes([0x8C]) + word(SID + 16)
    for cell, register in ((0x10, 1), (0x24, 8), (0x37, 15), (0x51, 14), (0x66, 22)):
        work += bytes([0xA5, cell, 0x8D]) + word(SID + register)
    work += b"\x60"
    play = LOAD + len(init)
    return header(False, LOAD, play, title=f"Processor {seed}") + program(init + work, b"")


MAKERS = {"psid": psid, "rsid": rsid, "cpu": cpu}
