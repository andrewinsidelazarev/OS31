"""Служба weather: настоящая служба, а интернет, сеть, часы и настройки — из Python.

Интернет здесь — заменитель службы tls: служба погоды открывает у него соединение, пишет запрос HTTP и читает ответ, как у
настоящей. Ответы составлены по образцу настоящих (Open-Meteo, её справочник мест и wttr.in, снято 27.12.2026 для Рима): те же
слова и вложенность, числа свои. Одни ответы отдаются кусками (chunked), другие — с названной длиной, как у настоящих серверов.
"""
import datetime
import json
import struct
import sys
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host")]

import host                                                                             # noqa: E402
from fakes import Settings                                                              # noqa: E402
from host import ABI, Client, Module, OsError, Service                                  # noqa: E402

W = {name[8:]: value for name, value in ABI.items() if name.startswith("WEATHER_")}     # noqa: E741
REPORT, DAY, PLACE, SOURCE = "<64shBBHHHHHHiI", "<BBBBbbH", "<64s96s4sii", "<24s40s40s"
NOW = int(datetime.datetime(2026, 12, 27, 12, 30, tzinfo=datetime.timezone.utc).timestamp())
ROME = {"id": 3169070, "name": "Рим", "latitude": 41.89193, "longitude": 12.51133, "elevation": 20.0, "feature_code": "PPLC", "country_code": "IT",
        "timezone": "Europe/Rome", "population": 2318895, "postcodes": ["00187"], "country": "Италия", "admin1": "Лацио", "admin2": "Roma"}
ROME_US = {"id": 5134295, "name": "Рим", "latitude": 43.21285, "longitude": -75.45573, "country_code": "US", "timezone": "America/New_York", "country": "США", "admin1": "Нью-Йорк"}


def text(field: bytes) -> str:
    return field.split(b"\0")[0].decode()


def midnight(day: int) -> int:
    """Начало суток в Риме (Гринвич + 1 час), секунды по Гринвичу: 27 декабря 2026 года и дальше."""
    return int(datetime.datetime(2026, 12, 27, tzinfo=datetime.timezone.utc).timestamp()) - 3600 + day * 86400


def meteo(temperature: float = 11.9, code: int = 3) -> dict:
    """Ответ api.open-meteo.com/v1/forecast."""
    days = range(6)
    return {"latitude": 41.923637, "longitude": 12.477454, "generationtime_ms": 0.19, "utc_offset_seconds": 3600, "timezone": "Europe/Rome", "timezone_abbreviation": "GMT+1", "elevation": 18.0,
            "current_units": {"time": "unixtime", "interval": "seconds", "temperature_2m": "°C", "weather_code": "wmo code"},
            "current": {"time": NOW, "interval": 900, "temperature_2m": temperature, "weather_code": code, "is_day": 1, "wind_speed_10m": 2.2, "precipitation": 0.34, "surface_pressure": 1012.2},
            "daily_units": {"time": "unixtime", "weather_code": "wmo code"},
            "daily": {"time": [midnight(day) for day in days], "weather_code": [3, 0, 45, 61, 71, 95], "temperature_2m_max": [12.1, 14.2, 13.3, 14.1, -0.6, 14.0],
                      "temperature_2m_min": [3.4, 4.6, -2.5, 6.0, -7.5, 8.2], "precipitation_sum": [0.0, 0.0, 0.1, 12.34, 3.0, 0.0],
                      "sunrise": [midnight(day) + 7 * 3600 + 37 * 60 for day in days], "sunset": [midnight(day) + 16 * 3600 + 45 * 60 for day in days]}}


def wttr(longitude: str = "12.483", sunrise: str = "07:37 AM", sunset: str = "04:45 PM") -> dict:
    """Ответ wttr.in/…?format=j1: числа там записаны строками."""
    def day(date: str, low: int, high: int, codes: list) -> dict:
        hours = [{"time": str(hour * 300), "tempC": "9", "weatherCode": str(code), "precipMM": "0.5" if code == 302 else "0.0"} for hour, code in enumerate(codes)]
        return {"astronomy": [{"moon_phase": "Waning Gibbous", "sunrise": sunrise, "sunset": sunset}], "avgtempC": "7", "date": date, "hourly": hours, "maxtempC": str(high), "mintempC": str(low)}
    return {"current_condition": [{"FeelsLikeC": "11", "cloudcover": "99", "humidity": "67", "observation_time": "12:19 PM", "precipMM": "0.2", "pressure": "1015", "temp_C": "12",
                                   "weatherCode": "122", "weatherDesc": [{"value": "Overcast "}], "windspeedKmph": "6"}],
            "nearest_area": [{"areaName": [{"value": "Rome"}], "country": [{"value": "Italy"}], "latitude": "41.900", "longitude": longitude}],
            "request": [{"query": "Lat 41.89 and Lon 12.48", "type": "LatLon"}],
            "weather": [day("2026-12-27", 3, 12, [113, 113, 116, 119, 122, 122, 119, 113]), day("2026-12-28", -4, 13, [302] * 8), day("2026-12-29", 5, 9, [227] * 4 + [389] + [227] * 3)]}


class Network(Service):
    """Служба net: от неё нужно одно — знать, есть ли сеть."""

    def __init__(self, online: bool = True) -> None:
        self.online, self.ports = online, []
        super().__init__("net", "net", self.answer)

    def answer(self, request, data):
        if request.code == ABI["NET_WATCH"]:
            self.ports.append(request.passed)
            self.post(request.passed, ABI["NET_CHANGED"], ABI["NET_ONLINE"] if self.online else 0)
        return 0, (), b""

    def turn(self, online: bool) -> None:
        self.online = online
        for port in self.ports:
            self.post(port, ABI["NET_CHANGED"], ABI["NET_ONLINE"] if online else 0)


class Internet(Service):
    """Служба tls и серверы за ней. pages: начало адреса → (число ответа, тело, как отдать: chunked, length или close)."""

    def __init__(self) -> None:
        self.pages, self.asked, self.sockets, self.ports, self.agents = {}, [], {}, [], set()
        super().__init__("tls", "tls", self.answer)

    def page(self, host_name: str, start: str, body, status: int = 200, how: str = "chunked") -> None:
        self.pages[host_name, start] = status, body if isinstance(body, bytes) else json.dumps(body, ensure_ascii=False).encode(), how

    def respond(self, host_name: str, request: bytes) -> bytes:
        head = request.decode().split("\r\n")
        path = head[0].split(" ")[1]
        lines = dict(line.split(": ", 1) for line in head[1:] if line)
        assert head[0].startswith("GET /") and head[0].endswith(" HTTP/1.1") and lines["Host"] == host_name and lines["Connection"] == "close", head
        self.agents.add(lines["User-Agent"])
        self.asked.append((host_name, path))
        found = [page for (name, start), page in self.pages.items() if name == host_name and path.startswith(start)]
        status, body, how = max(found, key=lambda page: len(page[1])) if not found[1:] else found[-1] if found else (404, b"{}", "length")
        first = f"HTTP/1.1 {status} {'OK' if status == 200 else 'Error'}\r\nContent-Type: application/json; charset=utf-8\r\n"
        if how == "chunked":                                                            # кусками по 700 байтов, у первого — пояснение после «;»
            parts = [body[at:at + 700] for at in range(0, len(body), 700)]
            return first.encode() + b"Transfer-Encoding: chunked\r\n\r\n" + b"".join(f"{len(part):x}{';a=b' if not n else ''}\r\n".encode() + part + b"\r\n" for n, part in enumerate(parts)) + b"0\r\n\r\n"
        if how == "length":
            return first.encode() + f"content-length: {len(body)}\r\n\r\n".encode() + body
        return first.encode() + b"\r\n" + body                                          # длина не названа: конец — когда закроют соединение

    def answer(self, request, data):
        code, arg = request.code, request.arg
        if code == ABI["NET_OPEN"]:
            number = len(self.sockets) + 1
            self.sockets[number] = {"host": "", "in": b"", "out": b""}
            return 0, (number,), b""
        socket = self.sockets.get(arg[0])
        if socket is None:
            return ABI["OS_E_BAD_HANDLE"], (), b""
        if code == ABI["NET_CONNECT_TO"]:
            socket["host"] = data.decode()
            self.ports.append(arg[2])
            return 0, (), b""
        if code == ABI["NET_SEND"]:
            socket["in"] += data
            if socket["in"].endswith(b"\r\n\r\n"):
                socket["out"] = self.respond(socket["host"], socket["in"])
            return 0, (len(data),), b""
        if code == ABI["NET_RECEIVE"]:
            part, socket["out"] = socket["out"][:min(request.out_size, 1500)], socket["out"][min(request.out_size, 1500):]
            return 0, (len(part),), part                                                # пусто — сервер закрыл соединение
        return 0, (), b""


class Clock(Service):
    def __init__(self) -> None:
        super().__init__("clock", "clock", lambda request, data: (0, (NOW, 0, 60, ABI["CLOCK_FROM_NETWORK"]), b"") if request.code == ABI["CLOCK_GET"] else (0, (), b""))


class WeatherTest(unittest.TestCase):
    def start(self, online: bool = True, place: tuple = (), **settings) -> None:
        self.settings, self.net, self.internet, self.clock = Settings(**settings), Network(online), Internet(), Clock()
        self.internet.page("api.open-meteo.com", "/v1/forecast", meteo())
        self.internet.page("wttr.in", "/", wttr(*place))
        self.internet.page("geocoding-api.open-meteo.com", "/v1/search", {"results": [ROME, ROME_US], "generationtime_ms": 0.5}, how="length")
        self.service = Module("weather")
        self.program = Client("program", host.PROGRAM, "")
        self.link = self.program.open("weather")
        self.parts = [self.program, self.service, self.clock, self.internet, self.net, self.settings]

    def tearDown(self) -> None:
        for part in getattr(self, "parts", ()):
            part.stop()

    def now(self) -> tuple[int, dict | None, int, int]:
        (state, when, source, _), data = self.program.call(self.link, W["NOW"], room=struct.calcsize(REPORT) + 6 * struct.calcsize(DAY))
        if not data:
            return state, None, when, source
        keys = ("place", "temperature", "sky", "day", "wind", "rain", "pressure", "sunrise", "sunset", "count", "zone", "measured")
        report = dict(zip(keys, struct.unpack_from(REPORT, data)))
        report["place"] = text(report["place"])
        report["days"] = [struct.unpack_from(DAY, data, struct.calcsize(REPORT) + n * struct.calcsize(DAY)) for n in range(report["count"])]
        return state, report, when, source

    def wait(self, state: int, timeout: float = 8) -> dict | None:
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            got = self.now()
            if got[0] == state:
                return got[1]
            time.sleep(0.02)
        self.fail(f"состояние {self.now()[0]}, а ждали {state}; спрошено: {self.internet.asked}")

    def find(self, name: str, language: str = "ru") -> list:
        code = ord(language[0]) | ord(language[1]) << 8 if language else 0
        (count, *_), data = self.program.call(self.link, W["FIND"], code, data=name.encode(), room=10 * struct.calcsize(PLACE))
        size = struct.calcsize(PLACE)
        self.assertEqual(len(data), count * size)
        return [(text(name), text(region), text(country), latitude, longitude) for name, region, country, latitude, longitude in struct.iter_unpack(PLACE, data)]

    def test_program_from_a_disk(self) -> None:
        """Погода названа по месту, где стоит плата. Программе с диска нужно право на сеть."""
        self.start(weather_place="Rome", weather_latitude="41.9", weather_longitude="12.5")
        alien, guest = Client("game", host.PROGRAM, "").placed("/evo/Game.app"), Client("radio", host.PROGRAM, "net").placed("/evo/Radio.app")
        self.parts = [alien, guest, *self.parts]
        for code, more in (("NOW", {"room": 2000}), ("FIND", {"data": b"Rome", "room": 2000})):
            with self.assertRaises(host.OsError) as denied:
                alien.call(alien.open("weather"), W[code], 0, **more)
            self.assertEqual(denied.exception.status, ABI["OS_E_DENIED"])
        guest.call(guest.open("weather"), W["NOW"], room=2000)

    def test_no_place(self) -> None:
        self.start()
        time.sleep(0.3)
        self.assertEqual(self.now(), (W["NO_PLACE"], None, 0, 0))
        self.assertEqual(self.internet.asked, [])                                       # место не выбрано — в интернет не ходим

    def test_open_meteo(self) -> None:
        self.start(weather_place="Рим", weather_at="41.8919,12.5113", weather_country="IT")
        report = self.wait(W["GOOD"])
        self.assertEqual(self.internet.asked[0][0], "api.open-meteo.com")
        self.assertIn("latitude=41.89&longitude=12.51&", self.internet.asked[0][1])    # наружу — с точностью до сотых: около километра
        self.assertEqual((set(self.internet.ports), self.internet.agents), ({443}, {"OS31"}))
        self.assertEqual((report["place"], report["temperature"], report["sky"], report["day"]), ("Рим", 12, W["CLOUDY"], 1))
        self.assertEqual((report["wind"], report["rain"], report["pressure"]), (22, 3, 1012))
        self.assertEqual((report["sunrise"], report["sunset"], report["zone"], report["measured"]), (7 * 60 + 37, 16 * 60 + 45, 3600, NOW))
        self.assertEqual(report["days"][0], (27, 12, 6, W["CLOUDY"], 3, 12, 0))         # 27 декабря 2026 года — воскресенье
        self.assertEqual(report["days"][1][:4], (28, 12, 0, W["CLEAR"]))
        self.assertEqual(report["days"][2], (29, 12, 1, W["FOG"], -3, 13, 1))           # −2,5 округляется от нуля
        self.assertEqual(report["days"][3], (30, 12, 2, W["RAIN"], 6, 14, 123))
        self.assertEqual(report["days"][4], (31, 12, 3, W["SNOW"], -8, -1, 30))
        self.assertEqual(report["days"][5][:4], (1, 1, 4, W["STORM"]))                  # 1 января — пятница
        state, _, when, source = self.now()
        self.assertEqual((state, when, source), (W["GOOD"], NOW, 0))
        time.sleep(0.3)
        self.assertEqual(len(self.internet.asked), 1)                                   # следующий раз — через час

    def test_wttr(self) -> None:
        self.start(weather_place="Rome", weather_at="41.89,12.48", weather_source="wttr.in")
        report = self.wait(W["GOOD"])
        self.assertEqual(self.internet.asked, [("wttr.in", "/41.89,12.48?format=j1")])
        self.assertEqual((report["place"], report["temperature"], report["sky"], report["day"]), ("Rome", 12, W["CLOUDY"], 1))
        self.assertEqual((report["wind"], report["rain"], report["pressure"], report["count"]), (60, 2, 1015, 3))
        self.assertEqual((report["sunrise"], report["sunset"], report["zone"]), (7 * 60 + 37, 16 * 60 + 45, 3600))
        self.assertEqual(report["days"][0], (27, 12, 6, W["CLOUDY"], 3, 12, 0))         # небо дня — полуденное
        self.assertEqual(report["days"][1], (28, 12, 0, W["RAIN"], -4, 13, 40))         # осадки — сумма восьми записей по 0,5 мм
        self.assertEqual(report["days"][2], (29, 12, 1, W["STORM"], 5, 9, 0))
        self.assertEqual(self.now()[3], 1)                                              # номер службы погоды

    def test_wttr_in_another_zone(self) -> None:
        """Место за океаном: пояс там свой, и день или ночь — тоже свои. Служба его не говорит, он виден по восходу и закату."""
        self.start(place=("-74.006", "07:19 AM", "04:36 PM"), weather_place="New York", weather_at="40.71,-74.01", weather_source="wttr.in")
        report = self.wait(W["GOOD"])
        self.assertEqual((report["sunrise"], report["zone"]), (7 * 60 + 19, -5 * 3600))

    def test_sources(self) -> None:
        self.start()
        (count, *_), first = self.program.call(self.link, W["SOURCES"], 0, room=struct.calcsize(SOURCE))
        second = self.program.call(self.link, W["SOURCES"], 1, room=struct.calcsize(SOURCE))[1]
        names = [tuple(text(part) for part in struct.unpack(SOURCE, one)) for one in (first, second)]
        self.assertEqual((count, names), (2, [("open-meteo", "Open-Meteo", "open-meteo.com"), ("wttr.in", "wttr.in", "wttr.in")]))
        with self.assertRaises(OsError) as refusal:
            self.program.call(self.link, W["SOURCES"], 2, room=struct.calcsize(SOURCE))
        self.assertEqual(refusal.exception.status, ABI["OS_E_NOT_FOUND"])

    def test_find(self) -> None:
        self.start()
        self.assertEqual(self.find("Рим"), [("Рим", "Лацио, Италия", "IT", 418919, 125113), ("Рим", "Нью-Йорк, США", "US", 432129, -754557)])
        self.assertEqual(self.internet.asked, [("geocoding-api.open-meteo.com", "/v1/search?name=%D0%A0%D0%B8%D0%BC&count=10&language=ru&format=json")])
        self.internet.page("geocoding-api.open-meteo.com", "/v1/search?name=Qqq", {"generationtime_ms": 0.4}, how="close")
        self.assertEqual(self.find("Qqq wz", "it"), [])                                  # ничего не нашлось — пустой список, а не отказ
        self.assertEqual(self.internet.asked[-1][1], "/v1/search?name=Qqq%20wz&count=10&language=it&format=json")
        self.find("Rome", "")                                                           # язык не назван — по-английски
        self.assertIn("&language=en&", self.internet.asked[-1][1])
        for bad in (b"", b" ", b"x" * 81, b"\xff\xfe"):
            with self.assertRaises(OsError) as refusal:
                self.program.call(self.link, W["FIND"], data=bad, room=1000)
            self.assertEqual(refusal.exception.status, ABI["OS_E_BAD_VALUE"])
        self.internet.page("geocoding-api.open-meteo.com", "/v1/search?name=Down", b"busy", status=503)
        with self.assertRaises(OsError) as refusal:
            self.find("Down")
        self.assertEqual(refusal.exception.status, ABI["OS_E_IO"])

    def test_place_by_name(self) -> None:
        """Координат в настройках нет (место назвали в консоли) — служба сама находит первое место с таким названием."""
        self.start(weather_place="Rome", weather_country="IT")
        report = self.wait(W["GOOD"])
        self.assertEqual(self.internet.asked[0], ("geocoding-api.open-meteo.com", "/v1/search?name=Rome&count=1&language=en&format=json&countryCode=IT"))
        self.assertIn("latitude=41.89&longitude=12.51&", self.internet.asked[1][1])
        self.assertEqual(report["place"], "Rome")
        self.program.call(self.link, W["REFRESH"])                                      # координаты уже известны: справочник больше не спрашиваем
        self.wait_for(lambda: len(self.internet.asked) == 3)
        self.assertEqual(self.internet.asked[2][0], "api.open-meteo.com")

    def wait_for(self, test, timeout: float = 8) -> None:
        end = time.monotonic() + timeout
        while not test():
            self.assertLess(time.monotonic(), end, f"не дождались; спрошено: {self.internet.asked}")
            time.sleep(0.02)

    def test_changes(self) -> None:
        self.start(weather_place="Рим", weather_at="41.89,12.51")
        port = self.program.port()
        self.program.call(self.link, W["WATCH"], give=port)
        self.wait(W["GOOD"])
        self.assertEqual(self.program.receive(port, 2000)[0].arg[0], W["GOOD"])
        self.internet.page("api.open-meteo.com", "/v1/forecast?latitude=46.07", meteo(-3.6, 71))
        for key, value in (("weather.place", "Trento"), ("weather.at", "46.0679,11.1211"), ("weather.country", "IT")):
            self.settings.put(key, value)
        self.wait_for(lambda: (self.now()[1] or {}).get("place") == "Trento")
        report = self.now()[1]
        self.assertEqual((report["temperature"], report["sky"]), (-4, W["SNOW"]))
        self.assertIn("latitude=46.07&longitude=11.12&", self.internet.asked[-1][1])
        states = []
        while got := self.program.receive(port, 300):
            states.append(got[0].arg[0])
        self.assertEqual((states[0], states[-1]), (W["WAITING"], W["GOOD"]))             # сменили место — сначала «жду», потом новый прогноз
        self.settings.put("weather.source", "wttr.in")                                  # другая служба погоды — спрашиваем её
        self.wait_for(lambda: self.now()[3] == 1 and self.now()[0] == W["GOOD"])
        self.assertEqual(self.internet.asked[-1], ("wttr.in", "/46.07,11.12?format=j1"))
        self.settings.put("weather.place", None)                                        # место убрали совсем
        self.settings.put("weather.at", None)
        self.wait(W["NO_PLACE"])

    def test_silent_server(self) -> None:
        self.start(weather_place="Рим", weather_at="41.89,12.51")
        self.wait(W["GOOD"])
        self.internet.page("api.open-meteo.com", "/v1/forecast", b"<html>busy</html>", status=503, how="length")
        self.program.call(self.link, W["REFRESH"])
        report = self.wait(W["SILENT"])
        self.assertEqual(report["temperature"], 12)                                     # прежний прогноз остаётся
        self.internet.page("api.open-meteo.com", "/v1/forecast", b'{"current": {"temperature_2m": 5', how="close")
        self.program.call(self.link, W["REFRESH"])                                      # ответ оборван — тоже «не ответила»
        self.wait_for(lambda: len(self.internet.asked) == 3)
        time.sleep(0.2)
        self.assertEqual(self.now()[0], W["SILENT"])
        self.internet.page("api.open-meteo.com", "/v1/forecast", meteo(7.4, 0))
        self.program.call(self.link, W["REFRESH"])
        self.wait_for(lambda: self.now()[0] == W["GOOD"])
        self.assertEqual((self.now()[1]["temperature"], self.now()[1]["sky"]), (7, W["CLEAR"]))

    def test_offline(self) -> None:
        self.start(online=False, weather_place="Рим", weather_at="41.89,12.51")
        time.sleep(0.3)
        self.assertEqual((self.now()[0], self.internet.asked), (W["WAITING"], []))      # сети нет — ждём и никого не спрашиваем
        with self.assertRaises(OsError) as refusal:
            self.find("Рим")
        self.assertEqual(refusal.exception.status, ABI["OS_E_ABSENT"])
        self.net.turn(True)
        self.wait(W["GOOD"])


if __name__ == "__main__":
    unittest.main()
