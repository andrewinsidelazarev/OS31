"""Сочинитель песен MIDI и банка инструментов SoundFont: одно и то же число даёт одно и то же.

Банк маленький, но пёстрый: короткие и длинные петли, петля до отпускания, записи без петли, стерео из двух записей, слои по силе удара, фильтр с
огибающей, вибрато, свои правила, ударные с общим классом. Песни нарочно пользуются всем: педали, колесо, ручки, особые сообщения GM, GS и XG.
"""
import random
import struct

import numpy as np

# Номера настроек SoundFont, которыми пользуется банк.
GEN = {name: number for number, name in (
    (5, "wobble_pitch"), (6, "vibrato_pitch"), (7, "sweep_pitch"), (8, "cut"), (9, "resonance"), (10, "wobble_cut"), (11, "sweep_cut"), (13, "wobble_gain"), (15, "chorus"),
    (16, "reverb"), (17, "pan"), (21, "wobble_wait"), (22, "wobble_rate"), (23, "vibrato_wait"), (24, "vibrato_rate"), (25, "sweep_wait"), (26, "sweep_attack"),
    (27, "sweep_hold"), (28, "sweep_decay"), (29, "sweep_steady"), (30, "sweep_release"), (31, "sweep_hold_key"), (32, "sweep_decay_key"), (33, "wait"), (34, "attack"),
    (35, "hold"), (36, "decay"), (37, "steady"), (38, "release"), (39, "hold_key"), (40, "decay_key"), (41, "instrument"), (43, "keys"), (44, "forces"), (46, "fixed_key"),
    (47, "fixed_force"), (48, "quieter"), (51, "semitones"), (52, "cents"), (53, "sample"), (54, "loop"), (56, "scale"), (57, "class_"), (58, "root"))}
LAST = ("instrument", "sample")                                                         # эти настройки в зоне стоят последними


def pair(low: int, high: int) -> int:
    return low | high << 8


class Bank:
    """Собрать файл .sf2."""

    def __init__(self, name: str = "Test bank") -> None:
        self.name, self.data, self.heads, self.instruments, self.presets = name, bytearray(), [], [], []

    def sample(self, wave: np.ndarray, rate: int = 44100, root: int = 60, cents: int = 0, loop: tuple = (0, 0)) -> int:
        """Запись: числа от −1 до 1. Ответ — её номер."""
        start = len(self.data) // 2
        self.data += np.round(np.clip(wave, -1, 1) * 32767).astype("<i2").tobytes() + bytes(92)
        self.heads.append(struct.pack("<20sIIIIIBbHH", b"s%d" % len(self.heads), start, start + len(wave), start + loop[0], start + loop[1], rate, root, cents, 0, 1))
        return len(self.heads) - 1

    def instrument(self, *zones: dict) -> int:
        self.instruments.append(zones)
        return len(self.instruments) - 1

    def preset(self, bank: int, program: int, *zones: dict) -> None:
        self.presets.append((bank, program, zones))

    def done(self) -> bytes:
        def chunk(name: bytes, body: bytes) -> bytes:
            return name + struct.pack("<I", len(body)) + body + bytes(len(body) & 1)

        def tables(lists) -> tuple[bytes, bytes, bytes, list]:
            """Зоны всех наборов или инструментов подряд: где чьи настройки и правила."""
            bags, gens, mods, first = [], [], [], []
            for zones in lists:
                first.append(len(bags))
                for zone in zones:
                    bags.append((len(gens), len(mods)))
                    mods += zone.get("rules", ())
                    items = [(name, value) for name, value in zone.items() if name != "rules"]
                    for name, value in sorted(items, key=lambda item: (item[0] in LAST, item[0] not in ("keys", "forces"), item[0] == "forces")):
                        gens.append(struct.pack("<HH", GEN[name], (pair(*value) if isinstance(value, tuple) else value) & 0xFFFF))
            first.append(len(bags))
            bags.append((len(gens), len(mods)))
            return b"".join(struct.pack("<HH", *bag) for bag in bags), b"".join(gens) + bytes(4), b"".join(struct.pack("<HHhHH", *mod) for mod in mods) + bytes(10), first

        pbag, pgen, pmod, pfirst = tables(zones for _, _, zones in self.presets)
        ibag, igen, imod, ifirst = tables(self.instruments)
        phdr = b"".join(struct.pack("<20sHHHIII", b"p%d" % number, program, bank, pfirst[number], 0, 0, 0) for number, (bank, program, _) in enumerate(self.presets))
        phdr += struct.pack("<20sHHHIII", b"EOP", 0, 0, pfirst[-1], 0, 0, 0)
        inst = b"".join(struct.pack("<20sH", b"i%d" % number, ifirst[number]) for number in range(len(self.instruments))) + struct.pack("<20sH", b"EOI", ifirst[-1])
        shdr = b"".join(self.heads) + struct.pack("<20sIIIIIBbHH", b"EOS", *[0] * 9)
        lists = (chunk(b"LIST", b"INFO" + chunk(b"ifil", struct.pack("<HH", 2, 4)) + chunk(b"INAM", self.name.encode() + b"\0")),
                 chunk(b"LIST", b"sdta" + chunk(b"smpl", bytes(self.data))),
                 chunk(b"LIST", b"pdta" + b"".join(chunk(name, body) for name, body in ((b"phdr", phdr), (b"pbag", pbag), (b"pmod", pmod), (b"pgen", pgen), (b"inst", inst),
                                                                                         (b"ibag", ibag), (b"imod", imod), (b"igen", igen), (b"shdr", shdr)))))
        return chunk(b"RIFF", b"sfbk" + b"".join(lists))


def wave(size: int, *parts: tuple) -> np.ndarray:
    """Одна волна: части — (номер гармоники, громкость)."""
    turn = 2 * np.pi * np.arange(size) / size
    return sum(level * np.sin(number * turn) for number, level in parts)


def sines(name: str = "Sines") -> bytes:
    """Самый простой банк: любая программа — чистый тон, который звучит, пока держат клавишу. Нота 69 — 441 Гц: сто отсчётов на волну."""
    bank = Bank(name)
    tone = bank.sample(np.tile(wave(100, (1, .5)), 20), root=69, loop=(1000, 1100))
    bank.preset(0, 0, {"instrument": bank.instrument({"loop": 1, "sample": tone})})
    bank.preset(128, 0, {"instrument": bank.instrument({"loop": 1, "sample": tone})})
    return bank.done()


def rich() -> bytes:
    """Пёстрый банк для отпечатков."""
    rng, bank = np.random.default_rng(31), Bank("Rich bank")
    saw = wave(168, *((n, .5 / n) for n in range(1, 40)))
    short = bank.sample(np.concatenate([np.tile(saw, 6), saw[:20]]), root=60, cents=7, loop=(336, 504))
    tiny = bank.sample(np.tile(wave(25, (1, .4), (2, .2), (5, .1)), 30), rate=22050, root=69, loop=(500, 525))   # петля короче, чем нужно быстрому чтению
    time = np.arange(20000) / 44100
    long = bank.sample(.5 * np.sin(2 * np.pi * 261.6 * time) * (1 + .3 * np.sin(2 * np.pi * 3 * time)), root=60, loop=(3001, 18000))
    left = bank.sample(.4 * np.sin(2 * np.pi * 220 * time[:9000]) * np.exp(-6 * time[:9000]), root=57)
    right = bank.sample(.4 * np.sin(2 * np.pi * 221 * time[:9000] + .6) * np.exp(-6 * time[:9000]), root=57)
    noise = bank.sample(rng.uniform(-.5, .5, 7000) * np.exp(-np.arange(7000) / 1500), rate=32000, root=38)
    kick = bank.sample(.8 * np.sin(2 * np.pi * (90 * time[:6000] - 120 * time[:6000] ** 2)) * np.exp(-14 * time[:6000]), root=36)
    soft = {"attack": -4000, "release": -1500, "hold": -7000, "decay": 1200, "steady": 120, "reverb": 150, "chorus": 80}
    lead = bank.instrument({"release": -2400, "reverb": 60}, {"loop": 1, "keys": (0, 71), "cut": 6500, "resonance": 90, "sweep_cut": 4200, "sweep_attack": -5000, "sweep_decay": -500,
                                                              "sweep_steady": 700, "sweep_release": -1200, "sample": short},
                           {"loop": 1, "keys": (72, 127), "cut": 9000, "wobble_cut": 900, "wobble_rate": -200, "wobble_wait": -3000, "vibrato_pitch": 18, "vibrato_rate": -350,
                            "vibrato_wait": -1200, "sample": tiny, "cents": -12})
    pad = bank.instrument({**soft, "loop": 1, "pan": -220, "cents": 5, "sample": long}, {**soft, "loop": 1, "pan": 220, "cents": -6, "wobble_gain": 40, "wobble_rate": -900, "sample": long})
    piano = bank.instrument({"loop": 0, "forces": (0, 79), "pan": -500, "cut": 8200, "release": -1000, "sample": left}, {"loop": 0, "forces": (0, 79), "pan": 500, "cut": 8200, "release": -1000, "sample": right},
                            {"loop": 0, "forces": (80, 127), "pan": -300, "release": -1000, "quieter": 30, "sample": left}, {"loop": 0, "forces": (80, 127), "pan": 300, "release": -1000, "quieter": 30, "sample": right})
    # Петля до отпускания; своё правило: колесо модуляции открывает фильтр, давление — громче; высота меняется вдвое медленнее клавиш.
    organ = bank.instrument({"loop": 3, "release": 0, "cut": 7000, "sample": long, "hold_key": 30, "decay_key": 40, "decay": -1000, "steady": 60,
                             "rules": ((0x0081, GEN["cut"], 3000, 0, 0), (0x000D, GEN["quieter"], -200, 0, 0), (0x0502, GEN["quieter"], 400, 0, 0))},
                            {"loop": 1, "keys": (60, 127), "scale": 50, "quieter": 100, "sweep_pitch": -700, "sweep_decay": -3500, "sweep_steady": 1000, "sample": short})
    drums = bank.instrument({"loop": 0, "keys": (35, 36), "root": 36, "sample": kick}, {"loop": 0, "keys": (38, 40), "root": 38, "release": 0, "reverb": 100, "sample": noise},
                            {"loop": 0, "keys": (42, 42), "root": 26, "class_": 1, "decay": -5000, "steady": 1000, "pan": 200, "sample": noise},
                            {"loop": 0, "keys": (46, 46), "root": 28, "class_": 1, "decay": -500, "steady": 1000, "pan": 200, "sample": noise},
                            {"loop": 0, "keys": (47, 90), "fixed_key": 60, "root": 50, "fixed_force": 90, "sample": kick})
    for program, zones in enumerate((({"instrument": piano},), ({"instrument": lead},), ({"instrument": pad},), ({"instrument": organ},),
                                     ({"quieter": 20}, {"instrument": lead, "semitones": -12, "cut": -500}, {"instrument": pad, "keys": (48, 127), "quieter": 60, "attack": 1200}))):
        bank.preset(0, program, *zones)
    bank.preset(8, 1, {"instrument": pad, "semitones": 12})                                # другой инструмент на том же номере
    bank.preset(128, 0, {"instrument": drums})
    bank.preset(128, 8, {"instrument": drums, "semitones": -3})
    return bank.done()


class Track:
    """Дорожка: события с их временем, в долях четверти."""

    def __init__(self) -> None:
        self.items: list = []

    def add(self, at: int, *data: int) -> None:
        self.items.append((at, len(self.items), bytes(data)))

    def note(self, at: int, long: int, key: int, force: int = 100, channel: int = 0) -> None:
        self.add(at, 0x90 | channel, key, force)
        self.add(at + long, 0x80 | channel, key, 64)

    def turn(self, at: int, *pairs: tuple, channel: int = 0) -> None:
        """Повернуть ручки: пары (номер, значение)."""
        for number, value in pairs:
            self.add(at, 0xB0 | channel, number, value)

    def bend(self, at: int, value: int, channel: int = 0) -> None:
        self.add(at, 0xE0 | channel, value & 127, value >> 7)

    def special(self, at: int, *data: int) -> None:
        """Особое сообщение: байты между F0 и F7."""
        self.add(at, 0xF0, *length(len(data) + 1), *data, 0xF7)

    def roland(self, at: int, page: int, address: int, *values: int) -> None:
        body = (0x40, page, address, *values)
        self.special(at, 0x41, 0x10, 0x42, 0x12, *body, -sum(body) & 127)

    def yamaha(self, at: int, high: int, middle: int, low: int, *values: int) -> None:
        self.special(at, 0x43, 0x10, 0x4C, high, middle, low, *values)

    def meta(self, at: int, kind: int, data: bytes) -> None:
        self.add(at, 0xFF, kind, *length(len(data)), *data)

    def tempo(self, at: int, beats: float) -> None:
        self.meta(at, 0x51, round(60_000_000 / beats).to_bytes(3, "big"))

    def done(self, end: int = 0) -> bytes:
        out, now, last = bytearray(), 0, None
        for at, _, data in sorted(self.items, key=lambda item: item[:2]):
            out += length(at - now)
            # Повтор первого байта пропускают: так устроены почти все настоящие файлы.
            out += data[1:] if data[0] < 0xF0 and data[0] == last else data
            last, now = data[0] if data[0] < 0xF0 else None, at
        out += length(max(end - now, 0)) + b"\xFF\x2F\0"
        return b"MTrk" + struct.pack(">I", len(out)) + bytes(out)


def length(value: int) -> bytes:
    out = [value & 127]
    while value := value >> 7:
        out.append(value & 127 | 128)
    return bytes(out[::-1])


def song(*tracks: Track, kind: int = 1, beat: int = 480, end: int = 0) -> bytes:
    return b"MThd" + struct.pack(">IHHH", 6, kind, len(tracks), beat) + b"".join(track.done(end) for track in tracks)


BEATS = 480


def melody(rng: random.Random, track: Track, channel: int, until: int, program: int) -> None:
    """Партия: аккорды и мелодия с паузами."""
    track.add(0, 0xC0 | channel, program)
    at, key = rng.randrange(0, 960, 60), rng.randrange(45, 80)
    while at < until:
        long = rng.choice((60, 120, 240, 480, 960, 1900))
        key = min(100, max(30, key + rng.randrange(-7, 8)))
        for step in rng.choice(((0,), (0,), (0, 4, 7), (0, 12), (0, 3, 7, 10))):
            track.note(at, max(10, long - rng.choice((0, 5, 40))), key + step, rng.randrange(40, 128), channel)
        at += rng.choice((long, long, long // 2, long + 240))


def beats(rng: random.Random, track: Track, until: int, channel: int = 9) -> None:
    track.add(0, 0xC0 | channel, rng.choice((0, 0, 8, 25)))
    for at in range(0, until, 240):
        for key, often in ((36, .5), (38, .25), (42, .8), (46, .15), (50, .1)):
            if rng.random() < often:
                track.note(at + rng.randrange(0, 6), 60, key, rng.randrange(60, 128), channel)


def tune(seed: int) -> bytes:
    """Просто песня: мелодия, аккорды, ударные, смена темпа."""
    rng = random.Random(f"tune {seed}")
    head, until = Track(), 480 * 16
    for at in range(0, until, 480 * 4):
        head.tempo(at, rng.uniform(80, 180))
    tracks = [Track() for _ in range(3)]
    for number, track in enumerate(tracks):
        melody(rng, track, number, until, rng.randrange(6))
        track.turn(0, (7, rng.randrange(60, 128)), (10, rng.randrange(0, 128)), (91, rng.randrange(0, 128)), (93, rng.randrange(0, 128)), channel=number)
    drum = Track()
    beats(rng, drum, until)
    return song(head, *tracks, drum, beat=BEATS)


def handles(seed: int) -> bytes:
    """Педали, колесо, скольжение, давление, параметры — всё, чем музыкант меняет звук на ходу."""
    rng = random.Random(f"handles {seed}")
    until, tracks = 480 * 16, []
    for channel in range(3):
        track = Track()
        melody(rng, track, channel, until, rng.randrange(5))
        track.turn(0, (101, 0), (100, 0), (6, rng.randrange(1, 13)), (38, rng.randrange(0, 100)), channel=channel)
        for at in range(100, until, 97):
            what = rng.randrange(12)
            if what < 3:
                track.bend(at, rng.randrange(16384), channel)
            elif what < 8:
                track.turn(at, (rng.choice((1, 7, 10, 11, 64, 64, 66, 67, 71, 72, 73, 74, 75, 91, 93, 65, 5, 84, 32, 0)), rng.randrange(128)), channel=channel)
            elif what == 8:
                track.add(at, 0xD0 | channel, rng.randrange(128))
            elif what == 9:
                track.add(at, 0xA0 | channel, rng.randrange(40, 90), rng.randrange(128))
            elif what == 10:
                number = rng.choice(((101, 0, 100, 1), (101, 0, 100, 2), (101, 0, 100, 5), (99, 1, 98, 0x20), (99, 1, 98, 0x21), (99, 1, 98, 0x66), (99, 1, 98, 8)))
                track.turn(at, number[:2], number[2:], (6, rng.randrange(50, 78)), (101, 127), (100, 127), channel=channel)
            else:
                track.turn(at, (rng.choice((120, 121, 123, 126, 127)), 0), channel=channel)
        tracks.append(track)
    return song(*tracks, beat=BEATS)


def system(seed: int) -> bytes:
    """Особые сообщения: сбросы, общая громкость и настройка, ударные партии, эффекты Roland и Yamaha."""
    rng = random.Random(f"system {seed}")
    until, head = 480 * 16, Track()
    head.tempo(0, 120)
    kind = seed % 4
    if kind == 0:
        head.special(0, 0x7E, 0x7F, 9, 1)
    elif kind == 1:
        head.roland(0, 0, 0x7F, 0)
        head.roland(20, 1, 0x30, rng.randrange(8))
        head.roland(30, 1, 0x33, rng.randrange(128), rng.randrange(30, 100))
        head.roland(40, 1, 0x38, rng.randrange(6))
        head.roland(50, 1, 0x3D, rng.randrange(1, 12), rng.randrange(4, 40))
        head.roland(60, 0x1B, 0x15, 1)
    elif kind == 2:
        head.special(0, 0x7E, 0x7F, 9, 1)
        head.yamaha(10, 0, 0, 0x7E, 0)
        head.yamaha(20, 2, 1, 0, *rng.choice(((1, 0), (2, 1), (3, 1), (4, 0), (0x10, 0))))
        head.yamaha(30, 2, 1, 2, rng.randrange(60))
        head.yamaha(40, 2, 1, 0x20, *rng.choice(((0x41, 0), (0x42, 8), (0x43, 0), (0x44, 0), (0, 0))))
        head.yamaha(50, 2, 1, 0x40, 5, 0)
        head.yamaha(60, 2, 1, 0x5A, 1)
        head.yamaha(70, 8, 10, 7, 2)
    else:
        head.special(0, 0x7E, 0x7F, 9, 3)
    head.special(rng.randrange(480, until), 0x7F, 0x7F, 4, 1, 0, rng.randrange(40, 128))
    head.special(rng.randrange(480, until), 0x7F, 0x7F, 4, 3, 0, rng.randrange(40, 90))
    tracks = [Track() for _ in range(3)]
    for number, track in enumerate(tracks):
        melody(rng, track, number, until, rng.randrange(5))
        track.turn(100, (91, rng.randrange(128)), (93, rng.randrange(128)), (94, rng.randrange(128)), channel=number)
    drum, second = Track(), Track()
    beats(rng, drum, until)
    beats(rng, second, until, 10)
    return song(head, *tracks, drum, second, beat=BEATS)


MAKERS = {"tune": tune, "handles": handles, "system": system}
