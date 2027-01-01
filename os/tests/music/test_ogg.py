"""Модуль ogg против ffmpeg: тот же звук с точностью до ошибки округления."""
import base64
import struct
import unittest

from bench import F32, MONO, MusicTest, ffmpeg, media, np, reference


def vorbis(name: str, *args, **more) -> bytes:
    return media(name, "-c:a", "libvorbis", *args, **more)


def pages(data: bytes):
    """Страницы файла: начало, конец."""
    at = 0
    while at < len(data):
        parts = data[at + 26]
        end = at + 27 + parts + sum(data[at + 27:at + 27 + parts])
        yield at, end
        at = end


def summed(page: bytes) -> bytes:
    """Страница с правильной контрольной суммой."""
    page = bytearray(page)
    page[22:26] = bytes(4)
    total = 0
    for byte in page:
        total ^= byte << 24
        for _ in range(8):
            total = (total << 1 ^ (0x04C11DB7 if total >> 31 else 0)) & 0xFFFFFFFF
    page[22:26] = total.to_bytes(4, "little")
    return bytes(page)


class OggTest(MusicTest):
    MODULES = ("ogg",)

    def same(self, data: bytes, name: str, channels: int, rate: int = 44100) -> tuple:
        song, out = self.whole(name, data)
        wanted = reference(data, name, channels)
        self.assertEqual((song.format, song.rate, song.sample, song.channels), ("ogg", rate, F32 | (MONO if channels == 1 else 0), channels))
        self.assertEqual(len(out), len(wanted))
        self.assertLess(np.abs(out - wanted).max(), 4e-6)
        self.assertAlmostEqual(song.length, len(wanted) * 1000 / rate, delta=2)
        return song, wanted

    def test_qualities(self) -> None:
        for quality in ("-1", "2", "5", "10"):
            self.same(vorbis("q.ogg", "-q:a", quality), "q.ogg", 2)

    def test_rates_and_channels(self) -> None:
        for rate, channels in ((8000, 1), (11025, 2), (22050, 2), (48000, 1), (96000, 2)):
            self.same(vorbis("r.ogg", rate=rate, channels=channels, seconds=1.5), "r.ogg", channels, rate)

    def test_many_channels(self) -> None:
        data = vorbis("six.ogg", channels=6, seconds=1)
        song, out = self.whole("six.ogg", data)
        six = reference(data, "six.ogg", 6)
        half = 0.707
        wanted = np.stack([six[:, 0] + half * (six[:, 2] + six[:, 4]), six[:, 1] + half * (six[:, 2] + six[:, 5])], axis=1) / (1 + 2 * half)
        self.assertEqual((song.channels, len(out)), (6, len(wanted)))
        self.assertLess(np.abs(out - wanted).max(), 1e-5)

    def test_names_and_cover(self) -> None:
        art = ffmpeg("-f", "lavfi", "-i", "testsrc=s=300x300", "-frames:v", "1", "-f", "image2pipe", "-c:v", "png", "-")
        block = struct.pack(">II", 3, 9) + b"image/png" + struct.pack(">I", 0) + struct.pack(">4I", 300, 300, 24, 0) + struct.pack(">I", len(art)) + art
        data = vorbis("n.ogg", "-metadata", "title=Последний трамвай", "-metadata", "artist=Ёлка & Co", "-metadata", "album=Ночь", "-metadata", "date=2024-05-01",
                      "-metadata", "METADATA_BLOCK_PICTURE=" + base64.b64encode(block).decode(), seconds=1)
        song, _ = self.same(data, "n.ogg", 2)
        self.assertEqual((song.title, song.artist, song.album, song.year, song.picture), ("Последний трамвай", "Ёлка & Co", "Ночь", "2024", len(art)))
        song = self.open("n.ogg", data)
        self.assertEqual(self.do("PICTURE", song.number, 0, room=100000)[1], art)

    def test_seek_is_exact(self) -> None:
        data = vorbis("s.ogg", "-q:a", "5", seconds=30)
        wanted = reference(data, "s.ogg", 2)
        song = self.open("s.ogg", data)
        for ms in (15900, 3000, 12345, 17, 29500, 0):
            self.assertEqual(self.do("SEEK", song.number, ms)[0][0], ms)
            out = self.samples(song, self.read(song, 80000))
            at = ms * 44100 // 1000
            self.assertGreaterEqual(len(out), 9000, ms)
            self.assertLess(np.abs(out - wanted[at:at + len(out)]).max(), 4e-6, ms)

    def test_two_songs_in_one_file(self) -> None:
        first, second = vorbis("a.ogg", seconds=1), vorbis("b.ogg", "-q:a", "7", "-serial_offset", "77", seconds=1.5)
        song, out = self.whole("two.ogg", first + second)
        wanted = np.concatenate([reference(first, "a.ogg", 2), reference(second, "b.ogg", 2)])
        self.assertEqual(len(out), len(wanted))
        self.assertLess(np.abs(out - wanted).max(), 4e-6)

    def test_again_after_the_end(self) -> None:
        data = vorbis("e.ogg", seconds=1)
        song = self.open("e.ogg", data)
        whole = self.read(song)
        self.assertEqual(self.do("SEEK", song.number, 0)[0][0], 0)
        self.assertEqual(self.read(song), whole)

    def test_spoiled(self) -> None:
        good = vorbis("x.ogg", seconds=8)                                                   # страница — около секунды
        wanted = reference(good, "x.ogg", 2)
        begin, end = list(pages(good))[5]
        hole = bytearray(good)
        hole[begin + 300] ^= 0xFF                                                          # одна страница испорчена: сумма не сходится
        _, out = self.whole("x.ogg", bytes(hole))
        self.assertLess(len(out), len(wanted))
        self.assertGreater(len(out), len(wanted) * 0.8)
        self.assertLess(np.abs(out).max(), 1.5)
        self.assertLess(np.abs(out[-20000:] - wanted[-20000:]).max(), 4e-6)
        noise = np.random.default_rng(3)
        for turn in range(40):                                                             # сумма сходится, а содержимое — чепуха
            bad = bytearray(good)
            for begin, end in [page for page in list(pages(good))[:3 if turn % 2 else 8] if page[1] - page[0] > 90]:
                for place in noise.integers(begin + 60, end, 6):
                    bad[place] = noise.integers(0, 256)
                bad[begin:end] = summed(bad[begin:end])
            try:
                self.whole("x.ogg", bytes(bad))
            except Exception as why:
                self.assertIn("OS_E_", repr(why))
        self.assertEqual(self.refused("x.ogg", good[:3000]), "OS_E_BAD_VALUE")


if __name__ == "__main__":
    unittest.main()
