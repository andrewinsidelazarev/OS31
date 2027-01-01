"""Звук без потерь в M4A (ALAC) против ffmpeg: обязан совпасть до последнего бита. И файлы M4A, разложенные кусками."""
import struct
import unittest

from bench import MONO, S16, S32, MusicTest, media, np, reference

KINDS = {16: ("s16p", S16, "s16le"), 24: ("s32p", S32, "s32le")}


def lossless(name: str = "a.m4a", *args, bits: int = 16, **how) -> bytes:
    return media(name, "-c:a", "alac", "-sample_fmt", KINDS[bits][0], *args, **how)


class AlacTest(MusicTest):
    MODULES = ("aac",)

    def same(self, data: bytes, bits: int = 16, channels: int = 2, rate: int = 44100) -> tuple:
        song, out = self.whole("a.m4a", data)
        self.assertEqual((song.format, song.chip, song.sample, song.channels, song.bits, song.rate),
                         ("m4a", "ALAC", KINDS[bits][1] | (MONO if channels == 1 else 0), channels, bits, rate))
        wanted = reference(data, "a.m4a", channels, KINDS[bits][2])
        self.assertEqual(len(out), len(wanted))
        self.assertTrue(np.array_equal(out, wanted / (32768 if bits == 16 else 2147483648)))
        return song, out

    def test_bits_channels_rates(self) -> None:
        for bits, channels, rate in ((16, 2, 44100), (16, 1, 22050), (24, 2, 96000), (24, 1, 48000), (24, 2, 192000)):
            song, _ = self.same(lossless(bits=bits, channels=channels, rate=rate, seconds=1.3), bits, channels, rate)
            self.assertAlmostEqual(song.length, 1300, delta=1)

    def test_weights(self) -> None:
        """Разное число весов: кодер пишет от четырёх до тридцати, у четырёх и восьми разборщик свой."""
        for few, many in ((1, 1), (4, 4), (8, 8), (15, 15), (30, 30), (1, 30)):
            self.same(lossless("a.m4a", "-min_prediction_order", few, "-max_prediction_order", many, seconds=1))

    def test_plain_blocks(self) -> None:
        """Кодер без сжатия кладёт отсчёты как есть; тишина — одна длинная череда нулей."""
        self.same(lossless("a.m4a", "-compression_level", 0, seconds=1))
        self.same(lossless("a.m4a", "-af", "volume=0", seconds=1))

    def test_many_channels(self) -> None:
        """Каналы в ALAC стоят по-своему: центр первым, низкие частоты последними."""
        data = lossless(channels=6, seconds=0.5)
        song, out = self.whole("a.m4a", data)
        self.assertEqual((song.channels, out.shape[1]), (6, 2))
        six = reference(data, "a.m4a", 6, "s16le") / 32768
        wanted = np.stack([six[:, 0] + 0.707 * (six[:, 2] + six[:, 4]), six[:, 1] + 0.707 * (six[:, 2] + six[:, 5])], axis=1) / 2.414
        self.assertLess(np.abs(out - wanted).max(), 1e-4)

    def test_seek(self) -> None:
        data = lossless(seconds=8)
        song, whole = self.whole("a.m4a", data)
        song = self.open("a.m4a", data)
        for ms in (5000, 3333, 7990, 0, 10, 93, 7777):
            self.assertEqual(self.do("SEEK", song.number, ms)[0][0], ms)
            at = ms * 44100 // 1000
            out = self.samples(song, self.read(song, 40000))
            self.assertGreaterEqual(len(out), min(4000, len(whole) - at), ms)
            self.assertTrue(np.array_equal(out, whole[at:at + len(out)]), ms)

    def test_pieces(self) -> None:
        """Файл кусками: у каждого своё оглавление. Так отдают музыку сайты, и место звука в нём считают двумя способами."""
        for codec in ("alac", "aac"):
            for flags in ("empty_moov", "empty_moov+default_base_moof", "dash"):
                data = media("p.m4a", "-c:a", codec, "-movflags", flags, "-frag_duration", 700000, seconds=6)
                self.assertGreater(data.count(b"moof"), 5, flags)
                song, out = self.whole("p.m4a", data)
                wanted = reference(data, "p.m4a", 2)
                self.assertAlmostEqual(song.length, 6000, delta=100)
                size = min(len(wanted), len(out))
                self.assertGreater(size, 6 * 44100 - 1100, (codec, flags))
                self.assertLess(np.abs(out[:size] - wanted[:size]).max(), 1e-5, (codec, flags))
                song = self.open("p.m4a", data)
                for ms in (4000, 100, 2500):
                    self.do("SEEK", song.number, ms)
                    piece = self.samples(song, self.read(song, 60000))
                    at = ms * 44100 // 1000
                    self.assertLess(np.abs(piece - wanted[at:at + len(piece)]).max(), 1e-5, (codec, flags, ms))
                self.close(song)

    def test_spoiled(self) -> None:
        noise = np.random.default_rng(9)
        good = [lossless(seconds=1), lossless(bits=24, channels=1, rate=48000, seconds=1), media("p.m4a", "-c:a", "alac", "-movflags", "empty_moov", "-frag_duration", 300000, seconds=1)]
        for number in range(60):
            bad = bytearray(good[number % 3])
            for place in noise.integers(0, len(bad), 20):
                bad[place] = noise.integers(0, 256)
            if number % 2:                                                              # портим само оглавление
                table = bad.find(b"moof" if number % 3 == 2 else b"stbl")
                for place in noise.integers(table, table + 600, 6):
                    bad[min(place, len(bad) - 1)] = noise.integers(0, 256)
            try:
                self.assertTrue(np.isfinite(self.whole("a.m4a", bytes(bad))[1]).all())
            except Exception as why:
                self.assertRegex(repr(why), "OS_E_(BAD_VALUE|NO_OPERATION|NO_MEMORY)")

    def test_not_ours(self) -> None:
        """В M4A бывает и другой звук: отказ честный, а не шум."""
        data = bytearray(lossless(seconds=0.5))
        for _ in range(2):
            at = data.index(b"alac")
            data[at:at + 4] = b"ac-3"
        self.assertEqual(self.refused("l.m4a", bytes(data)), "OS_E_NO_OPERATION")
        data = bytearray(lossless(seconds=0.5))
        at = data.rindex(b"alac") + 8
        self.assertEqual(struct.unpack(">I", data[at:at + 4])[0], 4096)
        data[at + 5] = 12                                                               # битов в отсчёте — столько не бывает
        self.assertEqual(self.refused("l.m4a", bytes(data)), "OS_E_NO_OPERATION")


if __name__ == "__main__":
    unittest.main()
