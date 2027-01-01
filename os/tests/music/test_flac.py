"""Модуль flac против ffmpeg: сжатие без потерь, поэтому каждый отсчёт обязан совпасть бит в бит."""
import time
import unittest
from concurrent.futures import ThreadPoolExecutor

from bench import ABI, CACHE, MONO, S16, S32, MusicTest, ffmpeg, media, np, os, reference


def flac(name: str, *args, bits: int = 16, **more) -> bytes:
    form = ("-sample_fmt", "s16") if bits == 16 else ("-sample_fmt", "s32", "-bits_per_raw_sample", str(bits), "-strict", "experimental")
    return media(name, "-c:a", "flac", *form, *args, **more)


class FlacTest(MusicTest):
    MODULES = ("flac",)

    def same(self, data: bytes, name: str, channels: int, bits: int) -> tuple:
        song, out = self.whole(name, data)
        self.assertEqual((song.format, song.sample, song.channels, song.bits), ("flac", (S16 if bits <= 16 else S32) | (MONO if channels == 1 else 0), channels, bits))
        wanted = reference(data, name, channels, "s16le" if bits <= 16 else "s32le")
        scale = 32768 if bits <= 16 else 2147483648
        self.assertEqual(len(out), len(wanted))
        self.assertTrue(np.array_equal(out, wanted / scale), (name, bits))
        self.assertAlmostEqual(song.length, len(wanted) * 1000 / song.rate, delta=1)
        return song, wanted

    def test_levels(self) -> None:
        for level in (0, 3, 5, 8, 12):
            self.same(flac("a.flac", "-compression_level", str(level), seconds=2), "a.flac", 2, 16)

    def test_bits_and_channels(self) -> None:
        for bits, channels, rate in ((16, 1, 22050), (24, 2, 96000), (24, 1, 48000), (32, 2, 44100), (32, 1, 44100)):
            self.same(flac("b.flac", bits=bits, channels=channels, rate=rate, seconds=1), "b.flac", channels, bits)

    def test_joint_kinds(self) -> None:
        for kind in ("indep", "left_side", "right_side", "mid_side"):
            for bits in (16, 24, 32):
                self.same(flac("j.flac", "-ch_mode", kind, bits=bits, seconds=0.5), "j.flac", 2, bits)

    def test_predictors(self) -> None:
        for args in (("-lpc_type", "none"), ("-lpc_type", "fixed"), ("-lpc_type", "cholesky", "-lpc_passes", "3"), ("-lpc_type", "levinson", "-max_prediction_order", "32", "-strict", "experimental"),
                     ("-frame_size", "192"), ("-frame_size", "4608"), ("-frame_size", "1000")):
            self.same(flac("p.flac", *args, seconds=0.7), "p.flac", 2, 16)

    def test_many_channels(self) -> None:
        data = flac("six.flac", channels=6, seconds=0.5)
        song, out = self.whole("six.flac", data)
        self.assertEqual((song.channels, out.shape[1]), (6, 2))
        six = reference(data, "six.flac", 6, "s16le") / 32768
        half = 0.707
        wanted = np.stack([six[:, 0] + half * (six[:, 2] + six[:, 4]), six[:, 1] + half * (six[:, 2] + six[:, 5])], axis=1) / (1 + 2 * half)
        self.assertLess(np.abs(out - wanted).max(), 1e-4)

    def test_names_and_cover(self) -> None:
        CACHE.mkdir(parents=True, exist_ok=True)
        art, draft = CACHE / f"art{os.getpid()}.png", CACHE / f"named{os.getpid()}.flac"
        art.write_bytes(ffmpeg("-f", "lavfi", "-i", "testsrc=s=80x80", "-frames:v", "1", "-f", "image2pipe", "-c:v", "png", "-"))
        self.addCleanup(art.unlink)
        ffmpeg("-f", "lavfi", "-i", "sine=440:d=1", "-i", art, "-map", "0", "-map", "1", "-c:v", "copy", "-c:a", "flac", "-disposition:v", "attached_pic", "-metadata:s:v", "comment=Cover (front)",
               "-metadata", "title=Последний трамвай", "-metadata", "artist=Ёлка & Co", "-metadata", "album=Ночь", "-metadata", "date=2024-05-01", "-y", draft)
        data = draft.read_bytes()
        draft.unlink()
        song = self.open("n.flac", data)
        self.assertEqual((song.title, song.artist, song.album, song.year), ("Последний трамвай", "Ёлка & Co", "Ночь", "2024"))
        self.assertEqual(self.do("PICTURE", song.number, 0, room=100000)[1], art.read_bytes())
        self.assertEqual(len(self.read(song)), 44100 * 2)

    def test_unknown_length(self) -> None:
        data = bytearray(flac("u.flac", seconds=2))
        at = data.index(b"fLaC") + 8 + 13
        data[at] &= 0xF0
        data[at + 1:at + 5] = bytes(4)
        song, out = self.whole("u.flac", bytes(data))
        self.assertEqual((song.length, len(out)), (2000, 88200))

    def test_seek_is_exact(self) -> None:
        data = flac("s.flac", seconds=20)
        wanted = reference(data, "s.flac", 2, "s16le") / 32768
        song = self.open("s.flac", data)
        for ms in (15000, 3000, 12345, 17, 19900, 0):
            self.assertEqual(self.do("SEEK", song.number, ms)[0][0], ms)
            out = self.samples(song, self.read(song, 40000))
            at = ms * 44100 // 1000
            self.assertGreaterEqual(len(out), 4000, ms)
            self.assertTrue(np.array_equal(out, wanted[at:at + len(out)]), ms)

    def quiet(self, name: str) -> int:
        """Подождать, пока файл перестанут читать; ответ — сколько его байтов уже взяли с диска."""
        size = lambda: sum(size for path, _, size in self.files.asked if path == name)  # noqa: E731
        before = -1
        while before != (before := size()):
            time.sleep(0.3)
        return before

    def test_reads_ahead(self) -> None:
        """Песню читают с диска наперёд (`modules/formats/src/ahead.rs`): диск, занятый другими, её не прерывает, а звук тот же до отсчёта."""
        data, name = flac("ahead.flac", seconds=24, rate=48000, bits=24), "/evo/ahead.flac"
        self.assertGreater(len(data), 2_500_000)
        song = self.open("ahead.flac", data)
        out = [self.read(song, 48000 * 8)]                                                   # секунда звука
        stock = self.quiet(name)
        self.assertTrue(1_000_000 < stock < 1_600_000, stock)                                  # мегабайт и то, что модуль уже разобрал
        modes = [mode for path, _, mode in self.files.read_modes if path == name]
        self.assertEqual(modes[0], ABI["FILES_READ_EXACT"])
        self.assertIn(ABI["FILES_READ_FAST"], modes)
        self.files.slow[name] = 2.0                                                          # диску не до нас
        start, seconds = time.monotonic(), 6
        out.append(self.read(song, 48000 * 8 * seconds))
        self.assertLess(time.monotonic() - start, 1.5)
        del self.files.slow[name]
        out.append(self.read(song))
        wanted = reference(data, "ahead.flac", 2, "s32le") / 2147483648
        self.assertTrue(np.array_equal(self.samples(song, b"".join(out)), wanted))
        self.assertEqual(sum(size for path, _, size in self.files.asked if path == name), len(data) + ABI["FORMATS_HEAD"])  # каждый байт взяли с диска один раз, а начало — ещё и чтобы узнать формат
        ret, _ = self.do("SEEK", song.number, 10_000, room=1000, timeout=60000)               # запас с прежнего места не годится
        at = ret[0] * 48
        self.assertTrue(np.array_equal(self.samples(song, self.read(song, 48000 * 8)), wanted[at:at + 48000]))
        self.close(song)
        for _ in range(40):                                                                  # песню закрыли — запас её файл не держит
            if not self.files.open_files:
                break
            time.sleep(0.1)
        self.assertFalse(self.files.open_files)

    def test_others_go_first(self) -> None:
        """Пока диска ждут другие, наперёд читаем только самое нужное: обложка и теги появятся раньше."""
        data, name = flac("ahead.flac", seconds=24, rate=48000, bits=24), "/evo/ahead.flac"
        other = flac("b.flac", seconds=2)
        self.files.slow["/evo/b.flac"] = 1.5
        with ThreadPoolExecutor(1) as pool:
            looks = pool.submit(self.open, "b.flac", other, "ABOUT")
            time.sleep(0.2)
            song = self.open("ahead.flac", data)
            self.read(song, 48000 * 8)
            stock = self.quiet(name)
            self.assertFalse(looks.done())
            self.assertLess(stock, 700_000)
            looks.result()
        self.read(song, 48000 * 2)
        self.assertGreater(self.quiet(name), 1_000_000)                                      # диск свободен — теперь можно
        self.close(song)

    def test_spoiled(self) -> None:
        good = flac("x.flac", seconds=2)
        wanted = reference(good, "x.flac", 2, "s16le") / 32768
        hole = bytearray(good)
        middle = len(good) // 2
        hole[middle:middle + 40] = bytes(40)
        _, out = self.whole("x.flac", bytes(hole))
        self.assertEqual(len(out), len(wanted))                                              # песня не сдвинулась
        wrong = np.flatnonzero((out != wanted).any(axis=1))
        self.assertLess(wrong[-1] - wrong[0], 4096 * 2 + 2)
        self.assertEqual(np.abs(out[wrong[0]:wrong[0] + 1000]).max(), 0)                       # вместо испорченного — тишина
        noise = np.random.default_rng(3)
        for _ in range(25):
            bad = bytearray(good)
            for place in noise.integers(0, len(bad) if _ % 2 else 400, 20):
                bad[place] = noise.integers(0, 256)
            try:
                self.whole("x.flac", bytes(bad))
            except Exception as why:
                self.assertIn("OS_E_BAD_VALUE", repr(why))
        self.assertEqual(self.refused("x.flac", b"fLaC" + noise.bytes(20000)), "OS_E_BAD_VALUE")


if __name__ == "__main__":
    unittest.main()
