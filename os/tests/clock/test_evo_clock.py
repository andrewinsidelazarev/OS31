"""Часы Evo и время ОС: настоящие службы clock и evoclock, а Evo — заменитель. Приказы самой Evo проверяет tests/evo."""
import sys
import time
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host")]

import host                                                                             # noqa: E402
from fakes import Settings                                                              # noqa: E402
from host import ABI, Module, Service                                                   # noqa: E402

CELLS = {0: "second", 2: "minute", 4: "hour", 7: "day", 8: "month", 9: "year"}


class Evo(Service):
    """Служба evo и микросхема часов за ней."""

    def __init__(self, shows: str, session: int = 1) -> None:
        self.watchers, self.session, self.sets, self.cells = [], session, 0, None      # cells — показать вместо времени вот это
        self.asked = 0
        self.put(datetime.fromisoformat(shows))
        super().__init__("evo", "evo", self.answer)

    def put(self, shows: datetime) -> None:
        self.base = shows - timedelta(seconds=time.monotonic())

    def shows(self) -> datetime:
        return self.base + timedelta(seconds=time.monotonic())

    def turn(self, session: int) -> None:
        self.session = session
        for port in self.watchers:
            self.post(port, ABI["EVO_CHANGED"], session, 0)

    def answer(self, request, data):
        if request.code == ABI["EVO_WATCH"]:
            self.watchers.append(request.passed)
            return 0, (), b""
        if request.code == ABI["EVO_STATE"]:
            return 0, (self.session, 0, 2, 0), b""
        if not self.session:
            return ABI["OS_E_IO"], (ABI["EVO_E_TIMEOUT"],), b""
        if request.arg[0] == ABI["EVO_ORDER_CELLS_GET"]:
            self.asked += 1
            if self.cells:
                cells = self.cells.pop(0) if isinstance(self.cells, list) else self.cells
                return 0, (), bytes(cells[cell] for cell in data)
            now = self.shows()
            value = lambda cell: 2 if cell == 11 else getattr(now, CELLS[cell]) % 100   # noqa: E731
            return 0, (), bytes(value(cell) // 10 << 4 | value(cell) % 10 for cell in data)
        assert request.arg[0] == ABI["EVO_ORDER_CELLS_SET"], request.arg
        cells = {cell: (value >> 4) * 10 + (value & 15) for cell, value in zip(data[::2], data[1::2])}
        self.put(datetime(2000 + cells[9], cells[8], cells[7], cells[4], cells[2], cells[0]))
        self.sets += 1
        return 0, (), b""


class EvoClockTest(unittest.TestCase):
    def start(self, shows: str, zone: str = "Rome", session: int = 1, cells=None, **settings) -> None:
        self.settings, self.evo = Settings(clock_zone=zone, **settings), Evo(shows, session)
        self.evo.cells = cells
        self.parts = [self.settings, self.evo, Module("clock"), Module("evoclock")]
        self.user = host.Client("user", host.SERVICE, "clock")
        self.port = self.user.open("clock")

    def tearDown(self) -> None:
        self.user.stop()
        for part in reversed(self.parts):
            part.stop()

    def clock(self) -> tuple[datetime, int]:
        """Время ОС по Гринвичу и пояс."""
        seconds, _, zone, _ = self.user.call(self.port, ABI["CLOCK_GET"])[0]
        return datetime.fromtimestamp(seconds, timezone.utc).replace(tzinfo=None), zone

    def network(self, utc: str) -> None:
        self.user.call(self.port, ABI["CLOCK_SET"], int(datetime.fromisoformat(utc + "+00:00").timestamp()), 0, ABI["CLOCK_FROM_NETWORK"])

    def until(self, condition, timeout: float = 5) -> None:
        end = time.monotonic() + timeout
        while not condition():
            self.assertLess(time.monotonic(), end, (self.clock(), self.evo.shows()))
            time.sleep(0.05)

    def near(self, a: datetime, b: str) -> bool:
        return abs((a - datetime.fromisoformat(b)).total_seconds()) < 4

    def test_summer_start_up(self) -> None:
        self.start("2027-07-10 12:00:00")                                               # летом до Гринвича — два часа
        self.until(lambda: self.near(self.clock()[0], "2027-07-10 10:00:00"))
        self.assertEqual((self.clock()[1], self.evo.sets), (120, 0))

    def test_winter_start_up(self) -> None:
        self.start("2026-12-24 21:49:00")
        self.until(lambda: self.near(self.clock()[0], "2026-12-24 20:49:00"))
        self.assertEqual((self.clock()[1], self.evo.sets), (60, 0))

    def test_network_corrects_evo(self) -> None:
        self.start("2026-12-24 20:49:00")
        self.until(lambda: self.clock()[0].year == 2026)
        self.network("2026-12-24T20:49:00")
        self.until(lambda: self.near(self.evo.shows(), "2026-12-24 21:49:00"))
        self.assertEqual(self.evo.sets, 1)

    def test_summer_comes(self) -> None:
        self.start("2027-03-28 01:59:57")                                               # сети нет: время — от самой Evo
        self.until(lambda: self.near(self.clock()[0], "2027-03-28 00:59:57"))
        self.until(lambda: self.near(self.evo.shows(), "2027-03-28 03:00:02"), timeout=9)
        self.assertEqual((self.clock()[1], self.evo.sets), (120, 1))
        self.assertTrue(self.near(self.clock()[0], "2027-03-28 01:00:02"))

    def test_winter_comes_without_evo(self) -> None:
        self.start("2027-10-31 02:59:58", session=0)                                    # на Evo работает WC
        self.network("2027-10-31T00:59:58")
        self.until(lambda: self.clock()[1] == 60)
        self.assertEqual(self.evo.sets, 0)
        self.evo.turn(2)
        self.until(lambda: self.evo.sets == 1)
        self.assertLess(abs((self.evo.shows() - self.clock()[0]).total_seconds() - 3600), 2)

    def test_winter_came_while_off(self) -> None:
        """Последний раз часы Evo сверяли летом, а включили зимой и без сети: они спешат на час, и служба это знает."""
        self.start("2026-12-24 22:49:00", evoclock_zone="120")
        self.until(lambda: self.near(self.evo.shows(), "2026-12-24 21:49:02"))
        self.assertTrue(self.near(self.clock()[0], "2026-12-24 20:49:02"))
        self.assertEqual((self.clock()[1], self.evo.sets), (60, 1))
        self.until(lambda: self.settings.text("evoclock.zone") == "60")

    def test_zone_is_kept(self) -> None:
        """Пояс записывается один раз, а выбранный человеком город за перевод стрелок не принимается, даже если разница — час."""
        self.start("2026-12-24 21:49:00")
        self.until(lambda: self.settings.text("evoclock.zone") == "60")
        self.settings.put("clock.zone", "Kyiv")
        self.until(lambda: self.settings.text("evoclock.zone") == "120")
        self.until(lambda: self.near(self.clock()[0], "2026-12-24 19:49:01"))
        self.assertEqual((self.evo.sets, self.settings.log.count("evoclock.zone")), (0, 2))

    def test_another_city(self) -> None:                                                # переехали: стрелки на Evo верные, Гринвич — другой
        self.start("2026-12-24 21:00:00", zone="Rome")
        self.until(lambda: self.near(self.clock()[0], "2026-12-24 20:00:00"))
        self.settings.put("clock.zone", "Moscow")
        self.until(lambda: self.near(self.clock()[0], "2026-12-24 18:00:00"))
        self.assertEqual(self.evo.sets, 0)

    def test_binary_clock(self) -> None:                                                # числа в часах — не по цифрам, а целиком
        self.start("2026-01-01 00:00:00", cells={0: 45, 2: 30, 4: 17, 7: 22, 8: 12, 9: 26, 11: 6})
        self.until(lambda: self.near(self.clock()[0], "2026-12-22 16:30:45"))

    def test_dead_clock(self) -> None:
        """Батарейка села, или в часах чепуха: времени у ОС нет, а пришло из сети — часы Evo ставятся."""
        for cells in (dict.fromkeys(CELLS, 0xFF), dict.fromkeys(CELLS, 0), {0: 0, 2: 0, 4: 0x24, 7: 1, 8: 1, 9: 0x26}, {0: 0, 2: 0, 4: 0, 7: 0x31, 8: 2, 9: 0x26}):
            self.start("2026-01-01 00:00:00", cells=cells | {11: 2})
            self.until(lambda: self.evo.asked)
            time.sleep(0.1)
            self.assertEqual((self.user.call(self.port, ABI["CLOCK_GET"])[0][3], self.evo.sets), (0, 0), cells)
            self.evo.cells = None
            self.network("2026-12-24T20:49:00")
            self.until(lambda: self.near(self.evo.shows(), "2026-12-24 21:49:00"))
            self.assertEqual(self.evo.sets, 1)
            self.tearDown()
        self.start("2026-12-24 21:49:00")

    def test_second_changes_while_reading(self) -> None:
        """Чтение попало на смену минуты: первые секунды — 59, последние — 00. Прочитано заново."""
        class Torn(dict):
            """Секунды здесь читают дважды, и второй раз они другие."""
            seen = 0

            def __getitem__(self, cell: int) -> int:
                if cell == 0:
                    self.seen += 1
                    return 0x59 if self.seen == 1 else 0
                return super().__getitem__(cell)
        after = {0: 0, 2: 9, 4: 7, 7: 6, 8: 0x12, 9: 0x26, 11: 2}
        self.start("2026-01-01 00:00:00", cells=[Torn(after | {2: 8}), after])
        self.until(lambda: self.near(self.clock()[0], "2026-12-06 06:09:00"))

    def test_person_forbids_reading(self) -> None:
        self.start("2026-12-24 21:49:00", **{"evoclock.read": "no"})
        self.until(lambda: self.evo.asked)
        time.sleep(0.2)
        self.assertEqual(self.user.call(self.port, ABI["CLOCK_GET"])[0][3], 0)
        self.settings.put("evoclock.read", "yes")
        self.until(lambda: self.near(self.clock()[0], "2026-12-24 20:49:00"))

    def test_person_forbids_setting(self) -> None:
        self.start("2026-12-24 20:49:00", **{"evoclock.write": "no"})
        self.until(lambda: self.clock()[0].year == 2026)
        self.network("2026-12-24T20:49:00")
        time.sleep(0.5)
        self.assertEqual(self.evo.sets, 0)
        self.settings.put("evoclock.write", "yes")
        self.until(lambda: self.near(self.evo.shows(), "2026-12-24 21:49:00"))


if __name__ == "__main__":
    unittest.main()
