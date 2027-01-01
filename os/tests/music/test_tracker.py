"""Модуль tracker: трекерные песни MOD, S3M, XM и IT.

Правильно ли песня звучит, решает библиотека libxmp-lite, с которой модуль переписан: случайные песни из `tunes.py` и тысячи настоящих
сыграны обоими, и отсчёты совпали. Самой библиотеки в репозитории нет, поэтому здесь лежат ОТПЕЧАТКИ того совпавшего звука — `tunes.json`:
по нескольку чисел на песню, которые меняются от любого изменившегося отсчёта. Новые отпечатки (после сверки с эталоном!):

  python test_tracker.py --new
"""
import random
import struct
import sys
import time
import unittest
from concurrent.futures import ThreadPoolExecutor

import tunes
from bench import ABI, F32, HERE, LEVELS, PrintsTest, error, np, renew
from host import PROGRAM, Client, OsError

RATE = 44100
C2 = 428                                                                               # период ноты «до» второй октавы ProTracker
CLOCK = 7093789.2 / 2                                                                  # такты Paula у PAL-Амиги


def song(patterns: list, orders: list, tag: bytes = b"M.K.", title: str = "Song", tempo: int = 0) -> bytes:
    """MOD из одного инструмента — синус в 32 отсчёта, повтор без конца. Узор — словарь {(строка, дорожка): (период, эффект, значение)}."""
    tone = bytes(int(100 * np.sin(2 * np.pi * i / 32)) & 255 for i in range(32))
    kinds = 31 if tag else 15
    out = tunes.text(title, 20) + tunes.text("sine", 22) + struct.pack(">HBBHH", 16, 0, 64, 0, 16) + (bytes(22) + struct.pack(">HBBHH", 0, 0, 0, 0, 1)) * (kinds - 1)
    out += bytes([len(orders), 127 if tag else 120]) + bytes(orders).ljust(128, b"\0") + tag
    for pattern in patterns:
        for row in range(64):
            for track in range(4):
                period, effect, value = pattern.get((row, track), (0, 0, 0))
                out += bytes((period >> 8, period & 255, (16 if period else 0) | effect, value))
    return out + tone


def loudest(sound: np.ndarray) -> float:
    """Самая громкая частота, Гц."""
    power = np.abs(np.fft.rfft(sound * np.hanning(len(sound))))
    return int(power.argmax()) * RATE / len(sound)


class TrackerTest(PrintsTest):
    MODULES = ("tracker",)
    PRINTS = HERE / "tunes.json"
    MAKERS = tunes.MAKERS
    SEEDS = {"mod": range(10), "s3m": range(10), "xm": range(10), "it": range(16)}

    def test_mod(self) -> None:
        self.same("mod")

    def test_s3m(self) -> None:
        self.same("s3m")

    def test_xm(self) -> None:
        self.same("xm")

    def test_it(self) -> None:
        self.same("it")

    def test_note_and_place(self) -> None:
        """Нота звучит на своей высоте, первая дорожка — слева, вторая — справа, как у Амиги; песня длится сколько написано."""
        notes = {(0, 0): (C2, 0, 0), (32, 0): (C2 // 2, 0, 0), (0, 1): (320, 0, 0)}
        one, sound = self.whole("a.mod", song([notes], [0]))
        self.assertEqual((one.length, one.rate, one.sample, one.channels, one.voices, one.songs), (7680, RATE, F32, 2, 4, 1))
        self.assertAlmostEqual(len(sound) / RATE, 7.68, delta=.03)                       # 64 строки по 6 тиков по 20 мс
        first, second = sound[2000:150000], sound[172000:320000]
        self.assertAlmostEqual(loudest(first[:, 0]), CLOCK / C2 / 32, delta=.5)
        self.assertAlmostEqual(loudest(second[:, 0]), CLOCK / (C2 // 2) / 32, delta=.5)
        self.assertAlmostEqual(loudest(first[:, 1]), CLOCK / C2 * 2 ** (5 / 12) / 32, delta=.5)       # период 320 — нота «фа»
        self.assertGreater(np.abs(sound).max(), .1)
        self.assertLessEqual(np.abs(sound).max(), 1)

    def test_card(self) -> None:
        """Что о песне узнаёт проигрыватель и что — библиотека, которой звук не нужен."""
        data = song([{(0, 0): (C2, 0, 0)}], [0, 0], title="Лето")
        for mode in ("PCM", "ABOUT"):
            one = self.open("b.mod", data, mode=mode)
            self.assertEqual((one.number > 0, one.title, one.length, one.instruments, one.voices), (mode == "PCM", "Лето", 15360, 31, 4))
            self.assertTrue(one.chip and one.name)
        for kind, make in tunes.MAKERS.items():
            one = self.open(f"c.{kind}", make(3), mode="ABOUT")
            self.assertIn("роверка 3", one.title)
        one = self.open("b.mod", data, mode="CHIPS", cards=ABI["EVO_CARD_AY"])
        self.assertEqual((one.sample, one.cards), (F32, ABI["EVO_CARD_GS"]))             # нужной карты нет — обычный звук

    def played(self, name: str, data: bytes, **more) -> tuple:
        """Вся песня и громкость дорожек по времени."""
        one, out, levels = self.open(name, data, **more), b"", []
        while (piece := self.do("READ", one.number, room=16384, timeout=60000))[0][0]:   # громкости ждут недолго: забираем их после каждого куска
            out += piece[1][:piece[0][0]]
            while (got := self.do("LEVELS", one.number, room=LEVELS.size * 64))[0][0]:
                levels += [(at, voices[:count]) for at, count, voices in LEVELS.iter_unpack(got[1])]
        return one, out, levels

    def test_general_sound(self) -> None:
        """Карте идёт сам файл, потом — откуда играть и сколько песня длится. Громкость дорожек — та же, что без карты, миг в миг."""
        data = tunes.even_mod(3)
        one, items, levels = self.played("a.mod", data, mode="CHIPS", cards=ABI["EVO_CARD_GS"])
        self.assertEqual((one.sample, one.rate, one.step, one.cards, one.length, one.voices), (0, 1_000_000, 20_000, ABI["EVO_CARD_GS"], 23040, 4))
        items = [(items[at], items[at + 1:at + 4]) for at in range(0, len(items), 4)]
        count = -(-len(data) // 3)
        self.assertEqual(items[0], (ABI["SOUND_GS_SIZE"], len(data).to_bytes(3, "little")))
        self.assertEqual({kind for kind, _ in items[1:count + 1]}, {ABI["SOUND_GS_FILE"]})
        self.assertEqual(b"".join(three for _, three in items[1:count + 1])[:len(data)], data)
        self.assertEqual(items[count + 1], (ABI["SOUND_GS_PLAY"], bytes((0, 6, 125))))
        self.assertEqual({kind for kind, _ in items[count + 2:]}, {ABI["SOUND_WAIT"]})
        self.assertEqual(sum(int.from_bytes(three, "little") for _, three in items[count + 2:]), 23_040_000)
        _, _, usual = self.played("a.mod", data)
        self.assertEqual(len(levels), 3 * 64 * 6)
        self.assertEqual([voices for _, voices in levels], [voices for _, voices in usual])
        self.assertLess(max(abs(a - b) for (a, _), (b, _) in zip(levels, usual)), 3)
        self.assertGreater(min(max(voices[track] for _, voices in levels) for track in range(4)), 40)

    def test_general_sound_seek(self) -> None:
        one = self.open("a.mod", tunes.even_mod(4), mode="CHIPS", cards=ABI["EVO_CARD_GS"])
        play = lambda raw: [(raw[at + 1:at + 4], at) for at in range(0, len(raw), 4) if raw[at] == ABI["SOUND_GS_PLAY"]]
        self.read(one, 400)
        # Файл ещё не прочитан: он придёт сначала. Прочитан — больше не придёт.
        for ms, place, files in ((20000, 2, True), (7000, 0, False), (30000, 3, False)):
            self.assertEqual(self.do("SEEK", one.number, ms)[0][0], place * 7680)
            raw = self.read(one, 1 << 20) if files else self.read(one, 4000)
            self.assertEqual(ABI["SOUND_GS_SIZE"] == raw[0], files)
            ((where, at),) = play(raw)
            self.assertEqual((where, at > 0), (bytes((place, 6, 125)), files))

    def test_not_for_general_sound(self) -> None:
        """С чужой меткой, шестью дорожками или пятнадцатью инструментами карта виснет."""
        good = tunes.even_mod(2)
        for number, data in enumerate((good[:1080] + b"N.T." + good[1084:], good[:1080] + b"M&K!" + good[1084:], tunes.mod(2, 6), song([{}], [0], tag=b""), tunes.xm(1))):
            one = self.open(f"{number}.{'xm' if number == 4 else 'mod'}", data, mode="CHIPS", cards=ABI["EVO_CARD_GS"])
            self.assertEqual((one.sample, one.cards), (F32, 0))
            self.close(one)

    def test_old_kinds(self) -> None:
        """MOD первых трекеров: 15 инструментов и никакой подписи. Узнать такой можно только по имени."""
        one, sound = self.whole("d.mod", song([{(0, 0): (C2, 0, 0)}], [0], tag=b""))
        self.assertEqual((one.length, one.instruments), (7680, 15))
        self.assertAlmostEqual(loudest(sound[2000:200000, 0]), CLOCK / C2 / 32, delta=.5)
        for tag, voices in ((b"M!K!", 4), (b"FLT4", 4), (b"4CHN", 4)):
            self.assertEqual(self.open("e.mod", song([{}], [0], tag=tag), mode="ABOUT").voices, voices)

    def test_seek(self) -> None:
        """С любого места песня звучит так же, как если бы до него доиграли."""
        steps = [428, 404, 381, 360, 339, 320, 302, 285]
        patterns = [{(row, track): (steps[(row + track + p) % 8], 0, 0) for row in range(0, 64, 2) for track in range(4)} for p in range(3)]
        data = song(patterns, [0, 1, 2, 1])
        _, wanted = self.whole("f.mod", data)
        one = self.open("f.mod", data)
        for ms in (20000, 3000, 9999, 30000, 0):
            at = self.do("SEEK", one.number, ms)[0][0]
            self.assertAlmostEqual(at, ms, delta=21)
            sound = self.samples(one, self.read(one, RATE * 8 // 2))
            frame = round(at * RATE / 1000)
            there = wanted[frame:frame + len(sound)]
            tail = slice(RATE // 4, len(there))                                          # к этому времени все ноты начаты заново
            self.assertLess(np.abs(sound[tail] - there[tail]).max(), 1e-4, ms)

    def test_songs(self) -> None:
        """Две песни в одном файле: каждая ходит по кругу и другую не задевает."""
        data = song([{(0, 0): (C2, 0, 0), (63, 3): (0, 11, 0)}, {(0, 0): (C2 // 2, 0, 0), (63, 3): (0, 11, 1)}], [0, 1])
        one = self.open("g.mod", data)
        self.assertEqual((one.songs, one.song, one.length), (2, 0, 7680))
        low = self.samples(one, self.read(one))
        two = self.open("g.mod", data, song=1)
        self.assertEqual((two.songs, two.song, two.length), (2, 1, 7680))
        high = self.samples(two, self.read(two))
        self.assertAlmostEqual(loudest(high[2000:200000, 0]) / loudest(low[2000:200000, 0]), 2, delta=.01)
        self.do("SONG", one.number, 1, room=1000)
        again = self.samples(one, self.read(one))
        self.assertTrue(np.array_equal(again, high))
        self.assertEqual(self.refused("g.mod", data, song=2), "OS_E_NOT_FOUND")

    def test_slow_disk(self) -> None:
        """Другую песню открывают с медленного диска, а эта звучит дальше: служба ждёт диска не сама (`modules/formats/src/reader.rs`)."""
        data = song([{(0, 0): (C2, 0, 0)}], [0] * 30)
        one = self.open("a.mod", data)
        self.files.slow["/evo/b.mod"] = 0.5
        for mode in ("ABOUT", "PCM"):                                                   # заглянуть в песню и открыть её, чтобы играть
            with ThreadPoolExecutor(1) as pool:
                other, longest = pool.submit(self.open, "b.mod", data, mode), 0.0
                while not other.done():
                    start = time.monotonic()
                    self.assertEqual(len(self.read(one, 4096)), 4096)
                    longest = max(longest, time.monotonic() - start)
                    time.sleep(0.01)
                if (ready := other.result()).number:                                    # заглянули — закрывать нечего
                    self.close(ready)
            self.assertLess(longest, 0.3, mode)

    def test_share(self) -> None:
        """Пока большая песня читается, программа узнаёт, какая доля уже прочитана: она растёт до конца файла, а чужих и закрытых песен не видно."""
        link = self.app.open("music")                                                   # как у плеера: первая связь ждёт ответа на OPEN
        ask = lambda name: self.app.call(link, ABI["MUSIC_SHARE"], data=f"/evo/{name}".encode())[0][0]
        data = tunes.big_xm(bytes(600_000))
        self.files.files["/evo/big.xm"], self.files.slow["/evo/big.xm"] = data, 0.05
        for name in ("big.xm", "", "other.xm"):
            with self.assertRaises(OsError) as caught:
                ask(name)
            self.assertEqual(error(caught), "OS_E_NOT_FOUND", name)
        seen = []
        with ThreadPoolExecutor(1) as pool:
            song = pool.submit(self.open, "big.xm", data)
            while not song.done():
                try:
                    seen.append(ask("big.xm"))
                except OsError:
                    self.assertFalse(seen)                                              # файл ещё открывают
                time.sleep(0.01)
        self.assertEqual(seen, sorted(seen))
        self.assertGreater(len(set(seen)), 5)
        self.assertLess(seen[0], 300)
        self.assertGreater(max(seen), 850)
        self.assertGreater(ask("big.xm"), 990)
        other = Client("other", PROGRAM, "files")
        with self.assertRaises(OsError) as caught:
            other.call(other.open("music"), ABI["MUSIC_SHARE"], data=b"/evo/big.xm")
        self.assertEqual(error(caught), "OS_E_NOT_FOUND")
        self.close(song.result())
        with self.assertRaises(OsError):
            ask("big.xm")

    def test_reads_once(self) -> None:
        """Заголовки записей стоят в начале файла, а звуки — в конце, и в другом порядке. Каждый байт просят у диска один раз, и доля
        прочитанного доходит до целого только вместе с последним чтением."""
        link = self.app.open("music")
        data = tunes.far_it(60, 20_000)
        name = "/evo/far.it"
        self.files.files[name], self.files.slow[name] = data, 0.003
        shares = []
        with ThreadPoolExecutor(1) as pool:
            opened = pool.submit(self.open, "far.it", data)
            while not opened.done():
                read = sum(size for path, _, size in self.files.asked if path == name)
                try:
                    shares.append((self.app.call(link, ABI["MUSIC_SHARE"], data=name.encode())[0][0], read))
                except OsError:
                    pass
                time.sleep(0.002)
        one = opened.result()
        asked = [(at, size) for path, at, size in self.files.asked if path == name]
        self.assertLess(sum(size for _, size in asked), len(data) * 1.05)
        self.assertGreater(len(shares), 20)
        for share, read in shares:
            self.assertLessEqual(share, read * 1000 / len(data) + 60)
        sound = self.samples(one, self.read(one, RATE * 8))
        self.close(one)
        self.assertGreater(np.abs(sound).max(), .05)

        # Памяти мало: об этом узнают раньше, чем начнут читать звуки, поэтому и тогда файл читают один раз.
        module = self.runner.live[0][0]
        end, last, still = time.monotonic() + 10, None, 0
        while still < 20:                                                               # память прошлой песни отдана вся
            self.assertLess(time.monotonic(), end)
            now = module.memory()[0]
            last, still = now, still + 1 if now == last and now < len(data) // 2 else 0
            time.sleep(0.01)
        module.room(module.memory()[0] + len(data) * 3 // 4)
        self.files.asked.clear()
        two = self.open("far.it", data)
        rough = self.samples(two, self.read(two, RATE * 8))
        self.assertLess(sum(size for path, _, size in self.files.asked if path == name), len(data) * 1.05)
        self.assertFalse(np.array_equal(sound, rough))
        self.assertLess(np.abs(sound - rough).max(), .01)

    def test_song_bigger_than_memory(self) -> None:
        """Звука в песне больше, чем осталось памяти: модуль хранит его по восемь битов вместо шестнадцати, и песня играет. А не помещается и так —
        ответ «не хватило памяти», а не «файл испорчен»."""
        frames = 1_500_000                                                              # 3 МБ звука по 16 битов
        wave = np.round(12000 * np.sin(2 * np.pi * np.arange(frames) / 32)).astype("<i2")
        data = tunes.big_xm(np.diff(wave, prepend=np.int16(0)).astype("<i2").tobytes())
        one = self.open("big.xm", data)
        whole = self.samples(one, self.read(one, RATE * 8))
        self.close(one)
        module = self.runner.live[0][0]                                                 # тот же процесс ждёт следующую песню
        end = time.monotonic() + 10
        while module.memory()[0] > len(data) // 2:                                      # прошлую песню он отпускает чуть позже, чем её закрыли
            self.assertLess(time.monotonic(), end)
            time.sleep(0.01)
        empty = module.memory()[0]
        for room, fits in ((2 << 20, True), (1 << 20, False)):
            module.room(empty + room)
            if not fits:
                self.assertEqual(self.refused("big.xm", data), "OS_E_NO_MEMORY")
                continue
            two = self.open("big.xm", data)
            rough = self.samples(two, self.read(two, RATE * 8))
            self.close(two)
            self.assertEqual(whole.shape, rough.shape)
            self.assertGreater(np.abs(whole).max(), .05)
            self.assertFalse(np.array_equal(whole, rough))                              # играют и правда не те же отсчёты
            self.assertLess(np.abs(whole - rough).max(), .01)                           # но на слух — то же самое

    def test_levels(self) -> None:
        """Столбик у каждой дорожки свой: играют первая и третья."""
        one = self.open("h.mod", song([{(0, 0): (C2, 0, 0), (0, 2): (C2, 12, 16)}], [0]))
        self.read(one, RATE * 8 // 2)
        found = LEVELS.unpack(self.do("LEVELS", one.number, room=LEVELS.size)[1])
        self.assertEqual(found[1], 4)
        a, b, c, d = found[2][:4]
        self.assertEqual((b, d), (0, 0))
        self.assertGreater(a, 2 * c)
        self.assertGreater(c, 0)

    def test_spoiled(self) -> None:
        """Испорченные и обрезанные файлы: отказ или звук, но не падение (падения считает стенд)."""
        noise = random.Random(31)
        played = 0
        for kind, make in tunes.MAKERS.items():
            good = make(5)
            for turn in range(40):
                bad = bytearray(good)
                for _ in range(noise.choice((1, 5, 40))):
                    bad[noise.randrange(len(bad) if turn % 2 else min(len(bad), 1500))] = noise.randrange(256)
                if turn % 4 == 3:
                    del bad[noise.randrange(len(bad)):]
                try:
                    one = self.open(f"x.{kind}", bytes(bad))
                    self.assertTrue(np.isfinite(self.samples(one, self.read(one, 600000))).all())
                    self.do("SEEK", one.number, noise.randrange(60000))
                    self.read(one, 60000)
                    self.close(one)
                    played += 1
                except OsError as why:
                    self.assertIn(why.status, (ABI["OS_E_BAD_VALUE"], ABI["OS_E_NOT_FOUND"], ABI["OS_E_NO_MEMORY"]), (kind, turn))
        self.assertGreater(played, 60)


if __name__ == "__main__":
    if "--new" in sys.argv:
        renew(TrackerTest())
    else:
        unittest.main()
