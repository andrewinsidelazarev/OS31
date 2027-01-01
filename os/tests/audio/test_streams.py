"""Потоки: точность, частоты, громкость, начало и конец без щелчков, ошибки программ."""
import math
import random
import struct
import threading
import time
import unittest

from bench import A, AudioTest, Headphones, OsError, Player, SHIFT, advance, begin, fit, side, tone


def player_writes(player: Player, data: bytes) -> None:
    """Всё сразу, без ожидания: запаса должно хватить."""
    for at in range(0, len(data), 48000):
        assert player.write(data[at:at + 48000], now=True) == len(data[at:at + 48000]) // 8


class SoundTest(AudioTest):
    """Как звук проходит через службу. Темп задаёт стенд: он сам забирает кадры."""

    def setUp(self) -> None:
        super().setUp()
        self.out = Headphones(rate=48000)
        self.person.ask("VOLUME", self.out.number, 100)

    def through(self, player: Player, data: bytes, frames: int, step: int = 480) -> list:
        """Пропустить звук через службу целиком."""
        writer = threading.Thread(target=lambda: (player.play(data), player.drain()))
        writer.start()
        self.wait(lambda: any(s["number"] == player.number and s["state"] == A["PLAYS"] for s in self.person.streams()), "поток играет")
        sound = self.out.gather(frames, step)
        while writer.is_alive():                                                        # конец звука ответит, когда он «прозвучит»
            sound += self.out.pull(step)
            time.sleep(0.002)
        writer.join()
        return sound

    def test_untouched(self) -> None:
        """Одна программа, полная громкость, частота выхода: отсчёты приходят теми же до бита."""
        random.seed(1)
        for kind, sign, shift in (("S16", "h", 16), ("S32", "i", 0)):
            with self.subTest(kind):
                # float хранит 24 разряда: у 32-разрядных отсчётов берём такие.
                values = [random.randrange(-32768, 32767) for _ in range(9600)] if kind == "S16" else [random.randrange(-2 ** 23, 2 ** 23) << 8 for _ in range(9600)]
                player = Player(kind=kind)
                sound = self.through(player, struct.pack(f"<{len(values)}{sign}", *values), 4800 + SHIFT + 480)
                expected = [(a << shift, b << shift) for a, b in zip(values[::2], values[1::2])]
                self.assertEqual(sound[SHIFT:SHIFT + 4800], expected)
                self.assertEqual(set(sound[SHIFT + 4800:]), {(0, 0)})
                self.assertEqual(player.state()["heard"], 4800)
                player.stop()
                for _ in range(20):
                    self.out.pull(480)

    def test_mono(self) -> None:
        player = Player(kind="S16+MONO")
        sound = self.through(player, struct.pack("<4h", 100, -200, 300, 32767), 960)
        self.assertEqual(sound[SHIFT:SHIFT + 4], [(v << 16, v << 16) for v in (100, -200, 300, 32767)])

    def test_rates(self) -> None:
        """Пересчёт частоты: тон остаётся тоном, лишнего не появляется."""
        for rate, hertz, limit in ((44100, 1000, -80), (44100, 10000, -80), (44100, 15000, -75), (22050, 3000, -70), (11025, 1000, -70), (8000, 1000, -70), (96000, 5000, -80), (192000, 15000, -75), (37800, 997, -80)):
            with self.subTest(rate=rate, hertz=hertz):
                player = Player(rate=rate, kind="F32")
                sound = self.through(player, tone(rate, 0.25, hertz, 0.5, "F32", hertz / 2), 12000)
                middle = sound[2000:10000]
                for number, own in ((0, hertz), (1, hertz / 2)):
                    loud, rest = fit(side(middle, number), 48000, own)
                    self.assertAlmostEqual(20 * math.log10(loud / 0.5), 0, delta=0.1)
                    self.assertLess(rest, limit)
                player.stop()
                for _ in range(8):
                    self.out.pull(480)

    def drink(self, out: Headphones, player: Player) -> int:
        """Выход забирает кусочек, если он сейчас включён. Ответ — сколько кадров потока прозвучало."""
        try:
            out.pull(480)
        except OsError:
            pass
        return player.state()["heard"]

    def test_end_without_waiting(self) -> None:
        """Программа прислала всё и просто смотрит, сколько прозвучало: счёт доходит до последнего кадра на любой частоте."""
        for rate in (44100, 48000, 96000, 11025):
            with self.subTest(rate=rate):
                player, given = Player(rate=rate, kind="F32", ms=1500), 0
                for seconds in (0.3, 0.2):                                              # второй кусок — после перерыва
                    sound = tone(rate, seconds, 500, 0.3, "F32")
                    player.play(sound)
                    given += len(sound) // 8
                    self.wait(lambda: self.drink(self.out, player) == given, "прозвучало всё")
                    self.assertEqual(self.drink(self.out, player), given)
                player.stop()

    def test_output_changed_on_the_way(self) -> None:
        """Посреди песни звук перешёл на выход с другой частотой и обратно: счёт всё равно доходит до конца."""
        other = Headphones("bt-2", "Вторые", rate=44100)
        self.person.ask("CHOOSE", self.out.number)
        player, sound = Player(rate=48000, kind="F32", ms=1500), tone(48000, 1, 500, 0.3, "F32")
        player.play(sound)
        self.wait(lambda: self.drink(self.out, player) > 5000, "играет")
        for out in (other, self.out):
            before = player.state()["heard"]
            self.person.ask("CHOOSE", out.number)
            self.wait(lambda: self.drink(out, player) > before + 5000, "играет на другом")
        self.wait(lambda: self.drink(self.out, player) == 48000, "прозвучало всё")

    def test_no_ghosts(self) -> None:
        """Частота понижается: звуки, которые в новую не помещаются, исчезают, а не возвращаются свистом."""
        player = Player(rate=96000, kind="F32")
        sound = self.through(player, tone(96000, 0.2, 33000, 0.9, "F32"), 9600)
        self.assertLess(max(abs(v) for v in side(sound[1000:8000])), 0.9 * 10 ** (-65 / 20))

    def test_sum(self) -> None:
        """Две программы звучат вместе, каждая со своей громкостью."""
        one, two = Player("one", kind="F32"), Player("two", kind="F32", rate=44100)
        two.ask("LEVEL", two.number, 50)
        first, second = tone(48000, 0.4, 500, 0.3, "F32"), tone(44100, 0.4, 3000, 0.4, "F32")
        threads = [threading.Thread(target=player.play, args=(data,)) for player, data in ((one, first), (two, second))]
        [t.start() for t in threads]
        self.wait(lambda: sum(s["state"] == A["PLAYS"] for s in self.person.streams()) == 2, "оба играют")
        middle = side(self.out.gather(14400))[4800:12000]
        [t.join() for t in threads]
        self.assertAlmostEqual(fit(middle, 48000, 500)[0], 0.3, delta=0.002)
        self.assertAlmostEqual(fit(middle, 48000, 3000)[0], 0.4 * 0.125, delta=0.002)

    def test_too_loud(self) -> None:
        """Сумма громче предела: служба убавляет, а не срезает. Потом громкость возвращается, и отсчёты снова не меняются."""
        one, two = Player("one", kind="F32", ms=1000), Player("two", kind="F32", ms=1000)
        length = 31200
        player_writes(one, tone(48000, 0.65, 440, 0.9, "F32"))
        quiet = [0.0] * 2 * 9600 + list(struct.unpack("<19200f", tone(48000, 0.2, 440, 0.9, "F32"))) + [0.0] * 2 * (length - 19200)
        player_writes(two, struct.pack(f"<{len(quiet)}f", *quiet))
        self.wait(lambda: sum(s["state"] == A["PLAYS"] for s in self.person.streams()) == 2, "оба играют")
        sound = side(self.out.gather(length))
        self.assertLessEqual(max(map(abs, sound)), 1.0)
        # Громкое место — тот же тон, просто тише: хрип был бы слышен как посторонние частоты.
        loud, rest = fit(sound[12000:18000], 48000, 440)
        self.assertAlmostEqual(loud, 1.0, delta=0.03)
        self.assertLess(rest, -35)
        jumps = [abs(b - a) for a, b in zip(sound, sound[1:])]
        self.assertLess(max(jumps), 1.8 * 2 * math.pi * 440 / 48000 * 1.05)             # ни одного щелчка
        self.assertAlmostEqual(fit(sound[29500:31000], 48000, 440)[0], 0.9, delta=0.0005)

    def test_volume(self) -> None:
        """Громкость меняется плавно; 50 из 100 — это -18 децибел."""
        player = Player(kind="F32", ms=1000)
        writer = threading.Thread(target=player.play, args=(tone(48000, 1, 200, 0.8, "F32"),))
        writer.start()
        self.out.event("EV_START")
        self.out.gather(4800)
        self.person.ask("VOLUME", 0, 50)
        sound = side(self.out.gather(9600))
        self.assertAlmostEqual(20 * math.log10(fit(sound[4800:], 48000, 200)[0] / 0.8), -18.06, delta=0.05)
        self.person.ask("VOLUME", 0, A["SAME"], 1)
        self.out.gather(960)
        self.assertEqual(set(self.out.gather(960)), {(0, 0)})
        self.person.ask("VOLUME", 0, A["SAME"], 0)
        self.person.ask("PROGRAM", 50, data=b"player")
        back = side(self.out.gather(9600))
        self.assertAlmostEqual(20 * math.log10(fit(back[4800:], 48000, 200)[0] / 0.8), -36.12, delta=0.05)
        whole = sound + back
        self.assertLess(max(abs(b - a) for a, b in zip(whole, whole[1:]) if a and b), 0.03)
        self.assertEqual(self.person.streams()[0]["program"], 50)
        self.out.gather(24000)
        writer.join()

    def test_late_program(self) -> None:
        """Программа не успела прислать: звук стихает и возвращается без щелчка, а промах посчитан."""
        player = Player(kind="F32", ms=100)
        data = tone(48000, 0.1, 300, 0.9, "F32")
        player.write(data)
        self.out.event("EV_START")
        sound = self.out.gather(9600)
        self.assertEqual(player.state()["missed"], 1)
        player.write(data[30 * 8:])
        self.wait(lambda: self.person.streams()[0]["state"] == A["PLAYS"], "играет снова")
        sound += self.out.gather(9600)
        line = side(sound)
        self.assertLess(max(abs(b - a) for a, b in zip(line, line[1:])), 0.045)
        self.assertGreater(max(line[9600:]), 0.8)

    def test_interrupted(self) -> None:
        """Пауза, перемотка, закрытие и гибель программы — без щелчков."""
        def pause(player):
            player.ask("PAUSE", player.number, 1)

        def flush(player):
            player.ask("FLUSH", player.number)

        def close(player):
            player.ask("CLOSE", player.number)

        for how in (pause, flush, close, Player.stop):
            with self.subTest(how.__name__):
                player = Player(kind="F32", ms=500)
                player_writes(player, tone(48000, 0.4, 300, 0.9, "F32"))
                self.out.event("EV_START")
                sound = self.out.gather(4900)
                how(player)
                sound += self.out.gather(2400)
                line = side(sound)
                self.assertLess(max(abs(b - a) for a, b in zip(line, line[1:])), 0.045)
                self.assertEqual(set(sound[-1200:]), {(0, 0)})
                if how in (pause, flush):
                    if how is pause:
                        player.ask("PAUSE", player.number, 0)
                    else:
                        self.assertEqual(player.state()["heard"], 0)
                        player_writes(player, tone(48000, 0.4, 300, 0.9, "F32"))
                    self.wait(lambda: self.person.streams()[0]["state"] == A["PLAYS"], "продолжает")
                    more = side(self.out.gather(4800))
                    self.assertGreater(max(more), 0.85)
                    self.assertLess(max(abs(b - a) for a, b in zip(more, more[1:])), 0.045)
                    player.stop()
                self.wait(lambda: not self.person.streams(), "потоков нет")
                for _ in range(3):
                    self.out.pull(480)
                advance(2500)
                self.out.pull(480)
                self.out.event("EV_STOP")

    def test_live(self) -> None:
        """Часы телефона и наши расходятся: запас остаётся на месте, звук не прерывается, высота тона почти та же."""
        for skew in (+600, -600):                                                       # миллионных долей; у настоящих кварцев до 100
            with self.subTest(skew=skew):
                player = Player(rate=44100, kind="F32+LIVE", ms=200)
                source, taken = tone(44100, 20, 441, 0.5, "F32"), 0                     # 441 Гц — 100 кадров, поэтому конец сходится с началом
                sound, ahead, starts = [], [], 0
                for turn in range(1500):                                                # 15 секунд по 10 мс
                    due = int((turn + 1) * 441 * (1 + skew / 1e6)) - taken
                    self.assertEqual(player.write(source[taken * 8:(taken + due) * 8], now=True), due)
                    taken += due
                    if turn == 11:
                        self.out.event("EV_START")
                    if turn > 11:
                        sound += side(self.out.pull(480))
                        ahead.append(player.state()["ahead"])
                self.assertEqual(player.state()["missed"], 0)
                self.assertLess(max(ahead[700:]) - min(ahead[700:]), 40)
                self.assertTrue(60 < sum(ahead[700:]) / len(ahead[700:]) < 150, sum(ahead[700:]) / len(ahead[700:]))
                self.assertLess(max(abs(b - a) for a, b in zip(sound[2000:], sound[2001:])), 0.031)
                player.stop()
                for _ in range(5):
                    self.out.pull(480)
                advance(2500)
                self.out.pull(480)
                self.out.event("EV_STOP")

    def test_live_burst(self) -> None:
        """Заминка в эфире: звук приходит сразу весь. Один плавный переход к свежему, а не щелчок на каждой следующей записи."""
        player = Player(rate=44100, kind="F32+LIVE", ms=200)
        source, taken = tone(44100, 6, 441, 0.5, "F32"), 0
        sound = []

        def write(count: int) -> None:
            nonlocal taken
            self.assertEqual(player.write(source[taken * 8:(taken + count) * 8], now=True), count)
            taken += count

        for turn in range(400):
            if turn < 100 or turn >= 130:
                write(441)
            if turn == 129:
                for _ in range(30 + 15):                                                # всё, что задержалось, и ещё немного сверх того
                    write(441)
            if turn == 11:
                self.out.event("EV_START")
            if turn > 11 and self.person.streams()[0]["state"] == A["PLAYS"]:
                sound += side(self.out.pull(480))
        self.assertLess(max(abs(b - a) for a, b in zip(sound, sound[1:])), 0.045)
        self.assertLess(player.state()["missed"], 4)
        quiet = [at for at in range(0, len(sound) - 480, 480) if max(map(abs, sound[at:at + 480])) < 0.45]
        self.assertLess(len(quiet), 6)
        self.assertGreater(len(sound), 480 * 340)
        self.assertTrue(80 < player.state()["ahead"] < 180, player.state())
        player.stop()


class ProgramTest(AudioTest):
    """ЦАП в настоящем времени и то, что программы делают верно и неверно."""

    def test_dac(self) -> None:
        """ЦАП включается с частотой музыки, звук идёт без промахов, потом ЦАП выключается."""
        player = Player(rate=44100, title="Песня", ms=200)
        data = tone(44100, 0.6, 1000)
        start = time.perf_counter()
        player.play(data)
        self.assertEqual(self.person.streams()[0] | dict(process=0, state=0, number=0), dict(number=0, process=0, rate=44100, missed=0, kind=A["S16"], state=0, level=100, program=100, even=0, name="player", title="Песня"))
        self.assertTrue(self.person.outputs()[0]["current"])
        self.assertEqual(self.person.outputs()[0]["rate"], 44100)
        player.drain()
        self.assertAlmostEqual(time.perf_counter() - start, 0.62, delta=0.08)
        self.assertEqual(self.dac.starts, [44100])
        sound = self.dac.sound()
        at = begin(sound)
        expected = [(a << 16, b << 16) for a, b in struct.iter_unpack("<hh", data)]
        self.assertEqual(sound[at - 1:at - 1 + len(expected)], expected)                # первый кадр синусоиды — ноль
        self.assertEqual((self.dac.missed, player.state()["missed"]), (0, 0))
        advance(2500)
        self.wait(lambda: self.dac.starts == [44100, 0], "ЦАП выключен")

    def test_position(self) -> None:
        """Счёт кадров идёт вместе со временем: по нему картинку подгоняют к звуку."""
        player = Player(ms=300)
        writer = threading.Thread(target=player.play, args=(tone(48000, 0.8, 440),))
        writer.start()
        watcher = Player("watch", open_now=False)
        self.wait(lambda: self.dac.frames, "ЦАП играет")
        points = []
        for _ in range(20):
            points.append((time.perf_counter(), player.state()["heard"]))
            time.sleep(0.02)
        writer.join()
        watcher.stop()
        for (t0, f0), (t1, f1) in zip(points, points[5:]):
            self.assertAlmostEqual((f1 - f0) / 48000, t1 - t0, delta=0.015)
        self.assertEqual(points, sorted(points))

    def test_short_sound(self) -> None:
        """Выстрел короче запаса звучит сразу: ждать, пока запас накопится, ему незачем."""
        player = Player(ms=1000)
        start = time.perf_counter()
        player.write(tone(48000, 0.05, 800))
        self.wait(lambda: self.dac.frames, "звук пошёл")
        self.assertLess(time.perf_counter() - start, 0.1)

    def test_rate_change(self) -> None:
        """Следующая песня с другой частотой: ЦАП переключается, а не пересчитывает. Но если кто-то играет — остаётся как есть."""
        one = Player("one", rate=44100)
        one.play(tone(44100, 0.2, 500))
        one.drain()
        two = Player("two", rate=48000)
        two.play(tone(48000, 0.3, 500))
        self.assertEqual(self.dac.starts, [44100, 48000])
        three = Player("three", rate=44100)
        three.play(tone(44100, 0.2, 500))
        self.assertEqual(self.dac.starts, [44100, 48000])

    def test_mistakes(self) -> None:
        player = Player(open_now=False)
        for rate, kind, ms in ((0, 1, 0), (3999, 1, 0), (192001, 1, 0), (0xFFFFFFFF, 1, 0), (48000, 0, 0), (48000, 4, 0), (48000, 0x401, 0), (48000, 0x10001, 0)):
            self.refused("BAD_VALUE", player.ask, "OPEN", rate, kind, ms)
        self.refused("BAD_VALUE", player.ask, "OPEN", 48000, 1, 0, data=b"\xff\xfe")
        for name in ("WRITE", "PAUSE", "FLUSH", "DRAIN", "STATE", "LEVEL", "CLOSE"):
            self.refused("NOT_FOUND", player.ask, name, 77)
        self.refused("NO_OPERATION", player.call, player.link, 99)
        good = Player("good")
        self.refused("NOT_FOUND", player.ask, "CLOSE", good.number)                     # чужой поток
        for size in (1, 2, 3, 5):
            self.refused("BAD_VALUE", good.write, bytes(size))
        self.refused("TOO_BIG", good.write, bytes(A["WRITE_LIMIT"] + 4))
        self.assertEqual(good.write(b""), 0)
        self.refused("BAD_VALUE", good.ask, "LEVEL", good.number, 101)
        good.drain()                                                                    # играть нечего — ответ сразу
        self.assertEqual(good.state(), dict(heard=0, ahead=0, missed=0))
        for name in ("STREAMS", "CHOOSE", "VOLUME", "PROGRAM", "ATTACH", "DETACH", "PULL", "TURNED"):
            self.refused("DENIED", good.ask, name, 1, room=100)
        self.refused("DENIED", self.person.ask, "ATTACH", 1, 4, data=b"x\0x", give=self.person.news)

    def test_greedy(self) -> None:
        """Одна программа не займёт все потоки и всю память."""
        greedy = Player("greedy", open_now=False)
        numbers = [greedy.start(48000, "S16", 100)[0] for _ in range(8)]
        self.refused("FULL", greedy.start, 48000)
        [greedy.ask("CLOSE", number) for number in numbers]
        for _ in range(2):
            self.assertEqual(greedy.start(192000, "F32", 60000)[1] * 8, 524288)
        self.refused("FULL", greedy.start, 8000)
        self.assertEqual(Player("other").size, 9600)

    def test_garbage(self) -> None:
        """Бесконечность и «не число» молчат и не портят звук соседа."""
        bad, good = Player("bad", kind="F32", ms=300), Player("good", ms=300)
        bad.write(struct.pack("<8f", math.inf, -math.inf, math.nan, 1e30, -1e30, 1e-45, 17, -17) * 1200)
        good.play(tone(48000, 0.3, 1000))
        good.drain()
        sound = side(self.dac.sound())
        at = next(i for i, v in enumerate(sound) if abs(v) > 0.01)
        loud, rest = fit(sound[at + 2000:at + 10000], 48000, 1000)
        self.assertAlmostEqual(loud, 0.5, delta=0.001)
        self.assertLess(rest, -60)

    def test_impatient(self) -> None:
        """Программа не дождалась места: её запись забыта, поток живёт дальше."""
        player = Player(ms=100)
        player.ask("PAUSE", player.number, 1)
        self.refused("TIMEOUT", player.write, bytes(48000), timeout=50)
        self.assertEqual(player.write(bytes(400), now=True), 0)                         # полон
        player.ask("PAUSE", player.number, 0)
        player.drain()
        self.assertEqual(player.write(bytes(400)), 100)
        # Перемотка отпускает того, кто ждёт.
        player.ask("PAUSE", player.number, 1)
        errors = []

        def write() -> None:
            try:
                player.write(bytes(48000))
            except Exception as why:                                                    # noqa: BLE001
                errors.append(why.args[0])
        thread = threading.Thread(target=write)
        thread.start()
        self.wait(lambda: player.state()["ahead"] >= 90, "запас полон")
        player.ask("FLUSH", player.number)
        thread.join(5)
        self.assertEqual(errors, ["OS_E_STOPPED"])

    def test_crowd(self) -> None:
        """Восемь программ разных частот сразу; половина умирает посреди звука."""
        players = [Player(f"p{i}", rate=rate, ms=300) for i, rate in enumerate((8000, 11025, 22050, 32000, 44100, 48000, 88200, 96000))]
        for player in players:
            for at in range(0, player.rate, 48000):
                player.write(tone(player.rate, 0.25, 200 + 100 * players.index(player), 0.1)[at:at + 48000])
        time.sleep(0.05)
        [player.stop() for player in players[::2]]
        [player.drain() for player in players[1::2]]
        self.assertEqual(len(self.person.streams()), 4)
        self.assertLessEqual(max(abs(v) for v in side(self.dac.sound())), 0.85)


if __name__ == "__main__":
    unittest.main()
