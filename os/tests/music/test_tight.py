"""Песни, когда память почти кончилась: её заняли другие программы.

Память платы общая, и модуль формата может остаться без неё в любую минуту. Песня тогда либо играет, либо не открывается со словами «не
хватает памяти». Упасть модуль не может. Сколько памяти занято, меняем понемногу: каждый раз она кончается в другом месте разбора.
"""
import unittest

import tunes
from bench import ABI, MusicTest, media, np
from board import Board
from host import OsError
from moontunes import MWM, song
from test_ay import psg
from test_ay import tone as ay_tone
from test_moon import ROM, TONE, rom
from test_sid import tone as sid_tone


class TightTest(unittest.TestCase):
    def tight(self, module: str, data: bytes, levels: range) -> None:
        """Открыть, послушать, перемотать — при каждом из этих уровней: сколько килобайтов занято сверх обычного."""
        stand, told = type("Stand", (MusicTest,), {"MODULES": (module,)}), []
        for busy in levels:
            board = Board(more=busy)
            bench = stand("stop")                                                       # не проверка, а только её стенд
            bench.setUp()
            try:
                one = bench.open(f"a.{module}", data)
                self.assertGreater(np.abs(bench.samples(one, bench.read(one, 200000))).max(), .001)
                bench.do("SEEK", one.number, 300)
                bench.read(one, 60000)
                bench.close(one)
                told.append("играет")
            except OsError as why:
                self.assertEqual(why.status, ABI["OS_E_NO_MEMORY"], busy)
                told.append("нет памяти")
            finally:
                bench.doCleanups()
                board.off()
        self.assertEqual(set(told), {"играет", "нет памяти"}, told)                     # оба исхода встретились: мерили там, где тесно

    def test_song_of_many_sounds(self) -> None:
        self.tight("tracker", tunes.many_sounds(100, 9000), range(12900, 17300, 190))

    def test_mp3(self) -> None:
        self.tight("mp3", media("tight.mp3", "-c:a", "libmp3lame"), range(15000, 17200, 110))

    def test_flac(self) -> None:
        self.tight("flac", media("tight.flac", "-c:a", "flac"), range(15000, 17200, 110))

    def test_ay(self) -> None:
        self.tight("ay", psg(ay_tone(0, 400), *[{}] * 199), range(15000, 17200, 110))

    def test_sid(self) -> None:
        """У этой песни память уходит на метки для перемотки: каждая — копия всей машины."""
        self.tight("sid", sid_tone(), range(13000, 17200, 190))

    def test_opl4(self) -> None:
        """ПЗУ OPL4 — два мегабайта, и лежит оно в памяти один раз; ОЗУ модуль берёт, только если у песни есть свои звуки. 30.12.2026 на плате было
        свободно 13 МБ, а модулю понадобилось почти семь, и плеер просил закрыть другие программы, хотя открыт был он один."""
        stand = type("Stand", (MusicTest,), {"MODULES": ("opl",)})
        own = song(MWM, [{(0, 0): 49}, {}], order=(0, 1), begin=[1] * 24, numbers=[176], kit="TONE", volumes=[0])
        for data, file, there, most in ((song(MWM, [{(0, 0): 40}, {}], order=(0, 1), begin=[1] * 24), ROM, rom(), 2900), (own, "/evo/TONE.MWK", TONE, 800)):
            board = Board(more=9000)
            bench = stand("stop")
            bench.setUp()
            try:
                bench.files.files[file] = there
                one = bench.open("a.mwm", data)
                self.assertGreater(np.abs(bench.samples(one, bench.read(one, 200000))).max(), .001)
                self.assertLess(board.held("opl", most=True), most)
                self.assertEqual(board.refused(), [])
                bench.close(one)
            finally:
                bench.doCleanups()
                board.off()


if __name__ == "__main__":
    unittest.main()
