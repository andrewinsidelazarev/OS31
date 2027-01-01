"""Реальные formats, mjpeg и tgv на ядре стенда."""
import ctypes
import struct
import sys
import unittest
import io
from types import SimpleNamespace
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "host"))
import formatbench
import host
import movies
import numpy as np
from fakes import Files
from host import ABI


class TileTest(unittest.TestCase):
    def test_video_queue(self):
        target = host.compile_dll("video_queue", [Path(__file__).with_name("queue.cpp").resolve()],
                                  [host.OS_ROOT / "modules/tang"], [], False)
        self.assertEqual(ctypes.CDLL(str(target)).check_queue(), 0)

    def test_lossless(self):
        target = host.compile_dll("tiles", [Path(__file__).with_name("tiles.cpp").resolve()],
                                  [host.OS_ROOT / "modules/jpegdma"], [], False)
        pack = ctypes.CDLL(str(target)).encode_band
        pack.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_void_p]
        rng = np.random.default_rng(31)
        for cols in (1, 2, 13, 40):
            for n in range(32):
                src = rng.integers(65536, size=(8, cols, 16), dtype=np.uint16)
                for col in range(cols):
                    op = (col + n) % 4
                    if op == 0:
                        src[:, col] = src[0, col, 0]
                    elif op == 1:
                        src[:, col] = src[0, col]
                    elif op == 2:
                        src[:, col] = 65535
                        src[7, col, 15] = 65534
                words = np.full(cols * 65 + 1, 0xDEADBEEF, dtype=np.uint32)
                used = pack(src.ctypes.data, cols, words.ctypes.data)
                self.assertEqual(words[used], 0xDEADBEEF)
                out = np.empty_like(src)
                offset = 0
                for col in range(cols):
                    code = int(words[offset])
                    offset += 1
                    if code < 65536:
                        out[:, col] = code
                    else:
                        count = {65536: 8, 131072: 64}[code]
                        out[:, col] = words[offset:offset + count].view(np.uint16).reshape(-1, 16)
                        offset += count
                self.assertEqual(used, offset)
                self.assertEqual(src.tobytes(), out.tobytes())


class VideoTest(unittest.TestCase):
    def setUp(self):
        host.forget()
        names = ("mjpeg", "tgv", "v31")
        self.files = Files(**formatbench.on_disk(*names))
        self.formats = host.Module("formats")
        self.runner = formatbench.Runner(*names)
        self.app = host.Client("program", host.PROGRAM, "files")
        self.link = self.app.open("video")
        self.addCleanup(self.stop)

    def stop(self):
        self.app.stop()
        self.assertEqual(self.formats.faults(), 0, host.journal())
        self.formats.stop()
        self.assertEqual(self.runner.stop(), 0, host.journal())
        self.files.stop()

    def call(self, operation, *args, **kwargs):
        return self.app.call(self.link, ABI["VIDEO_" + operation], *args, **kwargs)

    def open(self, data, path="/evo/film.bin"):
        self.files.files[path] = data
        return self.call("OPEN", data=path.encode())[0]

    def read(self, film, frame):
        (sound, image, size, _), data = self.call("READ", film, frame, room=ABI["VIDEO_PACKET"])
        self.assertEqual(len(data), sound + image)
        return memoryview(data[:sound]).cast("f"), data[sound:], size

    def test_sound_only_keeps_the_picture_and_audio_history(self):
        for data in (movies.avi(size="160x120"), movies.tgv(), movies.stream()):
            film = self.open(data)[0]
            expected = [self.read(film, i) for i in range(10)]
            self.call("CLOSE", film)
            film = self.open(data)[0]
            self.assertEqual(self.read(film, 0), expected[0])
            for n in range(1, 9):
                sound = expected[n][0].tobytes()
                args, payload = self.call("READ", film, n, 1, room=len(sound))
                self.assertEqual(tuple(args[:3]), (len(sound), 0, 0))
                self.assertEqual(payload, sound)
            self.assertEqual(self.read(film, 9), expected[9])
            self.call("CLOSE", film)

    def test_vdac4(self):
        data = movies.avi()
        film, count, fps, rate = self.open(data)
        self.assertEqual((count, fps, rate), (48, 65536 + 24, 44100))
        index, base = data.rindex(b"idx1"), data.index(b"movi")
        frames = [data[base + at + 8:base + at + 8 + n] for tag, _, at, n in struct.iter_unpack("<4sIII", data[index + 8:]) if tag == b"00dc"]
        track = []
        for n in range(count):
            samples, picture, size = self.read(film, n)
            self.assertEqual(size, 0)
            self.assertEqual(picture, frames[n])
            track.append(samples)
        self.assertEqual(sum(map(len, track)), rate * 2 * 2)
        self.assertGreater(max(track[0][:882]), 0.04)  # сигнал слышен уже в первые 10 мс
        self.assertGreater(max(track[30]), 0.04)
        for n in (15, 45, 0, 1, 21):
            samples, picture, _ = self.read(film, n)
            self.assertEqual(frames[n], picture)
            self.assertLess(max(abs(a - b) for a, b in zip(samples, track[n])), 0.0001)
        self.call("CLOSE", film)

    def test_opendml(self):
        clip = movies.avi(size="160x120")
        classic = self.open(clip)[0]
        extended = self.open(movies.opendml(clip), "/evo/large.avi")[0]
        for frame in (0, 1, 24, 47, 21, 5):
            self.assertEqual(self.read(classic, frame), self.read(extended, frame))
        for film in (classic, extended):
            self.call("CLOSE", film)

    def test_tgv(self):
        film, count, fps, rate = self.open(movies.tgv())
        self.assertEqual((count, fps, rate), (36, 256 << 16 | 3125, 32000))
        for n in (0, 30, 7, 8, 24):
            samples, picture, size = self.read(film, n)
            self.assertEqual(size, 126 << 16 | 256)
            self.assertEqual(picture, struct.pack("<H", n << 11 | 31) * (126 * 256))
            self.assertEqual(len(samples), 2 * (((n + 1) * rate * 256 // 3125) - n * rate * 256 // 3125))
            self.assertEqual(samples[::2], samples[1::2])
            self.assertGreater(max(samples), 0.05)
        self.call("CLOSE", film)

    def test_v31_seek_and_stream(self):
        data = movies.stream()
        film, count, fps, rate = self.open(data)
        self.assertEqual((count, fps, rate), (48, 65536 + 24, 48000))
        frames = [self.read(film, i) for i in range(count)]
        for sound, image, size in frames:
            self.assertEqual((len(sound), size), (4000, 160 | 120 << 16))
            self.assertGreater(max(sound), 0.03)
            self.assertEqual(len(image), 160 * 120 * 2)
        for i in (0, 47, 21, 22, 3, 10, 1):
            sound, image, _ = self.read(film, i)
            self.assertEqual(image, frames[i][1])
            self.assertLess(max(abs(a - b) for a, b in zip(sound, frames[i][0])), 0.0001)
        self.call("CLOSE", film)
        # У отправителя пока есть лишь заголовок. Ни таблицу в конце, ни следующий пакет не приносим.
        index = struct.unpack_from("<Q", data, 24)[0]
        offsets = [*struct.unpack_from(f"<{count}Q", data, index + 8), index]
        live, *about = self.call("STREAM", data=data[:32])[0]
        self.assertEqual(about, [count, fps, rate])
        for i, (start, end) in enumerate(zip(offsets, offsets[1:])):
            for at in range(start, end, 1501):
                self.call("FEED", live, data=data[at:min(at + 1501, end)])
            self.assertEqual(self.read(live, i), frames[i])
        self.call("FEED", live)
        self.call("CLOSE", live)

    def test_v31_repeat_and_damage(self):
        data = movies.stream(still=True, audio=False)
        index = struct.unpack_from("<Q", data, 24)[0]
        offsets = struct.unpack_from("<48Q", data, index + 8)
        self.assertEqual([n for n, at in enumerate(offsets) if struct.unpack_from("<I", data, at + 8)[0]], [0, 24])
        film, count, _, rate = self.open(data)
        self.assertEqual((rate, count), (0, 48))
        first = self.read(film, 0)
        for i in (1, 23, 24, 47, 4):
            self.assertEqual(self.read(film, i), first)
        self.call("CLOSE", film)
        with self.assertRaises(host.OsError):
            self.open(data[:-1])
        bad = self.open(data[:40] + b"\xff" * 4 + data[44:])[0]
        with self.assertRaises(host.OsError):
            self.read(bad, 0)
        self.call("CLOSE", bad)
        live = self.call("STREAM", data=data[:32])[0][0]
        self.call("FEED", live, data=data[32:45])
        self.call("FEED", live)
        with self.assertRaises(host.OsError):
            self.read(live, 0)
        self.call("CLOSE", live)

    def test_v31_rgb565(self):
        # 6 квадратов. Заливка, две и четыре краски, полный блок, пропуски и одиночные поправки.
        source = np.zeros((3, 8, 12, 3), dtype=np.uint8)
        source[0, :4, :4] = [255, 0, 0]
        source[0, :4, 4:8:2] = [0, 255, 0]
        source[0, :4, 8:, 2] = [0, 85, 170, 255]
        source[0, 4:, :4, 0] = np.arange(16).reshape(4, 4) * 17
        source[1] = source[0]
        source[1, 6, 3] = 255
        source[2] = source[1]
        encoded = io.BytesIO()
        video = SimpleNamespace(stdout=io.BytesIO(source.tobytes()), wait=lambda: 0)
        movies.v31.encode(encoded, video, None, 12, 8, 100)
        data = encoded.getvalue()
        self.assertEqual(data[22:24], b"B4")
        film, _, _, _ = self.open(data)
        for i in (0, 1, 2, 1, 0):
            _, image, size = self.read(film, i)
            self.assertEqual(size, 12 | 8 << 16)
            r, g, b = ((source[i].astype(np.int32) * [31, 63, 31] + 127) // 255).transpose(2, 0, 1)
            self.assertEqual(image, ((r << 11) | (g << 5) | b).astype("<u2").tobytes())
        self.call("CLOSE", film)
        for invalid in [0, 63, 127, 224]:  # опорный кадр не может пропускать блоки или выходить за изображение
            film = self.open(data[:48] + bytes([invalid]) + data[49:])[0]
            with self.assertRaises(host.OsError):
                self.read(film, 0)
            self.call("CLOSE", film)

    def test_v31_cross_rows(self):
        # Серии максимальной длины пересекают края по 13 блоков в строке.
        # Эталон строим по точкам, без таблиц декодера и без кодировщика.
        rng = np.random.default_rng(31)
        w, h = 52, 48
        picture = np.zeros((h, w), dtype="<u2")
        film = bytearray(32)
        offsets, expected = [], []
        for n in range(25):
            payload = bytearray()
            block = 0
            ops = [64, 128, 160, 192] if n % 24 == 0 else [224, 0, 160, 128, 64, 192]
            i = n
            while block < w * h // 16:
                op = ops[i % len(ops)]
                i += 1
                count = min(w * h // 16 - block, 64 if op < 128 else 32)
                payload.append(op + count - 1)
                if op == 64:
                    c = rng.integers(65536)
                    payload.extend(struct.pack("<H", c))
                for _ in range(count):
                    y, x = divmod(block, w // 4)
                    dst = picture[y * 4:y * 4 + 4, x * 4:x * 4 + 4]
                    block += 1
                    if op == 64:
                        dst[:] = c
                    elif op in (128, 160):
                        bits = 1 if op == 128 else 2
                        palette = rng.integers(65536, size=1 << bits, dtype="<u2")
                        index = rng.integers(1 << bits, size=16)
                        payload.extend(palette.tobytes())
                        payload.extend(sum(int(v) << (j * bits) for j, v in enumerate(index)).to_bytes(bits * 2, "little"))
                        dst.flat[:] = palette[index]
                    elif op == 192:
                        dst[:] = rng.integers(65536, size=(4, 4), dtype="<u2")
                        payload.extend(dst.tobytes())
                    elif op == 224:
                        mask = int(rng.integers(65536))
                        payload.extend(struct.pack("<H", mask))
                        for k in range(16):
                            if mask & (1 << k):
                                dst.flat[k] = rng.integers(65536)
                                payload.extend(struct.pack("<H", dst.flat[k]))
            offsets.append(len(film))
            expected.append(picture.tobytes())
            film.extend(struct.pack("<4sIIHH", b"FR31", n, len(payload), 0, n % 24))
            film.extend(payload)
        struct.pack_into("<4sHHHHIIH2sQ", film, 0, b"V31\x1a", 1, 24, w, h, 25, 0, 0, b"B4", len(film))
        film.extend(struct.pack("<4sI25Q", b"IX31", 25, *offsets))
        number = self.open(bytes(film))[0]
        for frame in [*range(25), 6, 24, 23, 0]:
            self.assertEqual(self.read(number, frame)[1], expected[frame])
        self.call("CLOSE", number)

    def test_v31_default_profile(self):
        data = movies.stream(still=True, wide=True)
        film, count, fps, rate = self.open(data)
        self.assertEqual((count, fps, rate), (48, 65536 + 24, 48000))
        for i in (0, 35, 24, 3):
            samples, picture, size = self.read(film, i)
            self.assertEqual((size, len(picture)), (428 | 240 << 16, 428 * 240 * 2))
            self.assertEqual(len(samples), 4000)
            self.assertEqual(picture, picture[:2] * (428 * 240))
        self.call("CLOSE", film)

    def test_empty_avi_frame(self):
        clip = bytearray(movies.avi(size="160x120"))
        start = clip.index(b"movi")
        index = clip.rindex(b"idx1")
        positions = [pos for pos in range(index + 8, len(clip), 16) if clip[pos:pos+4] == b"00dc"]
        second = start + struct.unpack_from("<I", clip, positions[1]+8)[0]
        n = struct.unpack_from("<I", clip, second+4)[0]
        # Заменяем только второй JPEG на нулевой чанк. JUNK сохраняет адреса всех остальных данных.
        struct.pack_into("<I4sI", clip, second+4, 0, b"JUNK", n - 8)
        struct.pack_into("<I", clip, positions[1]+12, 0)
        for data in (bytes(clip), movies.opendml(bytes(clip))):
            film, count, _, rate = self.open(data)
            self.assertEqual((count, rate), (48, 44100))
            first = self.read(film, 0)
            repeat = self.read(film, 1)
            self.assertEqual(first[1], repeat[1])
            self.assertNotEqual(first[0].tobytes(), repeat[0].tobytes())
            self.assertNotEqual(self.read(film, 2)[1], first[1])
            self.assertEqual(self.read(film, 1)[1], first[1])
            self.call("CLOSE", film)
        struct.pack_into("<I", clip, positions[0]+12, 0)
        with self.assertRaises(host.OsError):
            self.open(bytes(clip))

    def test_vdac2_pcm(self):
        clip = movies.avi(size="512x288", pcm=True)
        pos = clip.rindex(b"idx1")
        base = clip.index(b"movi")
        raw = b"".join(clip[base+at+8:base+at+8+n]
                       for tag, _, at, n in struct.iter_unpack("<4sIII", clip[pos+8:]) if tag == b"01wb")
        self.assertEqual(len(raw), 64000)
        junk = b"JUNK" + struct.pack("<I", 128) + bytes(128)
        extra = bytearray(clip[:pos] + junk + clip[pos:])
        struct.pack_into("<I", extra, 4, len(extra) - 8)
        for data in (clip, bytes(extra), movies.opendml(clip)):
            film, count, fps, rate = self.open(data)
            self.assertEqual((count, fps, rate), (48, 65536 + 24, 32000))
            for i in (0, 1, 2, 34, 47, 21, 0):
                samples, image, size = self.read(film, i)
                self.assertEqual(size, 0)
                self.assertTrue(image.startswith(b"\xff\xd8"))
                chunk = raw[i * rate // 24:(i + 1) * rate // 24]
                expected = (np.frombuffer(chunk, np.uint8).astype("f") - 128) / 128
                self.assertEqual(samples.tobytes(), expected.repeat(2).tobytes())
            self.call("CLOSE", film)

    def test_invalid_pcm_header(self):
        data = movies.avi(size="160x120")
        tag = data.index(b"strf", data.index(b"auds")) + 8
        self.assertEqual(data[tag:tag+2], b"\x55\0")
        with self.assertRaises(host.OsError) as error:
            self.open(data[:tag] + b"\1\0" + data[tag+2:])
        self.assertEqual(error.exception.status, ABI["OS_E_NO_OPERATION"])

    def test_v31_output_budget(self):
        # Самый тяжёлый случай для вывода — у всех блоков в каждом кадре новое содержимое.
        rng = np.random.default_rng(31)
        raw = rng.bytes(428 * 240 * 3 * 4)
        encoded = io.BytesIO()
        video = SimpleNamespace(stdout=io.BytesIO(raw), wait=lambda: 0)
        movies.v31.encode(encoded, video, None, 428, 240, 86)
        film = self.open(encoded.getvalue())[0]
        previous = None
        for i in range(4):
            _, image, _ = self.read(film, i)
            cells = np.frombuffer(image, "<u2").reshape(60, 4, 107, 4).transpose(0, 2, 1, 3).reshape(-1, 16)
            if previous is not None:
                updated = cells[(cells != previous).any(axis=1)]
                solid = (updated == updated[:, :1]).all(axis=1)
                self.assertGreater(len(updated), 0)
                self.assertLessEqual(16 * solid.sum() + 300 * (~solid).sum(), 6_500_000 // 24)
            previous = cells
        self.call("CLOSE", film)

    def test_index_required(self):
        data = movies.avi(size="160x120", audio=False)
        index = data.rindex(b"idx1")
        for bad, why in [(data[:index] + b"JUNK" + data[index + 4:], "NOT_FOUND"),
                         (data[:index + 16] + b"\xff" * 4 + data[index + 20:], "BAD_VALUE"),
                         (data[:index + 2], "BAD_VALUE"), (movies.tgv(audio=False)[:-1], "BAD_VALUE")]:
            with self.assertRaises(host.OsError) as error:
                self.open(bad)
            self.assertEqual(error.exception.status, ABI["OS_E_" + why])
        film, count, _, rate = self.open(data)
        self.assertEqual(rate, 0)
        with self.assertRaises(host.OsError):
            self.read(film, count)
        with self.assertRaises(host.OsError):
            self.call("READ", film, 0, room=4)
        self.assertTrue(self.read(film, 0)[1].startswith(b"\xff\xd8"))
        self.call("CLOSE", film)
        with self.assertRaises(host.OsError):
            self.read(film, 0)
