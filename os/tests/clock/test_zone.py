"""Часовые пояса службы clock. Образец — таблицы самой Windows (icu.dll)."""
import ctypes
import sys
import time
import unittest
from datetime import datetime, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host")]

import host                                                                             # noqa: E402
from fakes import Settings                                                              # noqa: E402
from host import ABI, Module                                                            # noqa: E402

REGION = {"Almaty": "Asia", "Baku": "Asia", "Dubai": "Asia", "Irkutsk": "Asia", "Kamchatka": "Asia", "Krasnoyarsk": "Asia", "Novosibirsk": "Asia", "Omsk": "Asia",
          "Shanghai": "Asia", "Tashkent": "Asia", "Tbilisi": "Asia", "Tokyo": "Asia", "Vladivostok": "Asia", "Yakutsk": "Asia", "Yekaterinburg": "Asia", "Yerevan": "Asia",
          "Chicago": "America", "Denver": "America", "Los Angeles": "America", "New York": "America", "Sydney": "Australia"}

OLD = {"Kyiv": "Kiev"}                                                                  # так город записан в самих таблицах


class Windows:
    """Сколько минут от Гринвича в этом городе в эту секунду."""

    def __init__(self, name: str) -> None:
        self.icu, self.status = ctypes.WinDLL("icu.dll"), ctypes.c_int(0)
        self.icu.ucal_open.restype = ctypes.c_void_p
        self.calendar = ctypes.c_void_p(self.icu.ucal_open(ctypes.c_wchar_p(name), -1, b"en", 1, ctypes.byref(self.status)))
        assert self.status.value <= 0, name

    def minutes(self, seconds: int) -> int:
        self.icu.ucal_setMillis(self.calendar, ctypes.c_double(seconds * 1000.0), ctypes.byref(self.status))
        total = sum(self.icu.ucal_get(self.calendar, field, ctypes.byref(self.status)) for field in (15, 16))  # пояс и летняя поправка
        assert self.status.value <= 0
        return total // 60000


class ZoneTest(unittest.TestCase):
    def setUp(self) -> None:
        self.settings, self.clock = Settings(), Module("clock")
        self.user = host.Client("user", host.SERVICE, "clock")
        self.port = self.user.open("clock")

    def tearDown(self) -> None:
        for part in (self.user, self.clock, self.settings):
            part.stop()

    def at(self, seconds: int) -> int:
        self.user.call(self.port, ABI["CLOCK_SET"], seconds, 0, ABI["CLOCK_FROM_USER"])
        minutes = self.user.call(self.port, ABI["CLOCK_GET"])[0][2]
        return minutes - (1 << 32) if minutes >> 31 else minutes

    def choose(self, zone: str) -> None:
        self.settings.put("clock.zone", zone)
        for _ in range(3):
            self.user.call(self.port, ABI["CLOCK_GET"])                                 # событие о настройке пришло раньше этих вызовов

    def test_cities(self) -> None:
        names = []
        while True:
            try:
                names.append(self.user.call(self.port, ABI["CLOCK_PLACE"], len(names), room=40)[1].decode())
            except host.OsError as error:
                self.assertEqual(error.status, ABI["OS_E_NOT_FOUND"])
                break
        self.assertEqual(names, sorted(names))
        first, last = (int(datetime(year, 10, 2, tzinfo=timezone.utc).timestamp()) for year in (2026, 2030))
        for name in names:
            if name == "Almaty":                                                         # с 1 марта 2024 года здесь +5, а таблицы Windows бывают старше
                self.choose(name)
                self.assertEqual(self.at(first), 300)
                continue
            self.choose(name)
            right = Windows("UTC" if name == "UTC" else f"{REGION.get(name, 'Europe')}/{OLD.get(name, name.replace(' ', '_'))}")
            before = right.minutes(first)
            self.assertEqual(self.at(first), before, name)
            for day in range(first, last, 86400):
                now = right.minutes(day)
                if now == before and (day - first) % (86400 * 61):
                    continue
                self.assertEqual(self.at(day), now, (name, day))
                if now != before:                                                       # перевод — в эти сутки: найти секунду
                    low, high = day - 86400, day
                    while high - low > 1:
                        middle = (low + high) // 2
                        low, high = (middle, high) if right.minutes(middle) == before else (low, middle)
                    self.assertEqual((self.at(high - 1), self.at(high)), (before, now), (name, high))
                before = now

    def test_other_forms(self) -> None:
        winter, summer = 1798027323, 1814000000
        for zone, expected in {"60": (60, 60), "-210": (-210, -210), "rome": (60, 120), "new_york": (-300, -240), "<+0330>-3:30": (210, 210),
                               "CET-1CEST,M3.5.0,M10.5.0/3": (60, 120), "NZST-12NZDT,M9.5.0,M4.1.0/3": (780, 720)}.items():
            self.choose(zone)
            self.assertEqual((self.at(winter), self.at(summer)), expected, zone)

    def test_no_summer(self) -> None:
        """Стрелки на лето человек велел не переводить."""
        summer = 1814000000
        self.choose("Rome")
        self.assertEqual(self.at(summer), 120)
        watch = self.user.port()
        self.user.call(self.port, ABI["CLOCK_WATCH"], give=watch)
        self.settings.put("clock.summer", "no")
        self.assertEqual(self.user.receive(watch)[0].arg[1], ABI["CLOCK_ZONE"])
        self.assertEqual(self.at(summer), 60)
        self.settings.put("clock.summer", None)
        self.choose("Rome")
        self.assertEqual(self.at(summer), 120)

    def test_settings_restart(self) -> None:
        """Служба настроек запущена заново — новый город по-прежнему заметят."""
        self.settings.stop(restart=True)
        self.settings = Settings(clock_zone="Rome")
        self.addCleanup(self.settings.stop)
        for _ in range(500):
            if self.settings.watchers:
                break
            time.sleep(0.01)
        self.assertTrue(self.settings.watchers)

    def test_place_tells_its_time(self) -> None:
        self.at(1814000000)                                                             # лето 2027 года
        found = {}
        for i in range(53):
            ret, name = self.user.call(self.port, ABI["CLOCK_PLACE"], i, room=40)
            found[name.decode()] = ret[0], ret[1]
        self.assertEqual((found["Rome"], found["Moscow"], found["New York"]), ((120, 1), (180, 0), (-240 & 0xFFFFFFFF, 1)))

    def test_person_asked(self) -> None:
        """Время, которое поставил человек, сеть сама не трогает. А попросил он сверить — поправит."""
        self.at(1814000000)
        with self.assertRaises(host.OsError):
            self.user.call(self.port, ABI["CLOCK_SET"], 1815000000, 0, ABI["CLOCK_FROM_NETWORK"])
        self.user.call(self.port, ABI["CLOCK_SET"], 1815000000, 0, ABI["CLOCK_FROM_NETWORK"] | ABI["CLOCK_ASKED"])
        seconds, _, _, source = self.user.call(self.port, ABI["CLOCK_GET"])[0]
        self.assertEqual((seconds // 10, source), (181500000, ABI["CLOCK_FROM_NETWORK"]))

    def test_local_time(self) -> None:
        """Местное время — в Гринвич: часы Evo другого не знают, а даты у ОС в эту минуту ещё нет."""
        for zone in ("Rome", "New York", "Sydney", "Moscow", "Lisbon"):
            self.choose(zone)
            wrong = 0
            for utc in range(1798027323, 1798027323 + 86400 * 365, 86400 * 5 + 3600):
                local = utc + self.at(utc) * 60
                self.user.call(self.port, ABI["CLOCK_SET"], local, 0, ABI["CLOCK_FROM_USER"] | ABI["CLOCK_LOCAL"])
                now = self.user.call(self.port, ABI["CLOCK_GET"])[0][0]
                wrong += not 0 <= now - utc <= 1
            self.assertEqual(wrong, 0, zone)
        self.choose("Rome")
        for local, utc in (("2027-03-28T01:59:59", "2027-03-28T00:59:59"), ("2027-03-28T03:00:00", "2027-03-28T01:00:00"),
                           ("2027-10-31T02:30:00", "2027-10-31T00:30:00"), ("2027-10-31T03:00:00", "2027-10-31T02:00:00")):
            local, utc = (int(datetime.fromisoformat(t + "+00:00").timestamp()) for t in (local, utc))
            self.user.call(self.port, ABI["CLOCK_SET"], local, 0, ABI["CLOCK_FROM_USER"] | ABI["CLOCK_LOCAL"])
            self.assertIn(self.user.call(self.port, ABI["CLOCK_GET"])[0][0] - utc, (0, 1))

    def test_nonsense(self) -> None:
        self.choose("Rome")
        for zone in ("", "Atlantis", "CET", "CET-1CEST", "CET-1CEST,M13.1.0,M10.5.0", "9999", "60x", "CET-1CEST,M3.5.0", "x" * 900, "UTC-25"):
            self.choose(zone)
            self.assertEqual(self.at(1798027323), 60, zone)                              # непонятное: пояс прежний
        self.settings.put("clock.zone", None)
        self.choose("0")
        self.assertEqual(self.at(1798027323), 0)


if __name__ == "__main__":
    unittest.main()
