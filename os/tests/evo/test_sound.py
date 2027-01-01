"""Музыка на звуковых картах Evo: код службы evosound против настоящего OS.SPG.

Чего ждать от микросхем, считает сама проверка по шагам песни.
"""
import ctypes as ct
import itertools
import math
import random
import unittest

from bench import MEMORY, OK, PARAM, SECOND, SESSION, WAIT_OVER
from machine import SD1, EvoTest
import sound_model as sm
from os_model import LINE, PORTS, SCREEN, midi_bytes
from sound_model import AY0, AY1, FM0, FM1, OPL0, OPL1, SAA1, WAVE, decode

CLOSED, PAUSED, PLAYING, FINISHED, FAILED = range(5)
MIDI = 0x80                                                                             # EVO_CARD_MIDI
TURBO = 0x20                                                                            # EVO_CARD_TURBO: две AY


class SoundTest(EvoTest):
    def start(self, which: int = 15, turbo: bool = True, wake: float = 0, disks=(SD1,), absent: int | None = 0xFF, old: bool = False):
        """old — служба evo думает, что OS.SPG — версии 0.5, как в old_agent."""
        e, f = self.machine(*disks, start=False)
        e.cards(which, turbo, wake, absent)
        f.mangle = (lambda code, payload: payload[:2] + b"\5" + payload[3:] if code == 0x47 else payload) if old else None
        self.meet(e, f)
        f.mangle = None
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
            result, cards, count, pages, blind, late = f.cards()
            self.assertEqual((result, late), (OK, 0), f.logs)
            two = turbo or which & sm.FM
            multi = which & sm.MULTI
            self.assertEqual((cards & (sm.SAA | MIDI), blind), (sm.SAA | MIDI, 0) if multi else (0, sm.SAA | MIDI))
            self.assertEqual(cards & ~(sm.SAA | MIDI), which & ~(sm.SAA | sm.MULTI) | (TURBO if two else 0) | (sm.OPL3 if which & sm.OPL4 else 0))
            self.assertEqual(count, 2 if two else 1)
            self.assertEqual(pages, 15 if which & sm.GS else 0)
            self.assertEqual(e.heard()["ay"], [b"\0\0\0"] * 4)

    def test_every_set_of_cards(self) -> None:
        for fm, opl, gs in itertools.product((0, sm.FM), (0, sm.OPL4), (0, sm.GS)):
            if not (fm and opl and not gs or fm and gs and not opl):        # эти два — ничего нового
                self.check(sm.AY | fm | opl | gs, bool(fm))

    def test_multisound(self) -> None:
        """Плату ZX-MultiSound узнают — а с ней и SAA1099, и синтезатор MIDI, которых самих не видно."""
        self.check(sm.AY | sm.FM | sm.GS | sm.SAA | sm.MULTI, True)

    def test_old_agent_has_no_midi(self) -> None:
        for multi in (0, sm.MULTI):
            e, f = self.start(sm.AY | sm.FM | multi, old=True)
            _, cards, _, _, blind, late = f.cards()
            self.assertEqual((cards | blind) & (sm.SAA | MIDI), sm.SAA)
            self.assertEqual(late, MIDI if multi else 0)                                # плата есть, а говорить с её синтезатором некому
            self.assertEqual(any("MIDI SAM2695 needs OS.SPG 0.7, the Evo runs 0.5" in line for line in map(str, f.logs)), bool(multi), f.logs)
            self.assertEqual(f.call("music_open", MIDI, 1000, 20), PARAM)
            e.lost.clear()

    def test_turbosound_without_fm(self) -> None:
        self.check(sm.AY, True)

    def test_opl3_is_not_moonsound(self) -> None:
        self.check(sm.AY | sm.OPL3, False)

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
        for cards, rate in ((0, 50), (sm.AY | sm.GS, 50), (MIDI | sm.AY, 50), (MIDI, 0), (sm.AY, 0), (sm.GS, 0)):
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


class LevelTest(SoundTest):
    """Громкость. Каждый шаг песни кончается меткой — своим номером в регистре, который ни на что не влияет: по меткам видно, что ни один шаг
    не пропал и не повторился, а в микросхемах к этому мигу стоит ровно то, что должно."""
    MARK = {AY0: 6, FM0: 6, SAA1: 0x1A, OPL0: 2}

    def fade(self, percent: int) -> tuple[float, int]:
        gain = (percent / 100) ** 3
        return gain, 127 if not percent else min(127, round(-20 * math.log10(gain) / 0.75))

    def heard(self, chip: int, regs: dict) -> set:
        """Регистры громкости операторов, которые слышны."""
        out = set()
        if chip in (FM0, FM1):
            slots = {0: 0, 2: 4, 1: 8, 3: 12}                                           # операторы 1, 2, 3, 4 — в регистрах 40, 48, 44, 4C
            for channel in range(3):
                scheme = regs.get((chip, 0xB0 + channel), 0) & 7
                count = [1, 1, 1, 1, 2, 3, 3, 4][scheme]
                heard = {1: (3,), 2: (1, 3), 3: (1, 2, 3), 4: (0, 1, 2, 3)}[count]
                out |= {0x40 + channel + slots[operator] for operator in heard}
        if chip in (OPL0, OPL1):
            four = regs.get((OPL1, 4), 0) if regs.get((OPL1, 5), 0) & 1 else 0
            for channel in range(9):
                first, bit = 0x40 + channel // 3 * 8 + channel % 3, channel % 3 + (3 if chip == OPL1 else 0)
                own = regs.get((chip, 0xC0 + channel), 0) & 1
                if channel < 6 and four >> bit & 1:
                    pair = regs.get((chip, 0xC0 + channel % 3), 0) & 1, regs.get((chip, 0xC3 + channel % 3), 0) & 1
                    all_four = {(0, 0): (3,), (1, 0): (0, 3), (0, 1): (1, 3), (1, 1): (0, 2, 3)}[pair]
                    out |= {first + 3 * (operator & 1) for operator in all_four if operator // 2 == channel // 3}
                elif channel >= 7 and chip == OPL0 and regs.get((OPL0, 0xBD), 0) & 0x20:
                    out |= {first, first + 3}
                else:
                    out |= {first + 3} | ({first} if own else set())
        return out

    def quiet(self, regs: dict, percent: int, waves: bool) -> dict:
        """Что должно стоять в регистрах громкости."""
        gain, down = self.fade(percent)
        steps, out = (down + 2) // 4, {}
        loud = {chip: self.heard(chip, regs) for chip in (FM0, FM1, OPL0, OPL1)}
        for (chip, reg), value in regs.items():
            if chip <= FM1 and reg in (8, 9, 10):
                out[chip, reg] = (0 if not percent else value) if value & 16 and down else max(0, (value & 15) - steps) if down else value
            elif chip in (FM0, FM1) and 0x40 <= reg < 0x50:
                out[chip, reg] = value & 128 | min(127, (value & 127) + down) if reg in loud[chip] and down else value
            elif chip == SAA1 and reg < 6:
                out[chip, reg] = int((value >> 4) * gain + .5) << 4 | int((value & 15) * gain + .5)
            elif chip in (OPL0, OPL1) and 0x40 <= reg < 0x56:
                out[chip, reg] = value & 0xC0 | min(63, (value & 63) + down) if reg in loud[chip] and not waves else value
            elif chip == WAVE and reg in (0xF8, 0xF9):
                sides = [7 if side == 7 or not percent else min(6, side + steps) for side in (value & 7, value >> 3 & 7)]
                out[chip, reg] = sides[0] | sides[1] << 3 if down else value
        return out

    def check(self, cards: int, chips: dict, levels=(50, 100, 80, 0, 30), old: bool = False, first: int = 100, seed: int = 1) -> None:
        """chips — в какие регистры каких микросхем пишет случайная песня; первая из них носит метку."""
        e, f = self.start(sm.AY | cards if cards != TURBO else sm.AY, turbo=True, old=old)
        rng, mark = random.Random(seed), next(iter(chips))
        steps, states, regs = [], [], {}
        for number in range(250):
            writes = [(chip, rng.choice(chips[chip]), rng.randint(0, 255)) for chip in (rng.choice(list(chips)) for _ in range(rng.randint(0, 6)))]
            regs = regs | {(chip, reg): value for chip, reg, value in writes}
            states.append(regs)
            steps.append((1, [*writes, (mark, self.MARK[mark], number + 1)]))                 # ноль пишет сброс микросхем
        steps += [(1, []), (0, [])]
        f.call("music_level", first)
        self.open(f, steps, cards)
        start, changes = len(e.sound), []
        for percent in levels:
            self.play(e, f, 0.55)
            changes.append((e.now, percent))
            f.call("music_level", percent)
        self.play(e, f)
        self.assertEqual(f.music()["missed"], 0) if old else self.assertLess(f.music()["missed"], 12 * len(levels))

        waves, now, percent, number, late = bool(cards & sm.OPL4), {}, first, 0, []
        for time, chip, reg, value in decode(e.sound, start):
            now[chip, reg] = value
            if (chip, reg) != (mark, self.MARK[mark]) or (number == 0 and value != 1):
                continue
            if number == len(states):
                break                                                                   # песня кончилась, дальше карты глушат
            self.assertEqual(value, number + 1, "шаги идут подряд")
            fits = lambda percent: all(now[key] == value for key, value in self.quiet(states[number], percent, waves).items())
            if not fits(percent):
                self.assertTrue(changes, f"шаг {number}: громкость {percent}, а стоит {now}")
                when, percent = changes.pop(0)
                self.assertTrue(fits(percent), f"шаг {number}: ждали громкость {percent}; {[(k, v, now[k]) for k, v in self.quiet(states[number], percent, waves).items() if now[k] != v]}")
                late.append((time - when) / SECOND)
            number += 1
        self.assertEqual((number, changes), (len(states), []))
        self.assertLess(max(late), 0.75 if old else 0.17)

    SSG = (*range(6), 7, 8, 9, 10, 8, 9, 10)
    TL = tuple(0x40 + i for i in range(15) if i & 3 != 3)
    OPL = tuple(0x40 + i for i in range(22) if i & 7 < 6)

    def test_ay(self) -> None:
        self.check(TURBO, {AY0: self.SSG, AY1: self.SSG})

    def test_turbosound_fm(self) -> None:
        self.check(sm.FM, {FM0: (*self.SSG, *self.TL, 0xB0, 0xB1, 0xB2, 0x30, 0x50), FM1: (*self.SSG, *self.TL, 0xB0, 0xB1, 0xB2, 0xA4)})

    def test_saa(self) -> None:
        self.check(sm.SAA, {SAA1: (*range(6), 8, 9, 0x14)}, levels=(50, 100, 80, 0, 60))

    def test_opl3(self) -> None:
        """Каналы из двух и четырёх операторов и ударные: слышны каждый раз разные операторы."""
        for seed in (1, 2):
            self.check(sm.OPL3, {OPL0: (*self.OPL, *range(0xC0, 0xC9), 0xBD, 0x20), OPL1: (*self.OPL, *range(0xC0, 0xC9), 4, 5, 0xA0)}, seed=seed)

    def test_opl4(self) -> None:
        """У MoonSound есть общий регулятор — и операторов не трогаем."""
        self.check(sm.OPL4, {OPL0: (*self.OPL, 0xC0, 0xBD), OPL1: (*self.OPL, 0xC0, 0xA0), WAVE: (0xF8, 0xF9, 0x50)})

    def test_song_starts_quiet(self) -> None:
        self.check(TURBO, {AY0: self.SSG, AY1: self.SSG}, levels=(60,), first=20)

    def test_old_agent(self) -> None:
        """OS.SPG 0.5 забывать не умеет: музыку ей дают на полсекунды вперёд, и громкость слышна через полсекунды."""
        self.check(TURBO, {AY0: self.SSG, AY1: self.SSG}, old=True)

    def test_on_pause(self) -> None:
        """Ползунок крутили на паузе — и до начала песни, и посреди неё."""
        e, f = self.start(sm.AY)
        self.open(f, [(1, [(AY0, 8, 15), (AY1, 9, 12), (AY1, 0, i)]) for i in range(100)] + [(0, [])], TURBO)
        f.run(0.1)
        self.assertEqual(f.music_pump(), OK)
        f.call("music_level", 50)
        self.play(e, f, 0.5)
        self.assertEqual((e.chips[AY0][8], e.chips[AY1][9]), (9, 6))
        self.assertEqual(f.call("music_pause"), OK)
        for percent in (100, 80):
            f.call("music_level", percent)
            f.run(0.1)
            self.assertEqual(f.music_pump(), OK)
        self.assertEqual((e.chips[AY0][8], e.chips[AY1][9]), (0, 0))
        self.assertEqual(f.call("music_play"), OK)
        f.run(0.1)
        self.assertEqual((e.chips[AY0][8], e.chips[AY1][9]), (13, 10))
        self.play(e, f)
        got = [v for _, c, r, v in decode(e.sound) if (c, r) == (AY1, 0)]
        self.assertEqual(sorted(set(got)), list(range(100)))


RESET = bytes((0xF0, 0x7E, 0x7F, 9, 1, 0xF7))                                           # General MIDI с начала
# Параметр Dream 375F = 30: реверберация и хорус включены, эквалайзер — нет: он поднял бы басы и верха вдвое, и плотная песня хрипела бы.
TUNED = [bytes((0xB0, number, value)) for number, value in ((99, 0x37), (98, 0x5F), (6, 0x30), (101, 127), (100, 127))]


def loud(percent: int) -> bytes:
    """Общая громкость синтезатора: он возводит число в квадрат, а наша кривая — куб."""
    return bytes((0xF0, 0x7F, 0x7F, 4, 1, 0, int(127 * (percent / 100) ** 1.5 + 0.5), 0xF7))


def messages(data: bytes) -> list[bytes]:
    """Поток байтов — на сообщения. Вставили одно внутрь другого — не разберётся."""
    out, at = [], 0
    while at < len(data):
        first = data[at]
        assert first & 0x80, f"сообщение начинается не со своего первого байта: {data[at:at + 8].hex()}"
        size = data.index(0xF7, at) - at + 1 if first == 0xF0 else 2 if first >> 4 in (0xC, 0xD) else 3
        one = data[at:at + size]
        assert not any(b & 0x80 for b in (one[1:-1] if first == 0xF0 else one[1:])), f"в сообщении чужой байт: {one.hex()}"
        out.append(one)
        at += size
    return out


class MidiTest(SoundTest):
    """Синтезатор MIDI. Что он услышал, говорит его провод — вывод порта A второй AY."""

    def pack(self, song: list[tuple[int, list[bytes]]]) -> bytes:
        """song — [(мс, сообщения этого мига)] по порядку."""
        out, now = b"", 0
        for at, notes in song:
            out += bytes([0xF0]) + (at - now).to_bytes(3, "little") if at > now else b""
            now = at
            for one in notes:
                for i in range(0, len(one), 3):
                    part = one[i:i + 3]
                    out += bytes([0x20 + len(part)]) + part.ljust(3, b"\0")
        return out + b"\xFF\0\0\0"

    def song(self, seed: int, count: int, heavy: bool = False) -> list[tuple[int, list[bytes]]]:
        rng = random.Random(seed)
        song, at = [], 0
        for i in range(count):
            some = [bytes((rng.choice((0x80, 0x90, 0xB0, 0xE0)) | rng.randint(0, 15), rng.randint(0, 119), rng.randint(0, 127)))
                    for _ in range(rng.randint(0, 12 if heavy else 3))]
            if i % 25 == 0:
                some.append(b"\xF0" + bytes(rng.randint(0, 127) for _ in range(rng.randint(3, 60))) + b"\xF7")
            if i % 9 == 0:
                some.append(bytes((0xC0 | rng.randint(0, 15), rng.randint(0, 127))))
            song.append((at, some))
            at += rng.randint(1, 40)
        return song

    def begin(self, song: list, level: int = 100):
        e, f = self.start(sm.AY | sm.FM)
        f.call("music_level", level)
        self.assertEqual(f.call("music_open", MIDI, 1000, 1), OK)
        self.assertEqual(f.music()["state"], PAUSED)
        f.items = self.pack(song)
        f.music_feed()
        return e, f

    def told(self, e, mark: int = 0) -> bytes:
        return bytes(value for _, value in midi_bytes(e.sound[mark:]))

    def test_song(self) -> None:
        for seed, heavy in ((1, False), (2, True)):
            song = self.song(seed, 120, heavy)
            e, f = self.begin(song)
            self.assertEqual(f.music()["position"], 0)
            self.play(e, f)
            heard = midi_bytes(e.sound)
            data = bytes(value for _, value in heard)
            ahead = RESET + loud(100) + b"".join(TUNED)
            want = ahead + b"".join(one for _, notes in song for one in notes)
            self.assertEqual(data[:len(want)], want)
            self.assertEqual(f.music()["missed"], 0)
            # Каждое сообщение начинается в свой миг, а если байты до него ещё не ушли — сразу за ними. На тик уходит не больше
            # шести байтов целыми кусками по три, поэтому медленнее четырёх на тик не бывает.
            start, i, busy = heard[len(ahead)][0], len(ahead), 0.0
            first = song[next(i for i, (_, notes) in enumerate(song) if notes)][0]
            for at, notes in song:
                for one in notes:
                    due = (at - first) / 1000
                    came = (heard[i][0] - start) / SECOND
                    self.assertGreater(came, due - 0.004, f"сообщение на {at} мс сказано раньше срока: в {came * 1000:.1f}")
                    due = max(due, busy)
                    self.assertLess(came, due + 0.006, f"сообщение на {at} мс: сказано в {came * 1000:.1f}, ждали в {due * 1000:.1f}")
                    busy = due + len(one) * 0.00256 / 4
                    i += len(one)
            self.assertAlmostEqual(f.music()["position"], song[-1][0], delta=30)

    def test_reset_is_waited_for(self) -> None:
        """После сброса синтезатор молчит десятую долю секунды: раньше ему ничего не говорят, а время песни стоит."""
        e, f = self.begin([(0, [b"\x90\x3C\x64"]), (500, [b"\x80\x3C\x00"])])
        self.play(e, f)
        heard = midi_bytes(e.sound)
        self.assertGreater((heard[len(RESET)][0] - heard[len(RESET) - 1][0]) / SECOND, 0.09)
        self.assertAlmostEqual((heard[32][0] - heard[29][0]) / SECOND, 0.5, delta=0.004)
        self.assertGreater((heard[29][0] - heard[28][0]) / SECOND, 0.018)               # и эффекты он меняет не мгновенно

    def test_level_while_it_plays(self) -> None:
        """Громкость крутят на ходу: сообщение о ней не попадает внутрь чужого, а песня не теряет ни байта и не отстаёт."""
        song = self.song(5, 200)
        e, f = self.begin(song, 70)
        self.assertEqual(f.call("music_play"), OK, f.logs)
        levels, rng = [70], random.Random(8)
        while f.music()["state"] == PLAYING:
            if rng.random() < 0.3 and f.music()["position"] < song[-1][0] - 500:
                levels.append(rng.randint(0, 100))
                f.call("music_level", levels[-1])
            f.run(0.1)
            self.assertEqual(f.music_pump(), OK, f.logs)
        data = self.told(e)
        whole = messages(data)
        self.assertEqual(whole[0], RESET)
        volume = [one[6] for one in whole if one[:6] == loud(0)[:6]]
        said = [loud(p)[6] for p in levels]
        self.assertGreater(len(volume), len(said) // 2)
        self.assertEqual(volume[-1], said[-1])
        place = 0
        for one in volume:                                      # сказаны по порядку; пропустить можно — новое сменило прежнее
            place = said.index(one, place)
        notes = [one for one in whole[1:] if one[:6] != loud(0)[:6]]
        want = [*TUNED, *(one for _, some in song for one in some)]
        self.assertEqual(notes[:len(want)], want)
        self.assertAlmostEqual(f.music()["position"], song[-1][0], delta=30)

    def test_level_before_the_song(self) -> None:
        """Ползунок крутили, пока песня стоит: синтезатор слышит одну громкость — последнюю."""
        e, f = self.begin([(i * 20, [bytes((0x90, 60, i))]) for i in range(50)], 100)
        for percent in (90, 30, 55):
            f.call("music_level", percent)
            f.run(0.1)
            self.assertEqual(f.music_pump(), OK)
        self.play(e, f)
        self.assertEqual(messages(self.told(e))[:8], [RESET, loud(55), *TUNED, bytes((0x90, 60, 0))])

    def test_pause_and_jump(self) -> None:
        """Пауза — «замолчать» на всех каналах; дальше — с того же места. Перемотка — всё с начала, со сбросом."""
        silence = [bytes((0xB0 | c, 120, 0)) for c in range(16)]
        song = [(i * 20, [bytes((0x90 | i % 16, 60, i % 128))]) for i in range(100)]
        e, f = self.begin(song)
        self.play(e, f, 0.8)
        self.assertEqual(f.call("music_pause"), OK)
        for percent in (60, 40, 20):                            # на паузе ползунок двигают сколько угодно
            f.call("music_level", percent)
            f.run(0.1)
            self.assertEqual(f.music_pump(), OK)
        before = messages(self.told(e))
        self.assertEqual(before[-16:], silence)
        f.run(0.3)
        self.play(e, f)
        whole = messages(self.told(e))
        self.assertEqual(whole[len(before)], loud(20))
        self.assertEqual([one for one in whole if one[0] >> 4 == 9], [notes[0] for _, notes in song])
        mark = len(e.sound)
        self.assertEqual(f.call("music_flush"), OK)
        f.items = self.pack(song[:10])
        f.music_feed()
        self.play(e, f)
        again = messages(self.told(e, mark))
        again = again[again.index(RESET):]
        self.assertEqual(again[1:17], [loud(20), *TUNED, *(notes[0] for _, notes in song[:10])])
        e.lost.clear()                                          # «замолчать» — 15 мс подряд: прерывание может пропасть, но музыка стоит

    def test_foreign_items(self) -> None:
        """Записи для других карт синтезатору не мешают."""
        e, f = self.begin([])
        self.assertEqual(f.call("music_flush"), OK)
        f.items = bytes((0, 8, 15, 0, 0x23, 0x90, 60, 100, 0x20, 1, 2, 3, 0xF0, 20, 0, 0, 0xFF, 0, 0, 0))
        f.music_feed()
        self.play(e, f)
        whole = messages(self.told(e))
        self.assertEqual(whole[whole.index(RESET):][:8], [RESET, loud(100), *TUNED, bytes((0x90, 60, 100))])
        e.lost.clear()


class GeneralSoundTest(SoundTest):
    """Модуль идёт тем же потоком: размер, файл, с какого места играть, время, конец. Время песни служба считает сама."""

    def song(self, data: bytes, place: tuple | None = (0, 6, 125), steps: int = 50, size: int | None = None, end: bool = True) -> bytes:
        """steps — сколько шагов по 20 мс идёт песня; place=None — «играть» пока не говорят."""
        out = b"" if data is None else bytes([0x10]) + (len(data) if size is None else size).to_bytes(3, "little")
        for at in range(0, len(data or b""), 3):
            out += bytes([0x11]) + data[at:at + 3].ljust(3, b"\0")
        if place:
            out += bytes([0x12, *place]) + bytes([0xF0, 20, 0, 0]) * steps
        return out + (bytes([0xFF, 0, 0, 0]) if end and place else b"")

    def begin(self, f, items: bytes) -> None:
        self.assertEqual(f.call("music_open", sm.GS, 1000, 20), OK)
        f.items = items
        f.music_feed()

    def test_module(self) -> None:
        e, f = self.start(sm.AY | sm.GS)
        rng = random.Random(1)
        for size in (1, 3000, 1002, 5000):
            data = rng.randbytes(size)
            self.begin(f, self.song(data))
            self.assertEqual((e.gs.module, e.gs.playing), (data + bytes(-size % 3), False))
            self.assertEqual(f.call("music_play"), OK)
            start = e.now
            self.assertTrue(e.gs.playing)
            while f.music()["state"] == PLAYING:
                f.run(0.05)
                self.assertEqual(f.music_pump(), OK)
                self.assertAlmostEqual(f.music()["position"], (e.now - start) / SECOND * 1000, delta=60)
            self.assertEqual((f.music()["state"], f.music()["position"], e.gs.playing), (FINISHED, 1000, False))
        f.call("music_stop")
        self.assertEqual(e.gs.module, b"")

    def test_play_while_it_loads(self) -> None:
        """«Играть» говорят раньше, чем файл дошёл: песня начинается, когда карта готова, и время идёт с этого мига."""
        e, f = self.start(sm.GS)
        items = self.song(bytes(6000))
        self.begin(f, items[:4000])
        self.assertEqual(f.call("music_play"), OK)
        f.run(0.5)
        self.assertEqual((f.music_pump(), f.music()["position"], e.gs.playing), (OK, 0, False))
        f.items = items[4000:]
        f.music_feed()
        self.assertTrue(e.gs.playing)
        f.run(0.3)
        self.assertEqual(f.music_pump(), OK)
        self.assertAlmostEqual(f.music()["position"], 300, delta=30)

    def test_pause_and_jump(self) -> None:
        e, f = self.start(sm.GS)
        self.begin(f, self.song(bytes(900), steps=200))
        f.call("music_play")
        f.run(0.5)
        self.assertEqual(f.call("music_pause"), OK)
        at = f.music()["position"]
        self.assertAlmostEqual(at, 500, delta=40)
        f.run(0.5)
        self.assertEqual((f.music_pump(), f.music()["position"], e.gs.playing), (OK, at, False))
        self.assertEqual(f.call("music_play"), OK)
        f.run(0.2)
        f.music_pump()
        self.assertAlmostEqual(f.music()["position"], at + 200, delta=40)
        # Перемотка: файл карта помнит. На паузе она молчит, пока не велят играть.
        for paused in (False, True):
            if paused:
                f.call("music_pause")
            self.assertEqual(f.call("music_flush"), OK)
            f.items = self.song(None, (9, 3, 140), steps=10)
            f.music_feed()
            self.assertEqual((e.gs.playing, f.music()["position"]), (False, 0))
            self.assertEqual(f.call("music_play"), OK)
            self.assertEqual((e.gs.playing, e.gs.place), (True, (9, 3, 140)))
        for _ in range(4):
            f.run(0.06)
            f.music_pump()
        self.assertEqual((f.music()["state"], f.music()["position"]), (FINISHED, 200))

    def test_begins_in_the_middle(self) -> None:
        """Карта начинает только с начала: пока не перешла, её не слышно."""
        e, f = self.start(sm.GS)
        self.begin(f, self.song(bytes(900), (5, 4, 130)))
        f.call("music_play")
        heard = [volume for _, playing, volume, place in e.gs.history if playing and place[0] != 5]
        self.assertEqual((heard, e.gs.volume, e.gs.place), ([0], 64, (5, 4, 130)))

    def test_level(self) -> None:
        e, f = self.start(sm.GS)
        f.call("music_level", 50)
        self.begin(f, self.song(bytes(900), steps=400))
        f.call("music_play")
        self.assertEqual(e.gs.volume, 8)
        for percent, want in ((100, 64), (80, 33), (10, 1), (0, 0)):
            f.call("music_level", percent)
            f.run(0.05)
            f.music_pump()
            self.assertEqual(e.gs.volume, want)

    def test_tells_only_a_little_ahead(self) -> None:
        """О песне рассказывают вперёд на десять секунд, не больше."""
        e, f = self.start(sm.GS)
        self.begin(f, self.song(bytes(90), steps=1000))
        self.assertAlmostEqual(len(f.items), 500 * 4, delta=8)
        f.call("music_play")
        f.run(1)
        f.music_pump()
        self.assertAlmostEqual(len(f.items), 450 * 4, delta=8)

    def test_too_big(self) -> None:
        """Файл больше памяти карты (в модели 15 страниц): отказ до загрузки, а не после неё."""
        e, f = self.start(sm.GS)
        self.begin(f, self.song(bytes(9), size=15 * 32768 + 16385))
        self.assertEqual((f.music()["state"], f.music()["error"], e.gs.data), (FAILED, MEMORY, []))

    def test_flush_before_it_is_loaded(self) -> None:
        e, f = self.start(sm.GS)
        self.begin(f, self.song(bytes(900), None))
        self.assertNotEqual(f.call("music_flush"), OK)

    def test_no_card(self) -> None:
        e, f = self.start(sm.AY)
        start = e.now
        self.assertEqual(f.call("music_open", sm.GS, 1000, 20), WAIT_OVER)
        self.assertLess(e.now - start, 6 * SECOND)

    def test_evo_is_reset(self) -> None:
        e, f = self.start(sm.GS)
        self.begin(f, self.song(bytes(900)))
        f.call("music_play")
        self.restart(e, f)
        self.assertEqual(f.music_pump(), SESSION)
        self.assertEqual(f.music()["state"], FAILED)

    def test_ports_and_screen_still_work(self) -> None:
        e, f = self.start(sm.AY | sm.GS)
        self.begin(f, self.song(b"M.K." * 100))
        self.assertEqual(f.order(SCREEN, b"\0")[0], OK)
        self.assertEqual(f.order(PORTS, bytes([2, 0xBB, 0]))[0], OK)


if __name__ == "__main__":
    unittest.main()
