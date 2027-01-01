"""Модуль mp3 против ffmpeg: тот же звук с точностью до ошибки округления — тише самого тихого, что записывают на компакт-диск."""
import os
import unittest

from bench import CACHE, F32, MONO, MusicTest, ffmpeg, media, np, reference


class Mp3Test(MusicTest):
    MODULES = ("mp3",)

    def same(self, name: str, *args, rate: int = 44100, channels: int = 2, seconds: float = 2, most: float = 4e-6) -> None:
        data = media(name, "-c:a", "libmp3lame", *args, seconds=seconds, rate=rate, channels=channels)
        song, out = self.whole(name, data)
        wanted = reference(data, name, channels)
        self.assertEqual((song.rate, song.sample, song.channels), (rate, F32 | (MONO if channels == 1 else 0), channels), args)
        self.assertEqual(len(out), len(wanted), args)
        self.assertLess(np.abs(out - wanted).max(), most, args)
        self.assertAlmostEqual(song.length, len(wanted) * 1000 / rate, delta=2)

    def test_speeds(self) -> None:
        for args in (("-b:a", "128k"), ("-b:a", "320k"), ("-q:a", "0"), ("-q:a", "7"), ("-b:a", "64k")):
            self.same("a.mp3", *args)

    def test_stereo_kinds(self) -> None:
        self.same("j0.mp3", "-b:a", "192k", "-joint_stereo", "0")
        self.same("j1.mp3", "-b:a", "96k", "-joint_stereo", "1")
        self.same("m.mp3", "-b:a", "64k", channels=1)

    def test_all_rates(self) -> None:
        for rate in (48000, 32000, 24000, 22050, 16000):
            self.same(f"r{rate}.mp3", "-b:a", "64k", rate=rate, seconds=1)

    def test_lowest_rates(self) -> None:
        for rate in (12000, 11025, 8000):
            for channels in (1, 2):
                self.same(f"r{rate}_{channels}.mp3", "-b:a", "32k", rate=rate, channels=channels, seconds=1)

    def test_names_and_cover(self) -> None:
        picture = os.urandom(5000)
        art = CACHE / f"art{os.getpid()}.jpg"
        CACHE.mkdir(parents=True, exist_ok=True)
        art.write_bytes(ffmpeg("-f", "lavfi", "-i", "color=red:s=64x64", "-frames:v", "1", "-f", "mjpeg", "-"))
        self.addCleanup(art.unlink)
        for version in ("3", "4"):
            draft = CACHE / f"named{os.getpid()}.mp3"
            ffmpeg("-f", "lavfi", "-i", "sine=440:d=1", "-i", art, "-map", "0", "-map", "1", "-c:v", "copy", "-c:a", "libmp3lame", "-id3v2_version", version, "-metadata", "title=Последний трамвай",
                   "-metadata", "artist=Ёлка & Co", "-metadata", "album=Ночь", "-metadata", "date=2024-05-01", "-metadata:s:v", "comment=Cover (front)", "-y", draft)
            data = draft.read_bytes()
            draft.unlink()
            song = self.open("n.mp3", data)
            self.assertEqual((song.title, song.artist, song.album, song.year, song.format), ("Последний трамвай", "Ёлка & Co", "Ночь", "2024", "mp3"))
            self.assertEqual(song.picture, len(art.read_bytes()))
            self.assertEqual(self.do("PICTURE", song.number, 0, room=100000)[1], art.read_bytes())
            self.assertGreater(len(self.read(song)), 30000)
            quick = self.open("n.mp3", data, mode="ABOUT")
            self.assertEqual((quick.number, quick.title, quick.length, quick.picture), (0, song.title, song.length, song.picture))
        self.assertTrue(picture)

    def test_old_names(self) -> None:
        sound = media("o.mp3", "-c:a", "libmp3lame", "-write_id3v1", "0", "-id3v2_version", "0", seconds=0.5)
        field = lambda text, code, size=30: text.encode(code).ljust(size, b"\0")
        old = lambda code, title, artist: b"TAG" + field(title, code) + field(artist, code) + field("", code) + b"1997" + bytes(31)
        song = self.open("o.mp3", sound + old("cp1251", "Звезда по имени Солнце", "Кино"))
        self.assertEqual((song.title, song.artist, song.album, song.year), ("Звезда по имени Солнце", "Кино", "", "1997"))
        song = self.open("o.mp3", sound + old("latin-1", "Café del Mar", "Motörhead"))
        self.assertEqual((song.title, song.artist), ("Café del Mar", "Motörhead"))
        frame = b"TIT2" + (12).to_bytes(4, "big") + b"\0\0" + b"\0" + "Перемены".encode("cp1251").ljust(11, b"\0")
        head = b"ID3\3\0\0" + bytes([0, 0, 0, len(frame) + 10])
        song = self.open("o.mp3", head + frame + bytes(10) + sound)
        self.assertEqual(song.title, "Перемены")

    def test_garbage_around(self) -> None:
        data = media("g.mp3", "-c:a", "libmp3lame", "-b:a", "128k", "-write_xing", "0", "-id3v2_version", "0", seconds=2)
        wanted = reference(data, "g.mp3", 2)
        song, out = self.whole("g.mp3", b"\xff\xfb\x00\xff\xe0 garbage \xff\xfb\x90\x00 more" * 5 + data)
        self.assertAlmostEqual(song.length, 2000, delta=60)
        size = min(len(out), len(wanted))
        self.assertGreater(size, 80000)
        self.assertLess(np.abs(out[:size] - wanted[:size]).max(), 4e-6)
        middle = len(data) // 2
        _, out = self.whole("g.mp3", data[:middle] + b"\0" * 3000 + data[middle + 100:])   # дыра посреди песни: играем дальше
        self.assertGreater(len(out), 78000)
        self.assertLess(np.abs(out[:30000] - wanted[:30000]).max(), 4e-6)
        self.assertLess(np.abs(out).max(), 2)

    def test_seek(self) -> None:
        for args in (("-b:a", "128k"), ("-q:a", "4")):
            data = media("s.mp3", "-c:a", "libmp3lame", *args, seconds=20)
            wanted = reference(data, "s.mp3", 2)
            song = self.open("s.mp3", data)
            for ms in (15000, 3000, 11500):       # 9–10 с — тишина, там сравнивать не с чем
                at = self.do("SEEK", song.number, ms)[0][0]
                out = self.samples(song, self.read(song, 200000))
                # Куда попали на самом деле, находим сравнением: точного места у MP3 не бывает.
                probe = out[4000:12000, 0]
                span = wanted[max(0, at * 44100 // 1000 - 22050):at * 44100 // 1000 + 44100, 0]
                errors = [np.abs(span[shift + 4000:shift + 4000 + 8000:16] - probe[::16]).max() for shift in range(0, len(span) - 12000)]
                found = int(np.argmin(errors))
                self.assertLess(errors[found], 1e-5, (args, ms))
                self.assertLess(abs(found - 22050), 13230, (args, ms))                  # не дальше 0,3 с от названного
            self.do("SEEK", song.number, 0)
            self.assertLess(np.abs(self.samples(song, self.read(song, 400000)) - wanted[:50000]).max(), 4e-6)

    def test_spoiled(self) -> None:
        good = media("b.mp3", "-c:a", "libmp3lame", "-b:a", "128k", seconds=1)
        noise = np.random.default_rng(9)
        for _ in range(25):
            bad = bytearray(good)
            for place in noise.integers(0, len(bad), 60):
                bad[place] = noise.integers(0, 256)
            try:
                self.whole("b.mp3", bytes(bad))
            except Exception as why:
                self.assertIn("OS_E_BAD_VALUE", repr(why))
        self.assertEqual(self.refused("b.mp3", noise.bytes(20000)), "OS_E_BAD_VALUE")


if __name__ == "__main__":
    unittest.main()
