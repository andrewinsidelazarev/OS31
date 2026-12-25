"""Кодек SBC: сверка с кодеком из ESP-IDF, качество звука и испорченные данные."""
import ctypes as ct
import hashlib
import math
import os
import random
import struct
import subprocess
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host")]

import host                                                                             # noqa: E402

IDF = Path(r"E:\zx\esp-idf-6.1.1\esp-idf-v6.1.1\components\bt\host\bluedroid\external\sbc")
MONO, DUAL, STEREO, JOINT = range(4)
RATES = (16000, 32000, 44100, 48000)


def ours() -> ct.CDLL:
    """Собрать кодек как обычную библиотеку Windows."""
    source, codec = HERE / "sbc/codec.rs", HERE.parents[1] / "modules/bluetooth/src/sbc.rs"
    name = hashlib.sha256(source.read_bytes() + codec.read_bytes()).hexdigest()[:16]
    file = host.BUILD / f"sbc_{name}.dll"
    with host.only_one(host.BUILD / "sbc.lock"):                                        # промежуточные файлы двух сборок зовутся одинаково
        if file.is_file():
            return bind(file)
        rust, new = Path(r"E:\zx\rust"), file.with_suffix(".new.dll")
        environment = dict(os.environ, RUSTUP_HOME=str(rust / "rustup"), CARGO_HOME=str(rust / "cargo"), RUSTUP_TOOLCHAIN="1.100.1-x86_64-pc-windows-gnu", TMP=r"E:\zx\cache\tmp", TEMP=r"E:\zx\cache\tmp")
        run = subprocess.run([str(rust / "cargo/bin/rustc.exe"), "--edition", "2024", "-O", "-Cdebug-assertions=on", "-Dwarnings", "-Adead_code", "--crate-type", "cdylib", "--crate-name", "codec", str(source), "-o", str(new)],
                             capture_output=True, text=True, encoding="utf-8", errors="replace", env=environment)
        if run.returncode:
            raise RuntimeError(run.stderr[-6000:])
        new.replace(file)
    return bind(file)


def bind(file: Path) -> ct.CDLL:
    dll = ct.CDLL(str(file))
    dll.encoder.restype = dll.decoder.restype = ct.c_void_p
    dll.encoder.argtypes = [ct.c_uint8, ct.c_uint8, ct.c_uint8, ct.c_bool, ct.c_uint8]
    dll.encode.argtypes, dll.encode.restype = [ct.c_void_p, ct.c_char_p, ct.c_char_p], ct.c_size_t
    dll.decode.argtypes = [ct.c_void_p, ct.c_char_p, ct.c_size_t, ct.c_char_p, ct.POINTER(ct.c_size_t)]
    return dll


def reference() -> ct.CDLL:
    file = host.compile_dll("sbcref", [HERE / "sbc/reference.c", *sorted((IDF / "encoder/srce").glob("*.c")), *sorted((IDF / "decoder/srce").glob("*.c"))],
                            [HERE / "sbc/shim", IDF / "encoder/include", IDF / "decoder/include", IDF / "decoder/srce"], ["/w", "/DBUILDCFG"], False)
    return ct.CDLL(str(file))


class Codec:
    def __init__(self, rate: int = 2, blocks: int = 16, mode: int = JOINT, snr: bool = False, bitpool: int = 53) -> None:
        self.dll = ours()
        self.blocks, self.mode = blocks, mode
        self.encoder, self.decoder = self.dll.encoder(rate, blocks, mode, snr, bitpool), self.dll.decoder()

    def encode(self, sound: list) -> list[bytes]:
        """Звук — пары чисел от -1 до 1."""
        out, room, size = [], ct.create_string_buffer(1100), self.blocks * 8
        for at in range(0, len(sound) - size + 1, size):
            values = [max(-2 ** 31, min(2 ** 31 - 1, round(v * 2 ** 31))) for frame in sound[at:at + size] for v in frame]
            done = self.dll.encode(self.encoder, struct.pack(f"<{size * 2}i", *values), room)
            out.append(room.raw[:done])
        return out

    def decode(self, frame: bytes):
        room, used = ct.create_string_buffer(2048), ct.c_size_t()
        count = self.dll.decode(self.decoder, frame, len(frame), room, ct.byref(used))
        if count < 0:
            return count
        assert used.value <= len(frame)
        return [(a / 2 ** 31, b / 2 ** 31) for a, b in struct.iter_unpack("<ii", room.raw[:count * 8])]


def music(count: int, rate: int, seed: int = 1) -> list:
    """Похоже на музыку: несколько тонов, удары шума; каналы похожи, но не одинаковы."""
    dice = random.Random(seed)
    tones = [(dice.uniform(80, 0.42 * rate), dice.uniform(0.01, 0.12), dice.uniform(0, 1)) for _ in range(9)]
    out = []
    for i in range(count):
        both, own = 0.0, 0.0
        for n, (hertz, loud, turn) in enumerate(tones):
            v = loud * math.sin(2 * math.pi * hertz * i / rate + 6 * turn)
            both, own = (both + v, own) if n % 3 else (both, own + v)
        noise = dice.gauss(0, 0.1) * math.exp(-(i % 3000) / 300)
        out.append((both + own + noise, both - own * 0.5 + noise * 0.8))
    return out


def loss(first: list, second: list, side: int, delay: int) -> float:
    """Отношение звука к ошибке в децибелах."""
    pairs = [(a[side], b[side]) for a, b in zip(first[400:], second[400 + delay:])]
    return 10 * math.log10(sum(a * a for a, _ in pairs) / max(sum((a - b) ** 2 for a, b in pairs), 1e-30))


class SbcTest(unittest.TestCase):
    DELAY = 73                                                                          # сжатие и разбор задерживают звук на столько отсчётов

    def there_and_back(self, sound: list, **format) -> list:
        codec = Codec(**format)
        return [frame for data in codec.encode(sound) for frame in codec.decode(data)]

    def test_quality(self) -> None:
        """Много разрядов — почти без потерь; обычный для наушников bitpool 53 — чисто."""
        for rate, mode, bitpool, least in ((2, JOINT, 53, 17), (3, JOINT, 51, 17), (2, STEREO, 250, 60), (3, JOINT, 250, 60), (2, DUAL, 128, 60), (0, MONO, 128, 60), (1, STEREO, 35, 8)):
            with self.subTest(rate=rate, mode=mode, bitpool=bitpool):
                sound = music(128 * 24, RATES[rate])
                back = self.there_and_back(sound, rate=rate, mode=mode, bitpool=bitpool)
                if mode == MONO:
                    sound = [((a + b) / 2,) * 2 for a, b in sound]
                for side in (0, 1):
                    self.assertGreater(loss(sound, back, side, self.DELAY), least)

    def test_reference_reads_ours(self) -> None:
        """Кадры, сжатые нами, чужой приёмник понимает так же, как наш."""
        other = reference()
        for rate, blocks, mode, snr, bitpool in ((2, 16, JOINT, False, 53), (3, 16, STEREO, False, 51), (2, 8, DUAL, True, 40), (1, 12, MONO, False, 31), (0, 4, JOINT, True, 80), (3, 16, JOINT, False, 2), (2, 16, STEREO, False, 250)):
            with self.subTest(rate=rate, blocks=blocks, mode=mode, snr=snr, bitpool=bitpool):
                codec, frames = Codec(rate, blocks, mode, snr, bitpool), blocks * 8
                other.ref_decoder()
                room = ct.create_string_buffer(4096)
                error = power = 0.0
                for number, data in enumerate(codec.encode(music(frames * 30, RATES[rate]))):
                    mine = codec.decode(data)
                    channels = 1 if mode == MONO else 2
                    self.assertGreater(other.ref_decode(data, len(data), room), 0)
                    theirs = [struct.unpack_from("<hh", room.raw, i * 4) for i in range(frames)]
                    if number < 3:
                        continue
                    for a, b in zip(mine, theirs):
                        for side in range(channels):
                            error += (a[side] - b[side] / 32768) ** 2
                            power += a[side] ** 2
                self.assertGreater(10 * math.log10(power / error), 55)

    def test_we_read_reference(self) -> None:
        """И наоборот: чужие кадры, и с четырьмя полосами тоже."""
        other = reference()
        for rate, blocks, mode, snr, bands, bitpool in ((2, 16, JOINT, 0, 8, 53), (3, 16, JOINT, 0, 4, 45), (2, 8, STEREO, 1, 4, 50), (1, 12, MONO, 0, 8, 60), (0, 4, DUAL, 1, 4, 30), (2, 16, JOINT, 0, 8, 35)):
            with self.subTest(rate=rate, blocks=blocks, mode=mode, snr=snr, bands=bands, bitpool=bitpool):
                other.ref_encoder(rate, blocks, mode, snr, bands, bitpool)
                other.ref_decoder()
                codec, frames, sound = Codec(), blocks * bands, music(blocks * bands * 30, RATES[rate])
                packet, room = ct.create_string_buffer(2048), ct.create_string_buffer(4096)
                error = power = 0.0
                for number, at in enumerate(range(0, len(sound), frames)):
                    values = [round(max(-1, min(1, v)) * 32767) for frame in sound[at:at + frames] for v in (frame if mode != MONO else frame[:1])]
                    size = other.ref_encode(struct.pack(f"<{len(values)}h", *values), packet)
                    mine = codec.decode(packet.raw[:size])
                    self.assertIsInstance(mine, list)
                    self.assertEqual(len(mine), frames)
                    self.assertGreater(other.ref_decode(packet.raw, size, room), 0)
                    if number < 3:
                        continue
                    for i, a in enumerate(mine):
                        b = struct.unpack_from("<hh", room.raw, i * 4)
                        for side in range(1 if mode == MONO else 2):
                            error += (a[side] - b[side] / 32768) ** 2
                            power += a[side] ** 2
                self.assertGreater(10 * math.log10(power / error), 55)

    def test_same_bits(self) -> None:
        """Заголовок, масштабы и распределение разрядов совпадают с чужими: размер и начало кадра одни и те же."""
        other = reference()
        for rate, mode, bitpool in ((2, STEREO, 53), (3, DUAL, 40), (1, MONO, 31)):
            other.ref_encoder(rate, 16, mode, 0, 8, bitpool)
            codec, sound, packet, same = Codec(rate, 16, mode, False, bitpool), music(128 * 30, RATES[rate]), ct.create_string_buffer(2048), 0
            for number, mine in enumerate(codec.encode(sound)):
                values = [round(v * 32767) for frame in sound[number * 128:number * 128 + 128] for v in (frame if mode != MONO else [(frame[0] + frame[1]) / 2])]
                size = other.ref_encode(struct.pack(f"<{len(values)}h", *values), packet)
                self.assertEqual(len(mine), size)
                same += mine[:12] == packet.raw[:12]
            self.assertGreater(same, 25)                                                # редкие масштабы на границе округляются по-разному

    def test_loud(self) -> None:
        """Самый громкий звук не переворачивается."""
        for value in (1.0, -1.0):
            back = self.there_and_back([(value, value)] * 128 * 8)
            for frame in back[400:]:
                self.assertAlmostEqual(frame[0], value, delta=0.02)
        square = [((1.0, -1.0) if i // 20 % 2 else (-1.0, 1.0)) for i in range(128 * 8)]
        for a, b in zip(square[300:900], self.there_and_back(square, bitpool=120)[300 + self.DELAY:]):
            self.assertGreater(a[0] * b[0], -0.02)

    def test_silence(self) -> None:
        self.assertEqual(set(self.there_and_back([(0, 0)] * 128 * 6)), {(0, 0)})

    def test_garbage(self) -> None:
        """Испорченные кадры отвергаются или дают шум, но ничего не роняют."""
        dice, codec = random.Random(3), Codec()
        frames = codec.encode(music(128 * 20, 44100))
        self.assertEqual(len(codec.decode(frames[0])), 128)
        self.assertEqual(codec.decode(b""), -1)
        self.assertEqual(codec.decode(frames[0][:50]), -1)
        self.assertEqual(codec.decode(b"\x9d" + frames[0][1:]), -1)
        for bit in range(8, 32 + 8 + 64):                                               # любой испорченный разряд до самих отсчётов
            broken = bytearray(frames[5])
            broken[bit // 8] ^= 128 >> bit % 8
            self.assertIn(codec.decode(bytes(broken)), (-1, -2), bit)
        for _ in range(20000):
            data = bytearray(dice.randbytes(dice.randrange(0, 600)))
            if data:
                data[0] = 0x9C
            if dice.random() < 0.5:
                data = bytearray(dice.choice(frames))
                for _ in range(dice.randrange(1, 9)):
                    data[dice.randrange(len(data))] = dice.randrange(256)
            codec.decode(bytes(data))


if __name__ == "__main__":
    unittest.main()
