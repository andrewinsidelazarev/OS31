"""Музыка на звуковых картах Evo: код службы evosound против настоящего OS.SPG.

Чего ждать от микросхем, считает сама проверка по шагам песни.
"""
import ctypes as ct
import itertools
import random
import unittest

from bench import OK, PARAM, SECOND, SESSION, WAIT_OVER
from machine import SD1, EvoTest
import sound_model as sm
from os_model import LINE, PORTS, SCREEN
from sound_model import AY0, AY1, FM0, FM1, OPL0, OPL1, SAA1, WAVE, decode

CLOSED, PAUSED, PLAYING, FINISHED, FAILED = range(5)


class SoundTest(EvoTest):
    def start(self, which: int = 15, turbo: bool = True, wake: float = 0, disks=(SD1,), absent: int | None = 0xFF):
        e, f = self.machine(*disks, start=False)
        e.cards(which, turbo, wake, absent)
        self.meet(e, f)
        return e, f

    def open(self, f, steps: list, cards: int, **options) -> None:
        self.assertEqual(f.music_open(steps, cards, **options), OK, f.logs)
        self.assertEqual(f.music()["state"], PAUSED)

    def play(self, e, f, seconds: float | None = None) -> int:
        """Играть до конца или столько секунд, подливая, как это делает служба. Возвращает начало журнала."""
        mark = len(e.sound)
        if f.music()["state"] != PLAYING:
            self.assertEqual(f.call("music_play"), OK, f.logs)
        end = e.now + int((seconds or 60) * SECOND)
        while e.now < end and f.music()["state"] == PLAYING:
            f.run(min(0.1, (end - e.now) / SECOND))
            self.assertEqual(f.music_pump(), OK, f.logs)
        if seconds is None:
            self.assertEqual(f.music()["state"], FINISHED)
        return mark


class CardsTest(SoundTest):
    def check(self, which: int, turbo: bool, wake: float = 0, absent: int | None = 0xFF) -> None:
        with self.subTest(which=which, turbo=turbo, absent=absent):
            e, f = self.start(which, turbo, wake, absent=absent)
            result, cards, count, pages = f.cards()
            self.assertEqual(result, OK, f.logs)
            self.assertEqual(cards, which & ~sm.SAA)
            self.assertEqual(count, 2 if turbo or which & sm.FM else 1)
            self.assertEqual(pages, 15 if which & sm.GS else 0)
            self.assertEqual(e.heard()["ay"], [b"\0\0\0"] * 4)

    def test_every_set_of_cards(self) -> None:
        for fm, opl, gs in itertools.product((0, sm.FM), (0, sm.OPL4), (0, sm.GS)):
            if not (fm and opl and not gs or fm and gs and not opl):        # эти два — ничего нового
                self.check(sm.AY | fm | opl | gs, bool(fm))

    def test_turbosound_without_fm(self) -> None:
        self.check(sm.AY, True)

    def test_other_kinds_of_ay(self) -> None:
        """Регистров с 10 у AY нет, но читаются они по-разному. За YM2203 её принять нельзя."""
        for turbo, absent in itertools.product((False, True), (0x00, None)):
            self.check(sm.AY, turbo, absent=absent)

    def test_sleeping_general_sound_is_waited_for(self) -> None:
        self.check(sm.AY | sm.GS, False, wake=4)

    def test_looking_for_cards_twice(self) -> None:
        e, f = self.start(sm.AY | sm.FM | sm.OPL4 | sm.GS)
        self.assertEqual(f.cards(), f.cards())

    def test_no_agent(self) -> None:
        e, f = self.machine(SD1, start=False)
        e.cards()
        self.assertEqual(f.cards()[:2], (SESSION, 0))


def song(rng: random.Random, chips: tuple, steps: int, units, writes: int = 8) -> list:
    """Случайная песня: в микросхемы chips, ждать — units(rng)."""
    ranges = {AY0: range(14), AY1: range(14), FM0: [*range(14), *range(0x30, 0xB3)], FM1: [*range(14), 0x28, *range(0x30, 0xB3)],
              SAA1: range(0x1C), OPL0: range(0x20, 0xF6), OPL1: range(0x20, 0xF6), WAVE: range(0x20, 0xF8)}
    return [(units(rng), [(chip, rng.choice(ranges[chip]), rng.randint(0, 255))
                          for chip in (rng.choice(chips) for _ in range(rng.randint(0, writes)))])
            for _ in range(steps)] + [(0, [])]


class StreamTest(SoundTest):
    def check(self, e, f, steps: list, rate: int, mark: int, tick: int, late: float, whole: bool = True) -> None:
        """В микросхемы попало всё и вовремя: тик песни — tick строк; опоздать можно на late секунд."""
        want, time = [], 0                                      # (номер тика, микросхема, регистр, значение)
        for units, writes in steps:
            want += [(time * SECOND // (rate * tick * LINE), *w) for w in writes]
            time += units
        got = decode(e.sound, mark)
        # Перед песней служба сбрасывает микросхемы: пропустить эти записи.
        head = [w[1:] for w in want[:12]]
        first = next(i for i in range(len(got)) if [w[1:] for w in got[i:i + len(head)]] == head)
        self.assertLess(first, 300)
        got = got[first:]
        self.assertEqual([w[1:] for w in got[:len(want)]], [w[1:] for w in want])
        # Время — от первого тика: он ближе всего к началу кадра, на котором OS.SPG велели играть.
        # Запись попадает в последний тик не позже своего срока, поэтому бывает и раньше — до одного тика.
        delays = [(g[0] - w[0] * tick * LINE) / SECOND for g, w in zip(got, want)]
        zero = min(delays)
        for delay, w in zip(delays, want):                      # в первом тике — ещё и сброс микросхем
            self.assertLessEqual(delay - zero, late + (0.02 if w[0] == 0 else 0), f"опоздала запись {w}")
        self.assertEqual(f.music()["missed"], 0)
        if whole:                                               # за песней — только «всё выключить»
            self.assertLess(len(got) - len(want), 150)

    def test_tracker_song(self) -> None:
        """50 Гц: на кадр Evo (48,8 Гц) такая песня не ложится."""
        e, f = self.start(sm.AY)
        steps = song(random.Random(1), (AY0, AY1), 150, lambda r: 1, 12)
        self.open(f, steps, sm.AY)
        self.assertEqual(f.music()["position"], 0)
        mark = self.play(e, f)
        self.check(e, f, steps, 50, mark, 40, 0.0015)
        self.assertAlmostEqual(f.music()["position"], 3000, delta=5)

    def test_song_for_turbosound_fm(self) -> None:
        e, f = self.start(sm.AY | sm.FM)
        steps = song(random.Random(2), (FM0, FM1), 80, lambda r: 1, 20)
        self.open(f, steps, sm.FM)
        self.check(e, f, steps, 50, self.play(e, f), 40, 0.004)

    def test_writes_at_any_time(self) -> None:
        """Как VGM: сроки — в отсчётах 44,1 кГц; микросхемы SAA и OPL4."""
        e, f = self.start(sm.AY | sm.SAA | sm.OPL4)
        # без смены волны (08–1F): она занимает OPL4 надолго, и её проверяет test_wave_header
        steps = song(random.Random(3), (SAA1, OPL0, OPL1, WAVE), 400, lambda r: r.choice((3, 100, 735, 1300)), 4)
        steps[0][1].insert(0, (OPL1, 5, 3))
        self.open(f, steps, sm.SAA | sm.OPL4, rate=44100, period=0)
        self.check(e, f, steps, 44100, self.play(e, f), 20, 0.0025)

    def test_wave_header(self) -> None:
        """Новая волна в канале: 0,3 мс OPL4 читает её заголовок. Модель проверяет, что в это время не пишут."""
        e, f = self.start(sm.AY | sm.OPL4)
        steps = [(1, [(OPL1, 5, 3)] + [w for c in range(5) for w in ((WAVE, 8 + c, i), (WAVE, 0x20 + c, i), (WAVE, 0x68 + c, 0x80))])
                 for i in range(30)] + [(0, [])]
        self.open(f, steps, sm.OPL4)
        self.check(e, f, steps, 50, self.play(e, f), 40, 0.004)

    def test_long_first_step_and_long_silence(self) -> None:
        """Шаг длиннее куска SND_PUT и ожидание длиннее 255 тиков."""
        e, f = self.start(sm.AY | sm.FM)
        rng = random.Random(4)
        steps = [(100, [(rng.choice((FM0, FM1)), rng.randint(0x30, 0xB2), rng.randint(0, 255)) for _ in range(900)]),
                 (1, [(FM0, 0x28, 0xF0)]), (0, [(FM0, 0x28, 0)])]
        self.open(f, steps, sm.FM)
        mark = self.play(e, f)
        self.check(e, f, steps, 50, mark, 40, 0.09)

    def test_music_and_disk_together(self) -> None:
        """Песня с тяжёлыми шагами, а карту всё время читают."""
        e, f = self.start(sm.AY | sm.FM, disks=(SD1,))
        self.assertEqual(f.call("disk_open", SD1), OK)
        steps = song(random.Random(5), (FM0, FM1), 100, lambda r: 1, 30)
        self.open(f, steps, sm.FM)
        mark = len(e.sound)
        self.assertEqual(f.call("music_play"), OK)
        rng, sectors = random.Random(6), 0
        while f.music()["state"] == PLAYING:
            for _ in range(3):
                lba, count = rng.randrange(1 << 22), rng.randint(1, 15)
                result, data = f.disk_read(lba, count)
                self.assertEqual((result, data), (OK, b"".join(e.disk[SD1].read(lba + i) for i in range(count))))
                sectors += count
            self.assertEqual(f.music_pump(), OK)
        self.check(e, f, steps, 50, mark, 40, 0.006)
        self.assertGreater(sectors, 200)

    def test_drops_in_the_channel(self) -> None:
        """Приказы и ответы теряются: ни одна запись не пропала и не повторилась."""
        e, f = self.start(sm.AY)
        rng = random.Random(7)
        f.mangle = lambda command, payload: None if command == 0x4C and rng.random() < 0.15 else payload
        steps = song(rng, (AY0, AY1), 300, lambda r: 1, 6)
        self.open(f, steps, sm.AY)
        self.check(e, f, steps, 50, self.play(e, f), 40, 0.0015)
        self.assertGreater(f.stats()["repeats"], 0)


class ControlTest(SoundTest):
    def steady(self, chips: dict, steps: int = 200) -> list:
        """Первый шаг зажигает всё, дальше меняется только регистр 6 — а он на слух не влияет."""
        first = [(chip, reg, value) for chip, values in chips.items() for reg, value in values]
        quiet = next(iter(chips))
        return [(1, first)] + [(1, [(quiet, 6 if quiet <= FM1 else 0x20, i & 15)]) for i in range(steps)] + [(0, [])]

    ALL = {sm.AY: {AY0: ((8, 15), (9, 7), (10, 3)), AY1: ((8, 1), (10, 16))},
           sm.FM: {FM0: ((8, 15), (0x28, 0xF0), (0x28, 0x52)), FM1: ((9, 7), (0x28, 0xF1))},
           sm.SAA: {SAA1: ((0, 0x11), (3, 0x22), (5, 0xFF), (0x1C, 1))},
           sm.OPL4: {OPL1: ((5, 3), (0xB2, 0x31)), OPL0: ((0xB0, 0x2A), (0xBD, 0x3F)), WAVE: ((0x68, 0x80), (0x7F, 0x8A))}}

    def pause(self, cards: int, chips: dict) -> None:
        e, f = self.start(sm.AY | cards)
        self.open(f, self.steady(chips), cards)
        self.play(e, f, 0.5)
        loud = e.heard()
        self.assertEqual(f.call("music_pause"), OK)
        self.assertEqual(f.call("music_pause"), OK)
        quiet, where = e.heard(), f.music()["position"]
        self.assertAlmostEqual(where, 500, delta=30)
        self.assertEqual(f.music()["state"], PAUSED)
        self.assertEqual(quiet["ay"], [b"\0\0\0"] * 4)
        self.assertEqual(quiet["fm"], [[0] * 3] * 2)
        self.assertEqual(quiet["saa"], bytes(7))
        self.assertEqual([[v & 0x20 for v in bank] for bank in quiet["opl"]], [[0] * 9] * 2)
        self.assertEqual((quiet["drums"] & 0x3F, [v & 0x80 for v in quiet["waves"]]), (0, [0] * 24))
        for _ in range(5):
            f.run(0.1)
            self.assertEqual(f.music_pump(), OK)
        self.assertEqual((e.heard(), f.music()["position"]), (quiet, where))
        self.assertEqual(f.call("music_play"), OK)
        f.run(0.05)
        self.assertEqual({k: v for k, v in e.heard().items() if k != "waves"}, {k: v for k, v in loud.items() if k != "waves"})
        self.assertEqual([v for v in e.heard()["waves"] if v & 0x80], [v for v in loud["waves"] if v & 0x80])
        self.play(e, f)
        self.assertEqual((f.music()["missed"], sum("music: " in line for line in f.logs)), (0, 0))

    def test_pause_ay(self) -> None:
        self.pause(sm.AY, self.ALL[sm.AY])

    def test_pause_fm(self) -> None:
        self.pause(sm.FM, self.ALL[sm.FM])

    def test_pause_saa_and_opl4(self) -> None:
        self.pause(sm.SAA | sm.OPL4, self.ALL[sm.SAA] | self.ALL[sm.OPL4])

    def test_pause_keeps_the_chip_of_the_song(self) -> None:
        """Пауза между выбором микросхемы и следующей записью: продолжение пишет в ту же микросхему."""
        e, f = self.start(sm.AY)
        steps = [(1, [(AY1, 0, i & 255)]) for i in range(60)] + [(0, [])]
        self.open(f, steps, sm.AY)
        mark = len(e.sound)
        for _ in range(4):
            self.play(e, f, 0.2)
            self.assertEqual(f.call("music_pause"), OK)
            f.run(0.05)
        self.play(e, f)
        got = [(c, v) for _, c, r, v in decode(e.sound, mark) if r == 0]
        self.assertEqual(got[:2], [(AY1, 0), (AY0, 0)])     # сброс микросхем
        self.assertEqual(got[2:], [(AY1, i) for i in range(60)])

    def test_pause_restores_the_last_values(self) -> None:
        """Громкость меняется каждый шаг: после паузы возвращается та, что звучала, а не прежняя и не будущая."""
        e, f = self.start(sm.AY)
        self.open(f, [(1, [(AY0, 8, i % 15 + 1)]) for i in range(100)] + [(0, [])], sm.AY)
        self.play(e, f, 0.6)
        for _ in range(3):
            loud = decode(e.sound)
            self.assertEqual(f.call("music_pause"), OK)
            extra = decode(e.sound)[len(loud):]                 # пока шёл приказ, мог сыграть ещё шаг
            last = [v for _, _, r, v in loud + extra if r == 8 and v][-1]
            f.run(0.1)
            mark = len(e.sound)
            self.assertEqual(f.call("music_play"), OK)
            f.run(0.1)
            back = [v for _, c, r, v in decode(e.sound, mark) if (c, r) == (AY0, 8)]
            self.assertEqual(back[:3], [last, last % 15 + 1, (last + 1) % 15 + 1])

    def test_stop_and_next_song(self) -> None:
        e, f = self.start(sm.AY | sm.FM)
        for cards in (sm.FM, sm.AY, sm.FM):
            self.open(f, self.steady(self.ALL[cards]), cards)
            self.assertEqual(e.heard()["ay"], [b"\0\0\0"] * 4)
            self.play(e, f, 0.3)
            self.assertNotEqual(e.heard()["ay"], [b"\0\0\0"] * 4)
        f.call("music_stop")
        self.assertEqual(f.music()["state"], CLOSED)
        self.assertEqual((e.heard()["ay"], e.heard()["fm"]), ([b"\0\0\0"] * 4, [[0] * 3] * 2))
        self.assertEqual(f.call("music_play"), PARAM)
        self.assertEqual(f.music_pump(), OK)

    def test_everything_is_reset_before_a_song(self) -> None:
        """Прошлая песня исписала все регистры; новая начинает с чистых — и то же слышно, что с холодного старта."""
        e, f = self.start(15)
        rng = random.Random(9)
        for cards, chips in ((sm.FM, (FM0, FM1)), (sm.SAA | sm.OPL4, (SAA1, OPL0, OPL1, WAVE))):
            self.open(f, song(rng, chips, 60, lambda r: 1, 40), cards)
            self.play(e, f)
            self.open(f, [(1, []), (1, []), (0, [])], cards)
            self.play(e, f)
        for chip in (FM0, FM1):
            regs = e.chips[chip]
            self.assertEqual(bytes(regs[8:11]) + bytes([regs[7]]), b"\0\0\0\x3F")
            for reg in range(0x40, 0x50):
                if reg & 3 != 3:
                    self.assertEqual((regs[reg], regs[reg + 0x50]), (0x7F, 0), f"{reg:02X}")
        self.assertEqual(bytes(e.chips[SAA1][0:6]) + bytes(e.chips[SAA1][0x14:0x16]), bytes(8))
        for bank in (OPL0, OPL1):
            self.assertEqual([e.chips[bank][0x40 + i] for i in range(22) if i & 7 < 6], [0x3F] * 18)
            self.assertEqual([v & 0x20 for v in e.chips[bank][0xB0:0xB9]], [0] * 9)
        self.assertEqual((e.chips[OPL1][4], e.chips[OPL1][5], e.chips[WAVE][0xF8], e.chips[WAVE][0xF9]), (0, 0, 0x1B, 0))

    def test_wave_memory(self) -> None:
        e, f = self.start(sm.AY | sm.OPL4)
        for size in (1, 1014, 5000):
            data = random.Random(size).randbytes(size)
            self.open(f, [(1, []), (0, [])], sm.OPL4, ram=data, address=0x200000 + size)
            self.assertEqual(bytes(e.wave_ram[0x200000 + size:0x200000 + 2 * size]), data)
            self.assertEqual(e.wave_ram[0x200000 + 2 * size], 0)
            self.play(e, f)

    def test_underrun_is_counted(self) -> None:
        e, f = self.start(sm.AY)
        steps = [(1, [(AY0, reg, i & 15) for reg in range(14)]) for i in range(1500)] + [(0, [])]
        self.open(f, steps, sm.AY)
        self.assertEqual(f.call("music_play"), OK)
        f.run(16)                                           # служба 16 секунд не подливает
        self.assertEqual(f.music_pump(), OK)
        view = f.music()
        self.assertEqual(view["state"], PLAYING)
        self.assertGreater(view["missed"], 100)
        self.play(e, f, 1)
        self.assertLess(f.music()["missed"], view["missed"] + 5)

    def test_reset_of_evo_ends_the_music(self) -> None:
        e, f = self.start(sm.AY)
        self.open(f, self.steady(self.ALL[sm.AY]), sm.AY)
        self.play(e, f, 0.2)
        self.restart(e, f)
        self.assertEqual(f.music_pump(), SESSION)
        self.assertEqual((f.music()["state"], f.music()["error"]), (FAILED, SESSION))
        self.assertEqual(f.music_pump(), OK)
        self.open(f, self.steady(self.ALL[sm.AY], 5), sm.AY)
        self.play(e, f)

    def test_wrong_songs(self) -> None:
        e, f = self.start(sm.AY)
        for cards, rate in ((0, 50), (sm.GS, 50), (32, 50), (sm.AY, 0)):
            self.assertEqual(f.music_open([(0, [])], cards, rate=rate), PARAM)
            self.assertEqual(f.music()["state"], CLOSED)
        self.open(f, [(0, [])], sm.AY)                      # пустая песня
        self.play(e, f)

    def test_items_wait_for_room(self) -> None:
        """Записей больше, чем помещается: лишние ждут, и на паузе их больше не берут — памяти на них нет."""
        e, f = self.start(sm.AY)
        steps = [(1, [(AY0, reg, i & 15) for reg in range(14)]) for i in range(3000)] + [(0, [])]
        self.assertEqual(f.music_open(steps, sm.AY), OK)
        waiting = len(f.items)
        self.assertGreater(waiting, 0)
        self.assertEqual(f.music()["room"], 0)
        for _ in range(3):
            f.run(0.1)
            self.assertEqual(f.music_pump(), OK)
        self.assertEqual(len(f.items), waiting)
        self.play(e, f, 1)
        self.assertLess(len(f.items), waiting)
        self.assertEqual(f.music()["missed"], 0)

    def test_song_that_comes_slowly(self) -> None:
        """Проигрыватель присылает записи понемногу и вовремя: они не лежат в службе, пока не наберётся кусок."""
        e, f = self.start(sm.AY)
        self.assertEqual(f.music_open([(1, [])] * 25 + [(1, [(AY0, 0, 0)])], sm.AY), OK)       # полсекунды запаса
        self.assertEqual(f.call("music_play"), OK)
        mark, want = len(e.sound), []
        for i in range(30):
            want.append(i + 1)
            f.items = bytes([AY0, 0, i + 1, 0, 0xF0, 5, 0, 0])                       # ещё 0,1 с
            f.music_feed()
            f.run(0.1)
            self.assertEqual(f.music_pump(), OK)
        self.assertEqual(f.music()["missed"], 0)
        got = [v for _, c, r, v in decode(e.sound, mark) if (c, r) == (AY0, 0) and v]
        self.assertEqual(got, want[:len(got)])
        self.assertGreater(len(got), 24)


class GeneralSoundTest(SoundTest):
    def load(self, f, data: bytes, piece: int) -> None:
        self.assertEqual(f.call("gs_begin"), OK)
        for at in range(0, len(data), piece):
            part = data[at:at + piece]
            self.assertEqual(f.call("gs_feed", part, len(part)), OK)
        self.assertEqual(f.call("gs_finish"), OK)

    def test_module(self) -> None:
        e, f = self.start(sm.AY | sm.GS)
        rng = random.Random(1)
        for size, piece in ((1, 1), (3000, 512), (5000, 5000), (2028, 1014)):
            data = rng.randbytes(size)
            self.load(f, data, piece)
            self.assertEqual((e.gs.module, e.gs.playing), (data, True))
        self.assertEqual(f.call("gs_pause"), OK)
        self.assertFalse(e.gs.playing)
        self.assertEqual(f.call("gs_resume"), OK)
        self.assertTrue(e.gs.playing)
        e.gs.where = (12, 63)
        out = (ct.c_uint8 * 2)()
        self.assertEqual((f.call("gs_where", out), tuple(out)), (OK, (12, 63)))
        self.assertEqual(f.call("gs_stop"), OK)
        self.assertEqual((e.gs.playing, e.gs.module), (False, b""))

    def test_no_card(self) -> None:
        e, f = self.start(sm.AY)
        start = e.now
        self.assertEqual(f.call("gs_begin"), WAIT_OVER)
        self.assertLess(e.now - start, 5 * SECOND)

    def test_ports_and_screen_still_work(self) -> None:
        e, f = self.start(sm.AY | sm.GS)
        self.load(f, b"M.K." * 100, 400)
        self.assertEqual(f.order(SCREEN, b"\0")[0], OK)
        self.assertEqual(f.order(PORTS, bytes([2, 0xBB, 0]))[0], OK)


if __name__ == "__main__":
    unittest.main()
