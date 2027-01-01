"""Модуль wav: WAV и AIFF против ffmpeg. Звук без потерь обязан совпасть бит в бит."""
import struct
import unittest

from bench import MONO, S16, S32, F32, MusicTest, media, np, reference


class WavTest(MusicTest):
    MODULES = ("wav",)

    def same(self, name: str, *args, form: str, sample: int, rate: int = 44100, channels: int = 2) -> None:
        data = media(name, *args, seconds=1.3, rate=rate, channels=channels)
        song, out = self.whole(name, data)
        self.assertEqual((song.rate, song.sample, song.channels), (rate, sample | (MONO if channels == 1 else 0), channels), name)
        raw = {"s16le": 32768, "s32le": 2147483648, "f32le": 1}[form]
        wanted = reference(data, name, channels, form) / raw
        self.assertEqual(len(out), len(wanted), (name, args))
        self.assertTrue(np.array_equal(out, wanted), (name, args, np.abs(out - wanted).max()))
        self.assertAlmostEqual(song.length, 1300, delta=2)

    def test_whole_numbers(self) -> None:
        for name in ("a.wav", "a.aiff"):
            for codec, form, sample in (("s16", "s16le", S16), ("s24", "s32le", S32), ("s32", "s32le", S32)):
                self.same(name, "-c:a", f"pcm_{codec}{'le' if name == 'a.wav' else 'be'}", form=form, sample=sample)
        self.same("b.wav", "-c:a", "pcm_u8", form="s16le", sample=S16)
        self.same("b.aiff", "-c:a", "pcm_s8", form="s16le", sample=S16, channels=1)

    def test_other_records(self) -> None:
        self.same("f.wav", "-c:a", "pcm_f32le", form="f32le", sample=F32, rate=96000)
        self.same("d.wav", "-c:a", "pcm_f64le", form="f32le", sample=F32)
        self.same("f.aiff", "-c:a", "pcm_f32be", form="f32le", sample=F32)
        for law in ("alaw", "mulaw"):
            self.same(f"{law}.wav", "-c:a", f"pcm_{law}", form="s16le", sample=S16, rate=8000, channels=1)

    def test_adpcm(self) -> None:
        for codec in ("adpcm_ima_wav", "adpcm_ms"):
            for channels in (1, 2):
                name = f"{codec}{channels}.wav"
                data = media(name, "-c:a", codec, seconds=1.3, rate=22050, channels=channels)
                song, out = self.whole(name, data)
                wanted = reference(data, name, channels, "s16le") / 32768
                self.assertEqual(song.sample & 0xFF, S16)
                self.assertGreater(len(out), len(wanted) - 4096, name)
                size = min(len(out), len(wanted))
                self.assertTrue(np.array_equal(out[:size], wanted[:size]), (name, np.abs(out[:size] - wanted[:size]).max()))

    def test_six_channels_become_two(self) -> None:
        data = media("six.wav", "-c:a", "pcm_s16le", seconds=1, channels=6)
        song, out = self.whole("six.wav", data)
        six = reference(data, "six.wav", 6, "s16le") / 32768
        wanted = np.stack([six[:, 0] + 0.707 * (six[:, 2] + six[:, 4]), six[:, 1] + 0.707 * (six[:, 2] + six[:, 5])], axis=1) / 2.414
        self.assertEqual((song.channels, song.sample), (6, S16))
        self.assertLess(np.abs(out - wanted).max(), 1e-4)

    def test_names(self) -> None:
        names = ("-metadata", "title=Прогулка", "-metadata", "artist=Кто-то", "-metadata", "album=Лето", "-metadata", "date=2026-07-01")
        song = self.open("n.wav", media("n.wav", *names, seconds=0.2))
        self.assertEqual((song.title, song.artist, song.album, song.year, song.format, song.name, song.bits), ("Прогулка", "Кто-то", "Лето", "2026", "wav", "WAV", 16))
        song = self.open("n.aiff", media("n.aiff", "-write_id3v2", "1", *names, seconds=0.2))
        self.assertEqual((song.title, song.artist, song.album, song.format), ("Прогулка", "Кто-то", "Лето", "aiff"))

    def test_id3_and_cover(self) -> None:
        """Подпись ID3 с обложкой — отдельным куском, до звука или после: так её кладут программы записи."""
        plain = media("n.wav", seconds=0.2)
        frame = lambda name, body: name + len(body).to_bytes(4, "big") + b"\0\0" + body
        art = b"\xff\xd8" + bytes(range(256)) * 9
        tag = b"".join((frame(b"TIT2", b"\1" + "Почти".encode("utf-16")), frame(b"TPE1", b"\1" + "Внутри".encode("utf-16")),
                        frame(b"APIC", b"\0image/jpeg\0\3cover.jpg\0" + art)))
        size = len(tag)
        tag = b"ID3\3\0\0" + bytes(size >> shift & 127 for shift in (21, 14, 7, 0)) + tag
        for name in (b"id3 ", b"ID3 "):
            part = name + len(tag).to_bytes(4, "little") + tag + b"\0" * (len(tag) & 1)
            for data in (plain[:12] + part + plain[12:], plain + part):
                song = self.open("n.wav", data)
                self.assertEqual((song.title, song.artist, song.picture), ("Почти", "Внутри", len(art)))
                self.assertEqual(self.do("PICTURE", song.number, 0, room=10000)[1], art)
                self.assertGreater(len(self.read(song)), 30000)
                self.assertEqual(self.open("n.wav", data, mode="ABOUT").picture, len(art))

    def test_named_by_the_file(self) -> None:
        """Подписей внутри нет: исполнитель и название — из имени файла."""
        plain = media("n.wav", seconds=0.2)
        for name, artist, title in (("Внутри - Весна (mastered).wav", "Внутри", "Весна (mastered)"), ("01 - Внутри_и_Сезон - Быль.wav", "Внутри и Сезон", "Быль"),
                                    ("Весна.wav", "", ""), ("07 - Весна.wav", "", ""), ("Весна - копия.wav", "", ""), ("Весна - Copy (2).wav", "", "")):
            song = self.open(name, plain)
            self.assertEqual((song.artist, song.title), (artist, title), name)
        self.assertEqual(self.open("А - Б.wav", media("n.wav", "-metadata", "title=Своё", seconds=0.2)).title, "Своё")

    def test_seek(self) -> None:
        data = media("s.wav", seconds=3)
        song = self.open("s.wav", data)
        wanted = reference(data, "s.wav", 2, "s16le") / 32768
        self.read(song, 50000)
        for ms in (2500, 0, 1234, 2999):
            at = self.do("SEEK", song.number, ms)[0][0]
            self.assertAlmostEqual(at, ms, delta=1)
            out = self.samples(song, self.read(song, 40000))
            begin = ms * 44100 // 1000
            self.assertTrue(np.array_equal(out, wanted[begin:begin + len(out)]), ms)
        self.read(song)                                                                 # дошли до конца — и всё равно можно вернуться
        self.assertEqual(self.do("READ", song.number, room=1000)[0][0], 0)
        self.do("SEEK", song.number, 0)
        self.assertTrue(np.array_equal(self.samples(song, self.read(song)), wanted))

    def test_bad_files(self) -> None:
        good = media("g.wav", seconds=0.5)
        self.assertEqual(self.refused("x.wav", good[:20]), "OS_E_BAD_VALUE")
        self.assertEqual(self.refused("x.wav", good[:22] + b"\0\0" + good[24:]), "OS_E_BAD_VALUE")   # ни одного канала
        self.assertEqual(self.refused("x.wav", b"RIFF" + struct.pack("<I", 4) + b"WAVE"), "OS_E_BAD_VALUE")
        self.assertEqual(self.refused("x.bin", b"\1\2\3\4" * 100), "OS_E_BAD_VALUE")
        cut, _ = self.whole("x.wav", good[:-10001])                                     # оборван посреди отсчёта: играем, что есть
        self.assertAlmostEqual(cut.length, 500 - 10000 / 176.4, delta=2)
        noise = np.random.default_rng(5)
        for _ in range(30):                                                             # испорченный как попало: отказ или звук, но не поломка
            bad = bytearray(good[:3000])
            for place in noise.integers(4, 60, 5):
                bad[place] = noise.integers(0, 256)
            try:
                self.whole("x.wav", bytes(bad))
            except Exception as why:
                self.assertIn("OS_E_", repr(why) + str(getattr(why, "status", "")) + "OS_E_")


if __name__ == "__main__":
    unittest.main()
