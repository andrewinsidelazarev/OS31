"""Стенд музыки: настоящая служба formats и настоящие модули форматов звука, собранные для ПК. Эталон — ffmpeg.

Файлы для проверок не лежат в репозитории: их делает ffmpeg из звука, который здесь же и сочинён. Сделанное хранится в кэше.
"""
import hashlib
import json
import os
import struct
import sys
import unittest
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "host")]

import formatbench                                                                      # noqa: E402
import host                                                                             # noqa: E402
import numpy as np                                                                      # noqa: E402
from ffmpeg import ffmpeg                                                               # noqa: E402, F401 — отсюда его берут проверки форматов
from fakes import Files                                                                 # noqa: E402
from host import ABI, Client, Module, OsError                                           # noqa: E402

CACHE = Path(os.environ.get("OS_BENCH_MEDIA", r"E:\zx\cache\tmp\s31os\music_media"))
ABOUT = struct.Struct("<8I5H3B3x16s32s32s128s128s128s8s")                               # struct music_about
LEVELS = struct.Struct("<IB3x32s")                                                      # struct music_levels
S16, S32, F32, MONO = (ABI[f"AUDIO_{name}"] for name in ("S16", "S32", "F32", "MONO"))


def sound(seconds: float, rate: int, channels: int = 2) -> np.ndarray:
    """Звук со всем, на чём ошибаются разборщики: скользящий тон, аккорд, шум, щелчки, тишина. Числа от -1 до 1, строка — кадр."""
    time = np.arange(int(seconds * rate)) / rate
    noise = np.random.default_rng(31)
    sweep = np.sin(2 * np.pi * (60 * time + (rate * 0.2 / seconds) * time * time / 2))
    chord = sum(np.sin(2 * np.pi * f * time) for f in (220, 277.2, 329.6)) / 3
    clicks = (np.arange(len(time)) % (rate // 5) < 40) * noise.uniform(-1, 1, len(time))
    loud = 0.5 + 0.5 * np.sin(2 * np.pi * 0.7 * time)
    left = 0.35 * sweep * loud + 0.25 * chord + 0.25 * clicks + 0.03 * noise.normal(0, 1, len(time)) * (1 - loud)
    right = 0.3 * chord * loud + 0.3 * np.roll(clicks, 999) + 0.2 * sweep
    quiet = slice(int(len(time) * 0.45), int(len(time) * 0.5))
    all_ = np.stack([left, right, 0.5 * left, 0.1 * right, 0.4 * right, 0.4 * left][:channels] if channels > 1 else [left], axis=1)
    all_[quiet] = 0
    return np.clip(all_, -0.98, 0.98)


def media(name: str, *args, seconds: float = 3, rate: int = 44100, channels: int = 2, after=lambda data: data) -> bytes:
    """Файл, который ffmpeg сделал из `sound` с этими параметрами. `name` — его имя: по расширению ffmpeg узнаёт вид."""
    key = hashlib.sha256(repr((name, args, seconds, rate, channels, 3)).encode()).hexdigest()[:16]
    path = CACHE / f"{key}_{name}"
    if not path.exists():
        CACHE.mkdir(parents=True, exist_ok=True)
        raw = (sound(seconds, rate, channels) * 2147483647).astype("<i4").tobytes()
        draft = CACHE / f"draft{os.getpid()}_{name}"
        ffmpeg("-f", "s32le", "-ar", rate, "-ac", channels, "-i", "-", *args, "-y", draft, data=raw)
        try:
            os.replace(draft, path)
        except PermissionError:                                                         # тот же файл только что сделала и читает соседняя проверка
            draft.unlink()
    return after(path.read_bytes())


def reference(data: bytes, name: str, channels: int, form: str = "f32le", *args) -> np.ndarray:
    """Как этот файл слышит ffmpeg: те же отсчёты, без смены частоты."""
    path = CACHE / f"ref{os.getpid()}_{name}"
    path.write_bytes(data)
    try:
        raw = ffmpeg("-i", path, *args, "-f", form, "-")
    finally:
        path.unlink()
    kind = {"f32le": "<f4", "s16le": "<i2", "s32le": "<i4"}[form]
    return np.frombuffer(raw, kind).reshape(-1, channels)


def word(raw: bytes) -> str:
    return raw.split(b"\0")[0].decode("utf-8")


def error(caught) -> str:
    return host.ERRORS[caught.exception.status]


class About(dict):
    __getattr__ = dict.__getitem__


def about(raw: bytes) -> About:
    names = ("number", "rate", "step", "length", "loop", "bitrate", "picture", "cards", "sample", "flags", "songs", "song", "instruments", "channels", "bits", "voices",
             "format", "name", "chip", "title", "artist", "album", "year")
    return About(zip(names, (word(value) if isinstance(value, bytes) else value for value in ABOUT.unpack(raw))))


class MusicTest(unittest.TestCase):
    MODULES: tuple = ()

    def setUp(self) -> None:
        host.forget()
        self.files = Files(**formatbench.on_disk(*self.MODULES))
        self.formats = Module("formats")
        self.runner = formatbench.Runner(*self.MODULES)
        self.app = Client("program", host.PROGRAM, "files")
        self.music = self.app.open("music")
        self.addCleanup(self.stop)

    def stop(self) -> None:
        self.app.stop()
        self.assertEqual(self.formats.faults(), 0, host.journal())
        self.formats.stop()
        self.assertEqual(self.runner.stop(), 0, host.journal())
        self.files.stop()

    def do(self, name: str, *args, **more):
        return self.app.call(self.music, ABI[f"MUSIC_{name}"], *args, **more)

    def open(self, name: str, data: bytes, mode: str = "PCM", rate: int = 0, cards: int = 0, song: int = 0) -> About:
        self.files.files[f"/evo/{name}"] = data
        ret, raw = self.do("OPEN", ABI[f"MUSIC_{mode}"], rate, cards, song, data=f"/evo/{name}".encode(), room=ABOUT.size, timeout=60000)
        found = about(raw)
        self.assertEqual(ret[0], found.number)
        return found

    def read(self, song: About, most: int = 1 << 30, room: int = 65536) -> bytes:
        """Весь звук до конца песни или пока не наберётся `most` байтов."""
        out = []
        while most > 0:
            ret, raw = self.do("READ", song.number, room=min(room, most), timeout=60000)
            if ret[0] == 0:
                break
            out.append(raw[:ret[0]])
            most -= ret[0]
        return b"".join(out)

    def samples(self, song: About, raw: bytes) -> np.ndarray:
        """Отсчёты числами от -1 до 1, строка — кадр."""
        kind, scale = {S16: ("<i2", 32768), S32: ("<i4", 2147483648), F32: ("<f4", 1)}[song.sample & 0xFF]
        return np.frombuffer(raw, kind).reshape(-1, 1 if song.sample & MONO else 2) / scale

    def close(self, song: About) -> None:
        self.do("CLOSE", song.number)

    def whole(self, name: str, data: bytes) -> tuple[About, np.ndarray]:
        song = self.open(name, data)
        out = self.samples(song, self.read(song))
        self.close(song)
        return song, out

    def refused(self, name: str, data: bytes, **more) -> str:
        with self.assertRaises(OsError) as caught:
            self.open(name, data, **more)
        return error(caught)


def print_of(sound: np.ndarray) -> list:
    """Отпечаток: длина и четыре свёртки звука с шумом. Изменится хоть один отсчёт на 0,001 — изменятся и они."""
    noise = np.random.default_rng(31)
    return [len(sound), *(round(float((sound * noise.uniform(-1, 1, sound.shape)).sum()), 4) for _ in range(4))]


class PrintsTest(MusicTest):
    """Проверка звука по отпечаткам. Правильный звук однажды сверен с эталоном, которого в репозитории нет; здесь лежат его отпечатки — по
    нескольку чисел на песню. Сами песни сочиняет `MAKERS`: одно и то же число даёт одну и ту же песню."""
    PRINTS: Path
    MAKERS: dict
    SEEDS: dict
    SECONDS = 12                                                                         # столько звука от каждой песни идёт в отпечаток
    RATE = 44100

    def prints(self, kind: str) -> dict:
        found = {}
        for seed in self.SEEDS[kind]:
            data = self.MAKERS[kind](seed)
            one = self.open(f"{seed}.{kind}", data, rate=self.RATE)
            sound = self.samples(one, self.read(one, self.SECONDS * self.RATE * 8))
            self.close(one)
            found[str(seed)] = [zlib.crc32(data), one.length, one.songs, *print_of(sound)]
        return found

    def same(self, kind: str) -> None:
        for seed, (was, now) in enumerate(zip(json.loads(self.PRINTS.read_text("utf-8"))[kind].values(), self.prints(kind).values(), strict=True)):
            self.assertEqual(was[0], now[0], f"{kind} {seed}: сочинитель дал другую песню — отпечаток не годится")
            self.assertEqual(was[1:4], now[1:4], (kind, seed))
            self.assertLess(np.abs(np.subtract(was[4:], now[4:])).max(), 2e-3, (kind, seed))


def renew(test: PrintsTest) -> None:
    """Записать новые отпечатки. Звать только после сверки с эталоном."""
    test.setUp()
    rows = {kind: ",\n".join(f'  "{seed}": {json.dumps(row)}' for seed, row in test.prints(kind).items()) for kind in test.SEEDS}
    test.PRINTS.write_text("{\n" + ",\n".join(f' "{kind}": {{\n{text}\n }}' for kind, text in rows.items()) + "\n}\n", "utf-8", newline="\n")
    test.doCleanups()
