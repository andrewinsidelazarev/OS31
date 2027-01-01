"""Модуль aac против ffmpeg: AAC-LC, HE-AAC и HE-AAC v2, потоком и в файлах M4A — тот же звук с точностью до ошибки округления."""
import os
import unittest

from aactunes import raised
from bench import CACHE, F32, MONO, MusicTest, ffmpeg, media, np, reference


def draft(name: str, *args, data: bytes = b"") -> bytes:
    """Файл, который ffmpeg делает один раз и без кэша."""
    path = CACHE / f"{os.getpid()}_{name}"
    ffmpeg(*args, "-y", path, data=data)
    try:
        return path.read_bytes()
    finally:
        path.unlink()


class AacTest(MusicTest):
    MODULES = ("aac",)

    def same(self, name: str, *args, rate: int = 44100, channels: int = 2, seconds: float = 2, most: float = 3e-6, heard: int = 0) -> None:
        """heard — каналов у нас, если их не столько, сколько в файле: шесть каналов ffmpeg складывает так же, но не следит, чтобы сумма была
        не громче единицы."""
        data = media(name, "-c:a", "aac", *args, seconds=seconds, rate=rate, channels=channels)
        song, out = self.whole(name, data)
        wanted = reference(data, name, heard or channels, "f32le", *(("-ac", heard) if heard else ())) / (1 + 2 ** 0.5 if heard else 1)
        self.assertEqual((song.rate, song.sample, song.channels, song.format), (rate, F32 | (MONO if channels == 1 else 0), heard or channels, "aac"), args)
        self.assertEqual(len(out), len(wanted), args)
        self.assertLess(np.abs(out - wanted).max(), most, args)

    def test_speeds(self) -> None:
        for args in (("-b:a", "64k"), ("-b:a", "128k"), ("-b:a", "320k"), ("-q:a", "0.3"), ("-q:a", "2")):
            self.same("a.aac", *args)

    def test_tools(self) -> None:
        for off in ("tns", "is", "ms", "pns"):
            self.same("t.aac", "-b:a", "96k", f"-aac_{off}", "0")
        self.same("f.aac", "-b:a", "128k", "-aac_coder", "fast")

    def test_all_rates(self) -> None:
        for rate in (96000, 88200, 64000, 48000, 32000, 24000, 22050, 16000, 12000, 11025, 8000):
            self.same(f"r{rate}.aac", "-b:a", "48k", rate=rate, seconds=1)

    def test_channels(self) -> None:
        self.same("m.aac", "-b:a", "64k", channels=1)
        self.same("s.aac", "-b:a", "320k", channels=6, heard=2, most=6e-6)

    def upper(self, rate: int, channels: int, stereo: bool, seeds: range) -> None:
        name = f"q{rate}{channels}.aac"
        plain = media(name, "-c:a", "aac", "-b:a", "40k", seconds=4, rate=rate, channels=channels)
        for seed in seeds:
            data = raised(plain, seed, stereo)
            song, out = self.whole(name, data)
            wanted = reference(data, name, 2)
            self.assertEqual((song.rate, song.channels, len(out)), (rate * 2, 2, len(wanted)), seed)
            # Копии нижних полос очищаются решением уравнений; где в полосе почти тишина, ошибка округления в них заметнее.
            self.assertLess(np.abs(out - wanted).max(), 1e-3, seed)
            self.assertLess((out - wanted).std(), 2e-5, seed)

    def test_upper_pair(self) -> None:
        self.upper(22050, 2, False, range(6))
        self.upper(16000, 2, False, range(6, 10))

    def test_upper_single(self) -> None:
        self.upper(24000, 1, False, range(10))

    def test_stereo_from_one(self) -> None:
        self.upper(22050, 1, True, range(6))
        self.upper(24000, 1, True, range(6, 10))

    def test_file(self) -> None:
        """M4A: лишнее в начале вырезано, длина точная, оглавление — и в начале файла, и в конце."""
        for args in ((), ("-movflags", "+faststart")):
            data = media("f.m4a", "-c:a", "aac", "-b:a", "128k", *args, seconds=3)
            song, out = self.whole("f.m4a", data)
            wanted = reference(data, "f.m4a", 2)
            self.assertEqual((song.rate, song.length, song.format, song.chip), (44100, 3000, "m4a", "AAC"))
            self.assertAlmostEqual(song.bitrate, 128, delta=12)
            self.assertEqual(len(out), 3 * 44100)
            self.assertLess(np.abs(out - wanted[:len(out)]).max(), 3e-6)

    def test_file_with_upper(self) -> None:
        data = raised(media("q22050.aac", "-c:a", "aac", "-b:a", "40k", seconds=4, rate=22050), 5)
        file = draft("u.m4a", "-f", "aac", "-i", "-", "-c", "copy", data=data)
        song, out = self.whole("u.m4a", file)
        wanted = reference(data, "u.aac", 2)
        self.assertEqual((song.rate, len(out), song.chip), (44100, len(wanted), "HE-AAC"))
        self.assertAlmostEqual(song.length, len(wanted) / 44.1, delta=1)
        self.assertLess(np.abs(out - wanted).max(), 1e-3)

    def test_names_and_cover(self) -> None:
        art = CACHE / f"art{os.getpid()}.jpg"
        CACHE.mkdir(parents=True, exist_ok=True)
        art.write_bytes(ffmpeg("-f", "lavfi", "-i", "color=red:s=64x64", "-frames:v", "1", "-f", "mjpeg", "-"))
        self.addCleanup(art.unlink)
        data = draft("n.m4a", "-f", "lavfi", "-i", "sine=440:d=1", "-i", art, "-map", "0", "-map", "1", "-c:v", "copy", "-c:a", "aac", "-disposition:v:0", "attached_pic",
                     "-metadata", "title=Последний трамвай", "-metadata", "artist=Ёлка & Co", "-metadata", "album=Ночь", "-metadata", "date=2024-05-01")
        song = self.open("n.m4a", data)
        self.assertEqual((song.title, song.artist, song.album, song.year, song.format), ("Последний трамвай", "Ёлка & Co", "Ночь", "2024", "m4a"))
        self.assertEqual(self.do("PICTURE", song.number, 0, room=100000)[1], art.read_bytes())
        self.assertGreater(len(self.read(song)), 30000)
        quick = self.open("n.m4a", data, mode="ABOUT")
        self.assertEqual((quick.number, quick.title, quick.length, quick.picture), (0, song.title, song.length, song.picture))

    def test_no_gap_note(self) -> None:
        """Запись iTunes о лишнем: она бывает вместо списка «откуда сколько играть»."""
        data = bytearray(media("f.m4a", "-c:a", "aac", "-b:a", "128k", "-metadata", "title=XXXX", seconds=3))
        box = lambda name, body: (len(body) + 8).to_bytes(4, "big") + name + body
        text = b" 00000000 00000840 000000B4 0000000000010000 00000000"
        note = box(b"----", box(b"mean", bytes(4) + b"com.apple.iTunes") + box(b"name", bytes(4) + b"iTunSMPB") + box(b"data", b"\0\0\0\1" + bytes(4) + text))
        at = data.index(b"ilst") - 4
        place = data.index(b"elst")
        data[place:place + 4] = b"skip"
        for name in (b"ilst", b"meta", b"udta", b"moov"):                                 # каждый ящик вокруг вырос на столько же
            place = data.index(name) - 4
            data[place:place + 4] = (int.from_bytes(data[place:place + 4], "big") + len(note)).to_bytes(4, "big")
        size = int.from_bytes(data[at:at + 4], "big") - len(note)
        data[at + size:at + size] = note
        song, out = self.whole("i.m4a", bytes(data))
        self.assertEqual((len(out), song.length), (0x10000, 0x10000 * 1000 // 44100))
        whole = self.whole("f.m4a", media("f.m4a", "-c:a", "aac", "-b:a", "128k", "-metadata", "title=XXXX", seconds=3))[1]
        self.assertLess(np.abs(out - whole[0x840 - 1024:][:len(out)]).max(), 1e-6)

    def test_seek(self) -> None:
        data = media("s.m4a", "-c:a", "aac", "-b:a", "128k", "-aac_pns", "0", seconds=20)
        song, whole = self.whole("s.m4a", data)
        song = self.open("s.m4a", data)
        for ms in (15000, 3333, 19990, 0, 10, 7777):
            self.assertEqual(self.do("SEEK", song.number, ms)[0][0], ms)
            out = self.samples(song, self.read(song, 40000))
            at = ms * 44100 // 1000
            self.assertGreaterEqual(len(out), min(4000, len(whole) - at), ms)
            self.assertLess(np.abs(out - whole[at:at + len(out)]).max(), 3e-6, ms)
        # В потоке оглавления нет: длину и место узнаём прикидкой.
        data = media("s.aac", "-c:a", "aac", "-b:a", "128k", seconds=20)
        song = self.open("s.aac", data)
        self.assertAlmostEqual(song.length, 20000, delta=1000)
        self.do("SEEK", song.number, 10000)
        rest = len(self.samples(song, self.read(song))) / 44.1
        self.assertAlmostEqual(rest, 10000, delta=1200)

    def test_seek_with_upper(self) -> None:
        """После перемотки верхние частоты слышны сразу и нужной громкости: разборщик начинает заранее."""
        data = raised(media("q22050.aac", "-c:a", "aac", "-b:a", "40k", seconds=4, rate=22050), 8)
        file = draft("u.m4a", "-f", "aac", "-i", "-", "-c", "copy", data=data)
        song, whole = self.whole("u.m4a", file)
        song = self.open("u.m4a", file)
        for ms in (2000, 3100, 1500):
            self.do("SEEK", song.number, ms)
            out = self.samples(song, self.read(song, 80000))
            wanted = whole[ms * 44100 // 1000:][:len(out)]
            # Шум в верхних частотах случаен, поэтому сравниваем силу полос, а не отсчёты.
            power = lambda sound: np.abs(np.fft.rfft(sound[:8192, 0] * np.hanning(8192))).reshape(-1)[:4096].reshape(32, 128).std(axis=1) + 1e-2
            self.assertLess(np.abs(np.log10(power(out) / power(wanted))).max(), 0.35, ms)

    def test_garbage_around(self) -> None:
        data = media("g.aac", "-c:a", "aac", "-b:a", "128k", "-aac_pns", "0", seconds=2)
        wanted = self.whole("g.aac", data)[1]
        head = b"ID3\4\0\0" + bytes([0, 0, 0, 100]) + bytes(100)
        out = self.whole("g.aac", head + b"\xff\xf1\x50\x80\x02 garbage" * 5 + data)[1]
        self.assertTrue(np.array_equal(out, wanted))
        middle = data.index(data[:3], len(data) // 2)
        out = self.whole("g.aac", data[:middle] + b"\xff\xf1 garbage" * 9 + data[middle:])[1]
        self.assertTrue(np.array_equal(out, wanted))

    def test_spoiled(self) -> None:
        noise = np.random.default_rng(3)
        pair = raised(media("q22050.aac", "-c:a", "aac", "-b:a", "40k", seconds=1, rate=22050), 1)
        one = raised(media("q24000.aac", "-c:a", "aac", "-b:a", "40k", seconds=1, rate=24000, channels=1), 2, True)
        file = media("f.m4a", "-c:a", "aac", "-b:a", "128k", seconds=1)
        for number in range(60):
            good = (pair, one, file)[number % 3]
            bad = bytearray(good)
            for place in noise.integers(0, len(bad), 20):
                bad[place] = noise.integers(0, 256)
            if number % 6 == 5:                                                          # портим само оглавление
                table = good.index(b"moov")
                for place in noise.integers(table, len(bad), 10):
                    bad[place] = noise.integers(0, 256)
            try:
                out = self.whole("x.m4a" if number % 3 == 2 else "x.aac", bytes(bad))[1]
                self.assertTrue(np.isfinite(out).all())
            except Exception as why:
                self.assertRegex(repr(why), "OS_E_(BAD_VALUE|NO_OPERATION|NO_MEMORY)")
        self.assertEqual(self.refused("x.aac", noise.bytes(20000)), "OS_E_BAD_VALUE")


if __name__ == "__main__":
    unittest.main()
