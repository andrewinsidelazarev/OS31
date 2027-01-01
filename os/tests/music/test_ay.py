"""Модуль ay: песни для AY-3-8910, TurboSound и TurboSound FM.

Записи в регистры и звук FM сверены с проигрывателем TSFM.ELF для платы ESP32-S3: двадцать шесть тысяч настоящих песен и случайные из
`aytunes.py` дают одно и то же. Самих песен и того проигрывателя в репозитории нет, поэтому здесь лежат ОТПЕЧАТКИ сверенного звука —
`aytunes.json`. Новые отпечатки (после сверки с эталоном!):

  python test_ay.py --new
"""
import random
import struct
import sys
import unittest

import aytunes
from bench import ABI, F32, HERE, LEVELS, PrintsTest, np, renew
from host import OsError

RATE = 44100
CLOCK = 1773400                                                                        # частота AY в ZX Spectrum 128
AY, TURBO, FM = ABI["EVO_CARD_AY"], ABI["EVO_CARD_TURBO"], ABI["EVO_CARD_FM"]
AY0, AY1, FM0, FM1, WAIT = (ABI[f"SOUND_{name}"] for name in ("AY0", "AY1", "FM0", "FM1", "WAIT"))


def psg(*ticks: dict) -> bytes:
    """Запись регистров: на каждый тик — словарь {регистр: значение}. Метка стоит и до первого тика, и после последнего."""
    return b"PSG\x1A" + bytes(12) + b"\xFF" + b"".join(b"".join(map(bytes, tick.items())) + b"\xFF" for tick in ticks) + b"\xFD"


def tone(voice: int, period: int, volume: int = 15) -> dict:
    """Гудок одного голоса, остальные молчат."""
    return {2 * voice: period & 255, 2 * voice + 1: period >> 8, 7: 0x3F & ~(1 << voice), 8 + voice: volume}


def loudest(sound: np.ndarray, rate: int = RATE) -> float:
    """Самая громкая частота, Гц."""
    power = np.abs(np.fft.rfft(sound * np.hanning(len(sound))))
    return int(power.argmax()) * rate / len(sound)


def power(sound: np.ndarray) -> float:
    return float(np.sqrt((sound ** 2).mean()))


class AyTest(PrintsTest):
    MODULES = ("ay",)
    PRINTS = HERE / "aytunes.json"
    MAKERS = aytunes.MAKERS
    SEEDS = {"pt3": range(16), "six": range(6), "ts": range(4), "pt2": range(10), "stc": range(10), "psg": range(4), "tfd": range(6), "tfc": range(8), "mtc": range(3)}
    NAMES = {"six": "pt3"}                                                               # у этих сочинений своего расширения нет

    def open(self, name: str, data: bytes, **more):
        stem, kind = name.rsplit(".", 1)
        return super().open(f"{stem}.{self.NAMES.get(kind, kind)}", data, **more)

    def test_editors(self) -> None:
        for kind in ("pt3", "pt2", "stc"):
            self.same(kind)

    def test_turbosound(self) -> None:
        for kind in ("six", "ts"):
            self.same(kind)

    def test_records(self) -> None:
        for kind in ("psg", "tfd"):
            self.same(kind)

    def test_fm(self) -> None:
        self.same("tfc")

    def test_chest(self) -> None:
        self.same("mtc")

    def test_tone_and_place(self) -> None:
        """Гудок звучит на своей высоте. Голос A — слева, C — справа, B — посередине."""
        for voice, (left, right) in enumerate(((1, 0), (1, 1), (0, 1))):
            one, sound = self.whole("a.psg", psg(tone(voice, 400), *[{}] * 99))
            self.assertEqual((one.length, one.rate, one.sample, one.voices, one.cards), (2000, RATE, F32, 3, AY))
            self.assertEqual(len(sound), 2 * RATE)
            both = [power(sound[RATE // 2:, side]) for side in (0, 1)]
            for side, wanted in enumerate((left, right)):
                if wanted:
                    self.assertAlmostEqual(loudest(sound[RATE // 2:, side]), CLOCK / 16 / 400, delta=.7)
                    self.assertGreater(both[side], .05)
                else:
                    self.assertLess(both[side], 1e-6)
        self.assertLessEqual(np.abs(sound).max(), .8911)

    def test_square(self) -> None:
        """Гудок — ровные ступеньки: одни нечётные обертона, каждый слабее в свой номер раз, и никакого лишнего писка."""
        period = 252                                                                     # период гудка почти ровно сто отсчётов
        _, sound = self.whole("b.psg", psg(tone(0, period), *[{}] * 199))
        part = sound[RATE:2 * RATE, 0] * np.blackman(RATE)
        found = np.abs(np.fft.rfft(part)) ** 2
        base = CLOCK / 16 / period
        peak = [np.sqrt(found[int(base * n) - 4:int(base * n) + 6].sum()) for n in range(1, 20)]
        for n in range(3, 20, 2):
            self.assertAlmostEqual(peak[0] / peak[n - 1] / n, 1, delta=.01)
        for n in range(2, 20, 2):
            self.assertLess(peak[n - 1], peak[0] * 1e-3)
        found[[int(base * n) + i for n in range(1, int(RATE / 2 / base) + 1) for i in range(-4, 6) if int(base * n) + i < len(found)]] = 0
        self.assertLess(np.sqrt(found[20:20000].max()), peak[0] * 1.2e-3)

    def test_envelope_and_noise(self) -> None:
        """Огибающая: пила вниз повторяется каждые 256 · период тактов. Шум: слышны все частоты сразу."""
        period = 6927                                                                    # один зубец в секунду
        _, sound = self.whole("c.psg", psg({7: 0x3E, 0: 20, 8: 16, 11: period & 255, 12: period >> 8, 13: 8}, *[{}] * 149))
        loud = [power(sound[int(at * RATE):int(at * RATE) + 2000, 0]) for at in (.02, .3, .6, .9, 1.02)]
        self.assertGreater(loud[0], 2 * loud[1])
        self.assertGreater(loud[1], 2 * loud[2])
        self.assertGreater(loud[2], 2 * loud[3])
        self.assertAlmostEqual(loud[4] / loud[0], 1, delta=.15)
        _, sound = self.whole("d.psg", psg({7: 0x37, 6: 1, 8: 15}, *[{}] * 99))
        found = np.abs(np.fft.rfft(sound[RATE // 2:RATE // 2 + RATE, 0])) ** 2
        parts = [found[at:at + 2000].mean() for at in range(1000, 15000, 2000)]
        self.assertLess(max(parts) / min(parts), 3)

    def test_volume(self) -> None:
        """Тихая песня и громкая звучат почти одинаково, а внутри одной тихая нота остаётся тихой."""
        quiet, loud = (self.whole("e.psg", psg(tone(1, 300, volume), *[{}] * 249))[1] for volume in (11, 15))
        self.assertAlmostEqual(power(quiet) / power(loud), 1, delta=.1)
        _, sound = self.whole("e.psg", psg(tone(1, 300, 15), *[{}] * 149, tone(1, 300, 9), *[{}] * 149))
        self.assertAlmostEqual(power(sound[4 * RATE:5 * RATE]) / power(sound[RATE:2 * RATE]), .205, delta=.01)

    def test_card(self) -> None:
        """Что о песне узнаёт проигрыватель и что — библиотека, которой звук не нужен."""
        wanted = {"pt3": (3, "AY-3-8910", AY, "PT3"), "six": (6, "TurboSound: 2 × AY", TURBO, "PT3"), "ts": (6, "TurboSound: 2 × AY", TURBO, "PT3"), "pt2": (3, "AY-3-8910", AY, "PT2"),
                  "stc": (3, "AY-3-8910", AY, "STC"), "tfd": (6, "TurboSound FM: 2 × YM2203", FM, "TFD"), "tfc": (6, "TurboSound FM: 2 × YM2203", FM, "TFC"), "mtc": (12, "2 × AY + 2 × YM2203", FM, "MTC")}
        for kind, (voices, chip, cards, name) in wanted.items():
            data = aytunes.MAKERS[kind](3)
            for mode in ("PCM", "ABOUT"):
                one = self.open(f"f.{kind}", data, mode=mode)
                self.assertEqual((one.number > 0, one.title, one.voices, one.chip, one.cards), (mode == "PCM", "Проверка 3", voices, chip, cards), kind)
                self.assertEqual(one.artist, "" if kind in ("pt2", "stc") else "Сочинитель", kind)
                self.assertEqual(one.format, name.lower())
                self.assertGreater(one.length, 1000)
                self.assertLess(one.loop, one.length)
                if one.number:
                    self.close(one)

    def test_wrong_name(self) -> None:
        """Расширение врёт, но файл узнаётся и сам."""
        for name, kind in (("g.pt2", "pt3"), ("g.stc", "pt2"), ("g.pt1", "stc"), ("g.pt3", "tfc"), ("g.stp", "psg")):
            self.assertGreater(self.open(name, aytunes.MAKERS[kind](5), mode="ABOUT").length, 0, name)

    def registers(self, raw: bytes, units: int, until: float = 1e9) -> tuple:
        """Что стоит в регистрах карты, когда прошло `until` секунд: словарь и сколько всего прошло."""
        regs, time = {}, 0
        for chip, register, value, extra in struct.iter_unpack("<4B", raw):
            if chip == WAIT:
                time += (register | value << 8 | extra << 16) / units
                if time > until + 1e-6:
                    break
            elif chip in (FM0, FM1) and register == 0x28:
                regs[chip, register, value & 3] = value >> 4
            else:
                regs[chip, register] = value
        return regs, time

    def test_chips(self) -> None:
        """Записи для настоящей карты: те же, что в файле, и в своё время."""
        ticks = [tone(0, 400), {}, {8: 12}, {13: 9, 11: 5}, {}, {8: 0}]
        one = self.open("h.psg", psg(*ticks), mode="CHIPS", cards=AY)
        self.assertEqual((one.rate % 50, one.step * 50, one.length), (0, one.rate, 120))
        found, now = [{}], 0
        for chip, register, value, extra in struct.iter_unpack("<4B", self.read(one)):
            if chip == WAIT:
                now += register | value << 8 | extra << 16
                found.append({})
            else:
                self.assertEqual(chip, AY0)
                found[-1][register] = value
        self.assertEqual(found, [*ticks, {}])
        self.assertEqual(now, 6 * one.step)
        chips = {"six": (TURBO, {AY0, AY1}), "tfc": (FM, {FM0, FM1}), "mtc": (FM, {FM0, FM1})}  # у TurboSound FM голоса AY — часть YM2203
        for kind, (cards, wanted) in chips.items():
            data = aytunes.MAKERS[kind](2)
            one = self.open(f"i.{kind}", data, mode="CHIPS", cards=cards)
            regs, time = self.registers(self.read(one), one.rate)
            self.assertEqual({key[0] for key in regs}, wanted)
            self.assertAlmostEqual(time * 1000, one.length, delta=1)
            self.close(one)
            one = self.open(f"i.{kind}", data, mode="CHIPS", cards=255 & ~cards)
            self.assertEqual((one.sample, one.cards), (F32, cards))                      # нужной карты нет — придут отсчёты
            self.close(one)

    def test_seek(self) -> None:
        """С любого места песня звучит так же, как если бы до него доиграли."""
        for kind, seed in (("pt3", 4), ("tfc", 1), ("mtc", 1)):
            data = aytunes.MAKERS[kind](seed)
            _, wanted = self.whole(f"j.{kind}", data)
            one = self.open(f"j.{kind}", data)
            for part in (.6, .1, .35, 0):
                at = self.do("SEEK", one.number, int(one.length * part))[0][0]
                self.assertAlmostEqual(at, one.length * part, delta=21)
                sound = self.samples(one, self.read(one, RATE * 8))
                frame = round(at * RATE / 1000)
                there = wanted[frame:frame + len(sound)]
                # Начальная фаза гудка и шума зависит от того, что было раньше, поэтому сравниваем громкость, а не отсчёты.
                size = RATE // 5
                for begin in range(size, len(there) - size, size):
                    self.assertAlmostEqual(power(sound[begin:begin + size]), power(there[begin:begin + size]), delta=.06, msg=(kind, part, begin))
            self.close(one)

    def test_seek_chips(self) -> None:
        """После прыжка карта узнаёт всё, что стоит в регистрах."""
        for kind, cards in (("pt3", AY), ("tfd", FM), ("mtc", FM)):
            data = aytunes.MAKERS[kind](3)
            one = self.open(f"k.{kind}", data, mode="CHIPS", cards=cards)
            whole = self.read(one)
            for part in (.7, .2):
                at = self.do("SEEK", one.number, int(one.length * part))[0][0] / 1000
                wanted, _ = self.registers(whole, one.rate, at + .1)
                found, _ = self.registers(self.read(one), one.rate, .1)
                differ = {key: (value, found.get(key)) for key, value in wanted.items() if found.get(key) != value and key[1] != 13 and not (key[0] in (FM0, FM1) and key[1] & 0xFC in (0xA4, 0xAC))}
                self.assertEqual(differ, {}, (kind, part))
            self.close(one)

    def test_levels(self) -> None:
        """Столбик у каждого голоса свой: играет один средний."""
        one = self.open("l.psg", psg(tone(1, 300, 12), *[{}] * 20))
        self.read(one)
        found = LEVELS.unpack(self.do("LEVELS", one.number, room=LEVELS.size)[1])
        self.assertEqual((found[1], *found[2][:3]), (3, 0, 12 * 17, 0))

    def test_spoiled(self) -> None:
        """Испорченные и обрезанные файлы: отказ или звук, но не падение (падения считает стенд)."""
        noise = random.Random(31)
        played = 0
        for kind, make in aytunes.MAKERS.items():
            good = make(5)
            for turn in range(24):
                bad = bytearray(good)
                for _ in range(noise.choice((1, 5, 40))):
                    bad[noise.randrange(len(bad) if turn % 2 else min(len(bad), 400))] = noise.randrange(256)
                if turn % 4 == 3:
                    del bad[noise.randrange(len(bad)):]
                played += self.survives(f"x.{kind}", bytes(bad), noise)
        self.assertGreater(played, 60)

    def test_rubbish(self) -> None:
        """Случайные байты под именем каждого редактора: ни один не должен упасть или задуматься навсегда."""
        noise = random.Random(7)
        for kind in "pt3 pt2 pt1 stc stp st3 asc as0 psc psm sqt gtr ftc ts tfc tfd mtc psg vtx fxm fls ay tfe".split():
            for size in (0, 1, 60, 400, 3000, 20000):
                self.survives(f"y.{kind}", noise.randbytes(size), noise)
                self.survives(f"y.{kind}", bytes(noise.choice((0, 0, 0, 1, 255, noise.randrange(256))) for _ in range(size)), noise)

    def survives(self, name: str, data: bytes, noise: random.Random) -> bool:
        try:
            one = self.open(name, data)
        except OsError as why:
            self.assertIn(why.status, (ABI["OS_E_BAD_VALUE"], ABI["OS_E_NOT_FOUND"], ABI["OS_E_NO_MEMORY"]), name)
            return False
        self.assertTrue(np.isfinite(self.samples(one, self.read(one, 400000))).all())
        self.do("SEEK", one.number, noise.randrange(one.length + 1))
        self.read(one, 60000)
        self.close(one)
        return True


if __name__ == "__main__":
    if "--new" in sys.argv:
        renew(AyTest())
    else:
        unittest.main()
