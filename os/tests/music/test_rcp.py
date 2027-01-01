"""Модуль midi: песни программы Recomposer (RCP). Проверяем то, что слышит синтезатор карты: ноты, ручки, особые сообщения.

Разбор сверен на ста двадцати девяти песнях из игр: все их ноты — с отдельным разбором на Python, а длина повтора — с записями микросхем той же
музыки. Самих песен в репозитории нет.
"""
import struct
import unittest

import miditunes
from bench import ABI, np
from host import OsError
from test_midi import BANK, CardBench, Synth

LOOP, ENDS, BAR, END = (0xF9, 0, 0, 0), 0xF8, (0xFD, 0, 0, 0), (0xFE, 0xFE, 0xFE, 0xFE)
QUARTER = 500                                                                           # мс при темпе 120


def track(*code, channel: int = 0, key: int = 0, late: int = 0, mode: int = 0) -> bytes:
    """Команды — четвёрки чисел. «Конец» ставится сам."""
    body = b"".join(map(bytes, code)) + (b"" if code and code[-1] == END else bytes(END))
    return struct.pack("<HBBbBbB", (44 + len(body)) & 0xFFFF, 1, 0, channel, key, late, mode) + b"memo".ljust(36) + body


def rcp(*tracks, base: int = 48, tempo: int = 120, bias: int = 0, title: bytes = b"Station", count: int = 0, ready: dict | None = None) -> bytes:
    """ready: номер → байты заготовленного сообщения."""
    head = bytearray(0x586)
    head[:32] = b"RCM-PC98V2.0(C)COME ON MUSIC\r\n\0\0"
    head[0x20:0x60] = title.ljust(64)
    head[0x1C0], head[0x1E7], head[0x1C1], head[0x1C5], head[0x1E6] = base & 255, base >> 8, tempo, bias & 255, count
    for number, data in (ready or {}).items():
        head[0x406 + 48 * number + 24:0x406 + 48 * number + 24 + len(data)] = data
    return bytes(head) + b"".join(tracks)


class RcpTest(CardBench):
    def hear(self, *tracks, **how) -> tuple[object, Synth]:
        one = self.open("a.rcp", rcp(*tracks, **how), mode="CHIPS", cards=self.CARD)
        return one, self.listen(one)[0]

    def told(self, kind: int, *tracks, **how) -> list:
        """Сообщения этого вида: [(мс, байты после первого)] или, если каналов несколько, вместе с первым."""
        return [(at, *one[1:]) for at, one in self.hear(*tracks, **how)[1].told if one[0] >> 4 == kind]

    def notes(self, *tracks, **how) -> list:
        """[(мс, канал, клавиша, "+" или "-")]"""
        return [(at, one[0] & 15, one[1], "+" if one[0] >> 4 == 9 else "-") for at, one in self.hear(*tracks, **how)[1].told if one[0] >> 4 in (8, 9)]

    def test_about(self) -> None:
        """Название, длина. Японскую подпись ОС прочесть не может: песня останется без названия."""
        data = rcp(track((60, 48, 40, 100)), title=b"Town(Mid Night)")
        for mode, cards in (("ABOUT", 0), ("CHIPS", self.CARD)):
            one = self.open("a.rcp", data, mode=mode, cards=cards)
            self.assertEqual((one.format, one.title, one.loop, one.cards), ("rcp", "Town(Mid Night)", 0, self.CARD))
            self.assertAlmostEqual(one.length, QUARTER + 1500, delta=2)
        self.assertEqual(self.open("a.rcp", rcp(track((60, 48, 40, 100)), title="ﾏﾘｺ".encode("cp932")), mode="ABOUT").title, "")

    def test_notes(self) -> None:
        """Длина ноты не зависит от того, через сколько следующая. Та же нота, пока звучит, — продолжение, а не новый удар."""
        got = self.notes(track((60, 48, 24, 100), (62, 0, 96, 100), (64, 48, 96, 100), (62, 48, 96, 90), (65, 48, 0, 100), (66, 48, 48, 0), (67, 48, 48, 100), (67, 48, 48, 100)))
        self.assertEqual(got, [(0, 0, 60, "+"), (250, 0, 60, "-"), (500, 0, 62, "+"), (500, 0, 64, "+"), (1500, 0, 64, "-"), (2000, 0, 62, "-"),
                               (2500, 0, 67, "+"), (3000, 0, 67, "-"), (3000, 0, 67, "+"), (3500, 0, 67, "-")])
        self.assertEqual(self.notes(track((60, 0, 96, 100)))[-1], (1000, 0, 60, "-"))    # дорожка ждёт последнюю ноту

    def test_tracks(self) -> None:
        """Каналы, сдвиг нот — у всей песни и у дорожки, кроме ударных, — сдвиг по времени, выключенная дорожка и другой канал посреди неё."""
        one = (60, 48, 24, 100)
        got = lambda *tracks, **how: [note[:3] for note in self.notes(*tracks, **how) if note[3] == "+"]
        self.assertEqual(got(track(one, channel=3, key=0x7E), track(one, channel=9, key=0x80), track(one, channel=5, mode=1), track(one, channel=-1), bias=12), [(0, 3, 70), (0, 9, 60)])
        self.assertEqual(got(track(one, late=24), track((61, 48, 24, 100), (62, 48, 24, 100), channel=1, late=-12)), [(0, 1, 61), (250, 0, 60), (375, 1, 62)])
        self.assertEqual(got(track(one, late=-126), track(one, late=24)), [(250, 0, 60), (1354, 0, 60)])   # 130 — это не «назад на 126»: в старых версиях сдвиги без знака…
        self.assertEqual(got(track(one, one, one, late=-108), count=1), [(0, 0, 60)])   # …а в новых это как раз назад: две ноты остались до начала
        self.assertEqual(got(track(one, (0xE6, 0, 11, 0), one, (0xE6, 0, 0, 0), one, (0xE6, 0, 18, 0), one)), [(0, 0, 60), (500, 10, 60), (1500, 1, 60)])
        self.assertEqual(got(track((120, 48, 24, 100), one), bias=10), [(500, 0, 70)])   # выше 127 нот нет, но время идёт

    def test_repeats(self) -> None:
        """Повторы — один в другом — и ссылки на прошлые такты, в том числе на такт, который сам ссылка."""
        keys = lambda *code: [note[2] for note in self.notes(track(*code)) if note[3] == "+"]
        play = lambda key: (key, 12, 6, 100)
        to = lambda at: (0xFC, 0, (at * 4 + 44) & 0xFC, (at * 4 + 44) >> 8)
        self.assertEqual(keys(play(1), LOOP, play(2), LOOP, play(3), (ENDS, 2, 0, 0), (ENDS, 3, 0, 0), play(4)), [1] + [2, 3, 3] * 3 + [4])
        self.assertEqual(keys((ENDS, 2, 0, 0), play(1), LOOP, play(2)), [1, 2])          # половина повтора ничего не значит
        bars = (play(1), play(2), BAR, play(3), BAR, to(0), to(5), play(4), BAR)
        self.assertEqual(keys(*bars), [1, 2, 3, 1, 2, 1, 2, 4])
        # Повтор начался в такте, который играли по ссылке, а кончился после неё.
        self.assertEqual(keys(play(1), LOOP, play(2), BAR, (ENDS, 1, 0, 0), to(0), play(5), (ENDS, 2, 0, 0)), [1, 2, 1, 2, 5, 2, 5])
        with self.assertRaises(OsError):
            self.hear(track(play(1), (0xFC, 0, 0, 0)))
        with self.assertRaises(OsError):
            self.hear(track(play(1), to(1)))                                             # ссылка на саму себя

    def test_endless(self) -> None:
        """Повтор без конца: короткие крутятся, пока не кончится самый длинный, потом песня восемь секунд стихает."""
        long = track((70, 48, 24, 100), LOOP, *[(60 + i, 48, 24, 100) for i in range(8)], (ENDS, 0, 0, 0))
        short = track((0xEB, 48, 7, 90), LOOP, (40, 48, 24, 100), (41, 48, 24, 100), (ENDS, 255, 0, 0), channel=1)
        one, synth = self.hear(long, short)
        self.assertAlmostEqual(one.length, 9 * QUARTER + 8000 + 1500, delta=2)
        self.assertAlmostEqual(one.loop, QUARTER, delta=2)
        keys = [(at, note[1]) for at, note in synth.told if note[0] == 0x90]
        self.assertEqual(keys, [(0, 70)] + [(500 * (i + 1), 60 + i % 8) for i in range(24)])
        self.assertEqual([at for at, note in synth.told if note[0] == 0x91], list(range(500, 12500, 500)))
        loud = [(at, note[2]) for at, note in synth.told if note[:2] == b"\xB1\x0B" and at > 0]
        self.assertEqual((loud[0][0], loud[-1]), (4600, (12500, 0)))
        self.assertEqual([value for _, value in loud], sorted((value for _, value in loud), reverse=True))
        self.assertAlmostEqual(dict(loud)[8500], 45, delta=1)                            # на полпути — половина
        self.assertEqual(self.notes(track((60, 48, 24, 100), LOOP, (ENDS, 0, 0, 0)))[-1], (250, 0, 60, "-"))   # пустой повтор — это конец

    def test_quiet_song(self) -> None:
        """Песня сама убавила общую громкость: стихает с того места, а не с полной. И сброс в начале круга её не возвращает."""
        volume = lambda value: ((0xDF, 0, 0x10, 0x42), (0xDD, 0, 0x40, 0), (0xDE, 0, 4, value))
        reset = (0xDE, 0, 0x7F, 0)
        one, synth = self.hear(track(*volume(64), LOOP, reset, (0xDE, 0, 4, 64), (60, 96, 24, 100), (ENDS, 0, 0, 0)))
        loud = [note[2] for at, note in synth.told if note[:2] == b"\xB0\x0B" and at > 1000]
        self.assertLessEqual(loud[0], 45)
        self.assertEqual((loud, loud[-1]), (sorted(loud, reverse=True), 0))

    def test_tempo(self) -> None:
        """Темп меняют доли от темпа песни в 64-х. Плавная смена: 225 долей по 1/48 четверти при двойке."""
        notes = [(60 + i, 48, 24, 100) for i in range(8)]
        when = lambda *code, **how: [at for at, *_, sign in self.notes(track(*code), **how) if sign == "+"]
        self.assertEqual(when(notes[0], (0xE7, 0, 32, 0), notes[1], notes[2], base=48), [0, 500, 1500])
        self.assertEqual(when(notes[0], notes[1], base=480), [0, 50])
        self.assertEqual(when((0xE7, 0, 75, 0), notes[0], notes[1], tempo=150), [0, 342])  # 150 · 75 / 64 — это 175 ровно
        smooth = when((0xE7, 0, 128, 2), *notes)
        steps = [second - first for first, second in zip(smooth, smooth[1:])]
        self.assertEqual(steps, sorted(steps, reverse=True))
        # Время от начала до доли t, пока темп растёт от 120 до 240 за 225 долей, — логарифм.
        for number, at in enumerate(smooth[:5]):
            self.assertAlmostEqual(at, 60000 / 48 * 225 / 120 * np.log(1 + 48 * number / 225), delta=25)
        self.assertAlmostEqual(steps[-1], 250, delta=1)
        # Новая смена отменяет прежнюю.
        self.assertEqual(when((0xE7, 0, 128, 1), (0xE7, 48, 64, 0), notes[0], notes[1])[1] - when((0xE7, 0, 128, 1), (0xE7, 48, 64, 0), notes[0])[0], 500)

    def test_handles(self) -> None:
        """Ручки, инструмент с банком, колесо, давление."""
        code = ((0xEB, 0, 7, 90), (0xEC, 0, 5, 0), (0xE1, 0, 6, 3), (0xE2, 0, 7, 4), (0xEE, 0, 1, 65), (0xEA, 0, 33, 0), (0xF6, 1, 65, 66), (0xF7, 0, 67, 68), (0xF5, 3, 0, 0), (60, 48, 24, 100))
        _, synth = self.hear(track(*code, channel=2))
        told = [one for _, one in synth.told if one[0] & 15 == 2 and one[:2] != b"\xB2\x0B"]
        self.assertEqual(told[:10], [bytes(one) for one in ((0xB2, 7, 90), (0xC2, 5), (0xB2, 0, 0), (0xB2, 32, 3), (0xC2, 6), (0xB2, 0, 4), (0xB2, 32, 0), (0xC2, 7), (0xE2, 1, 65), (0xD2, 33))])
        self.assertEqual(self.told(0xF, track(*code)), [])

    def test_special(self) -> None:
        """Особые сообщения: заготовленные, из самой дорожки и команды Roland. Проверочную сумму ставим мы."""
        note = (60, 48, 24, 100)
        gs = bytes((0x41, 0x10, 0x42, 0x12, 0x83, 0x40, 0x81, 0x33, 0x80, 0x84, 0xF7, 0x55))
        total = lambda *data: (128 - sum(data)) & 127
        _, synth = self.hear(track((0x92, 0, 5, 1), note, (0x98, 0, 6, 2), (0xF7, 0, 0x41, 0x10), (0xF7, 0, 0x42, 0x12), (0xF7, 0, 0x83, 0x40), (0xF7, 0, 0x81, 0x82), (0xF7, 0, 0x80, 0x84), (0xF7, 0, 0xF7, 0xF7), note,
                                   (0xDF, 0, 0x11, 0x42), (0xDD, 0, 0x40, 1), (0xDE, 0, 0x30, 4), (0xD3, 0, 1, 2), (0xDC, 0, 1, 2), (0xC0, 0, 1, 2), note, channel=1), ready={2: gs})
        wanted = [(0x41, 0x10, 0x42, 0x12, 0x40, 1, 0x33, 5, total(0x40, 1, 0x33, 5)), (0x41, 0x10, 0x42, 0x12, 0x40, 2, 1, 6, total(0x40, 2, 1, 6)), (0x41, 0x11, 0x42, 0x12, 0x40, 1, 0x30, 4, total(0x40, 1, 0x30, 4))]
        self.assertEqual([tuple(one[1:-1]) for one in synth.special], wanted)
        self.assertEqual([at for at, one in synth.told if one[0] == 0xF0], [0, 500, 1000])

    def test_long_track(self) -> None:
        """Размер дорожки — два байта. Больше шестидесяти четырёх килобайтов — ищем её конец сами."""
        huge = track(*[(0xF5, 0, 0, 0)] * 17000, (60, 48, 24, 100))
        self.assertGreater(len(huge), 65536)
        self.assertEqual([note[:3] for note in self.notes(huge, track((62, 48, 24, 100), channel=1)) if note[3] == "+"], [(0, 0, 60), (0, 1, 62)])

    def test_sound(self) -> None:
        """С банком играет сама ОС: у песни без конца последние секунды — всё тише."""
        self.files.files[BANK] = miditunes.sines("Sines")
        one = self.open("a.rcp", rcp(track(LOOP, *[(69, 48, 40, 100)] * 8, (ENDS, 0, 0, 0))))
        self.assertAlmostEqual(one.length, 13500, delta=100)
        sound = self.samples(one, self.read(one))
        loud = [float(np.sqrt((sound[int(at * one.rate):int((at + 1) * one.rate)] ** 2).mean())) for at in range(1, 12)]
        self.assertLess(max(loud[:3]) / min(loud[:3]), 1.05)
        self.assertEqual(loud[3:], sorted(loud[3:], reverse=True))
        self.assertLess(loud[-1], loud[0] * .1)

    def test_seek(self) -> None:
        """Перемотка: дальше те же ноты и те же ручки, что и подряд."""
        data = rcp(track((0xEC, 0, 9, 0), LOOP, *[(60 + i, 48, 24, 100) for i in range(8)], (ENDS, 0, 0, 0)))
        whole = self.listen(self.open("a.rcp", data, mode="CHIPS", cards=self.CARD))[0]
        for ms in (1600, 6100, 0):
            one = self.open("a.rcp", data, mode="CHIPS", cards=self.CARD)
            self.do("SEEK", one.number, ms)
            part, end = self.listen(one, start=ms)
            self.assertEqual([told for told in whole.told if told[0] >= ms and told[1][0] >> 4 in (8, 9)], [told for told in part.told if told[1][0] >> 4 in (8, 9)])
            self.assertEqual((part.programs[0], end), (9, one.length))

    def test_spoiled(self) -> None:
        """Обрезанный и испорченный файл — отказ или музыка, но не сбой."""
        good = rcp(track((0xE7, 0, 90, 3), LOOP, *[(60 + i, 48, 24, 100) for i in range(8)], (ENDS, 0, 0, 0)), track((40, 48, 24, 100), (0x90, 0, 1, 1), channel=9), ready={0: b"\x41\x10\x42\x12\xF7"})
        cut = [good[:size] for size in (27, 28, 600, 0x586, 0x586 + 30, len(good) - 5, len(good) - 60)]
        hurt = [good[:at] + bytes((value,)) + good[at + 1:] for at in (0x1C0, 0x1C1, 0x1E7, *range(0x586, len(good), 3)) for value in (0, 0x7F, 0xF9, 0xFC)]
        for data in cut + hurt:
            try:
                one = self.open("a.rcp", data, mode="CHIPS", cards=self.CARD)
            except OsError as why:
                self.assertIn(why.status, (ABI["OS_E_BAD_VALUE"], ABI["OS_E_NOT_FOUND"]))
            else:
                self.read(one, 4000)
                self.close(one)


if __name__ == "__main__":
    unittest.main()
