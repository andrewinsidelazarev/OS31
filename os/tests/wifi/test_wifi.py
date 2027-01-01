"""Служба wifi: радио и настройки здесь — на Python, служба — настоящая."""
import struct
import sys
import threading
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host")]

import host                                                                             # noqa: E402
from fakes import R, Point, Radio, Settings                                                              # noqa: E402
from host import ABI, FOREVER, Client, Module, OsError, advance                # noqa: E402

W = {name[5:]: value for name, value in ABI.items() if name.startswith("WIFI_")}
E = {name[5:]: value for name, value in ABI.items() if name.startswith("OS_E_")}
SECRET = ABI["SETTINGS_SECRET"]


class App(Client):
    def __init__(self, rights: str = "wifi", name: str = "app") -> None:
        super().__init__(name, host.PROGRAM, rights)
        self.wifi = self.open("wifi")

    def do(self, name: str, *args, **more) -> tuple[list, bytes]:
        return self.call(self.wifi, W[name], *args, timeout=FOREVER, **more)

    def state(self) -> tuple[int, int, str]:
        ret, name = self.do("STATE", room=33)
        return ret[0], ret[1], name.split(b"\0")[0].decode()

    def scan(self) -> list:
        ret, data = self.do("SCAN", room=64 * 38)
        assert ret[0] * 38 == len(data), (ret[0], len(data))
        return [(name.split(b"\0")[0].decode(), flags) for name, _, _, _, flags, _ in struct.iter_unpack("<33sBBbBB", data)]

    def join(self, name: str, password: str = "") -> None:
        self.do("JOIN", data=name.encode() + b"\0" + password.encode())

    def known(self) -> list:
        out = []
        while True:
            try:
                out.append(self.do("KNOWN", len(out), room=33)[1].split(b"\0")[0].decode())
            except OsError as error:
                assert error.status == E["NOT_FOUND"]
                return out


class WifiTest(unittest.TestCase):
    def test_password_for_the_os(self) -> None:
        """Пароль сети, в которой мы, получит только служба с отдельным правом: право wifi его не даёт."""
        self.begin([Point("home", "secret-123")], wifi_1_name="home", wifi_1_password="secret-123")
        zifi = App("wifi.password", "zifi")
        self.apps.append(zifi)
        self.wait_state("JOINED")
        self.assertEqual(zifi.do("PASSWORD", room=98)[1], b"home\0secret-123")
        self.refused("DENIED", None, self.app.do, "PASSWORD")
        self.app.do("SWITCH", 0)
        self.refused("NOT_FOUND", None, zifi.do, "PASSWORD")

    def begin(self, points: list = (), **settings) -> None:
        self.settings = Settings(**settings)
        for key in list(self.settings.values):
            if key.endswith(".password"):
                self.settings.values[key] = self.settings.values[key][0], SECRET
        self.radio = Radio(list(points))
        self.module = Module("wifi")
        self.app = App()
        self.apps = [self.app]

    def tearDown(self) -> None:
        journal = host.journal()
        for part in [*self.apps, self.module, self.radio, self.settings]:
            part.stop()
        self.assertFalse([line for line in journal if "secret" in line])                 # паролей в журнале не бывает

    def wait_for(self, ready, timeout: float = 10) -> None:
        end = time.time() + timeout
        while not ready():
            if time.time() > end:
                self.fail(f"не дождались; состояние {self.app.state()}, входы {self.radio.joins}")
            time.sleep(0.005)

    def wait_state(self, name: str, network: str | None = None) -> None:
        self.wait_for(lambda: self.app.state()[0] == W[name] and (network is None or self.app.state()[2] == network))

    def refused(self, status: str, why: str | None, action, *args) -> None:
        with self.assertRaises(OsError) as caught:
            action(*args)
        self.assertEqual(caught.exception.status, E[status])
        if why:
            self.assertEqual(caught.exception.ret[0], W["WHY_" + why])

    def test_alone_then_first_network(self) -> None:
        self.begin([Point("home", "secret-123"), Point("far", signal=-80)])
        self.wait_state("ALONE")
        self.assertEqual(self.radio.scans, 0)                                           # известных сетей нет — эфир не тревожим
        self.assertEqual(self.app.scan(), [("home", 0), ("far", 0)])
        self.app.join("home", "secret-123")
        self.assertEqual(self.app.state(), (W["JOINED"], 0, "home"))
        self.assertEqual(self.settings.text("wifi.1.name"), "home")
        self.assertEqual(self.settings.values["wifi.1.password"], (b"secret-123", SECRET))
        self.assertLess(self.settings.log.index("wifi.1.password"), self.settings.log.index("wifi.1.name"))
        self.assertIsNone(self.settings.text("wifi.1.hidden"))
        self.assertEqual(self.app.scan(), [("home", W["KNOWN_NETWORK"] | W["CURRENT"]), ("far", 0)])
        self.assertEqual(self.app.known(), ["home"])
        self.assertEqual(self.settings.text("wifi.last"), self.last(1, self.radio.points[0]))

    def test_watchers_and_scans_are_shared(self) -> None:
        """Подписок одной программе — 12 из 64, следующим меньше; ждать конца поиска могут все сразу."""
        self.begin([Point("home", "secret-123")])
        self.wait_state("ALONE")
        greedy = [App(name=f"p{i}") for i in range(4)]
        self.apps += greedy
        taken = []
        for app in greedy:
            count = 0
            with self.assertRaises(OsError) as caught:
                while True:
                    app.do("WATCH", give=app.port())
                    count += 1
            self.assertEqual(caught.exception.status, E["FULL"])
            taken.append(count)
        self.assertEqual(taken, [12, 9, 7, 5])
        mine = self.app.port()
        self.app.do("WATCH", give=mine)
        found = []
        threads = [threading.Thread(target=lambda app=app: found.append(app.scan())) for app in greedy + [self.app] for _ in range(8)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.assertEqual(found, [[("home", 0)]] * 40)
        self.app.join("home", "secret-123")
        self.assertEqual(self.app.receive(mine)[0].code, W["CHANGED"])
        greedy[0].stop()
        self.wait_for(lambda: self.app.do("WATCH", give=self.app.port()) is not None)

    def test_abandoned_scans(self) -> None:
        """Ответа на поиск не дожидаются: место в таблице такой вызов не занимает, и остальные поиск получают."""
        self.begin([Point("home", "secret-123")])
        self.wait_state("ALONE")
        held, later = [], self.radio.later
        self.radio.later = held.append                                                  # поиск кончится, когда скажем
        greedy = App(name="greedy")
        self.apps.append(greedy)
        ends = set()
        for _ in range(700):
            with self.assertRaises(OsError) as caught:
                greedy.call(greedy.wifi, W["SCAN"], room=64 * 38, timeout=2)
            ends.add(host.ERRORS[caught.exception.status])
        self.assertEqual(ends, {"OS_E_TIMEOUT"})
        found = []
        thread = threading.Thread(target=lambda: found.append(self.app.scan()))
        thread.start()
        time.sleep(0.1)
        self.assertEqual((len(held), found), (1, []))
        self.radio.later = later
        held[0]()
        thread.join()
        self.assertEqual(found, [[("home", 0)]])
        self.assertEqual(greedy.scan(), [("home", 0)])

    def test_strongest_known(self) -> None:
        self.begin([Point("a", "secret-aaa", -70), Point("b", "secret-bbb", -40), Point("c", signal=-30)],
                   wifi_1_name="a", wifi_1_password="secret-aaa", wifi_2_name="b", wifi_2_password="secret-bbb")
        self.wait_state("JOINED", "b")
        self.assertEqual(self.radio.joins, [("b", "secret-bbb")])

    def last(self, place: int, point: Point) -> str:
        return f"{place} {point.channel} {point.mac.hex()}"

    def test_goes_straight_to_last_point(self) -> None:
        near, far, twin = Point("near", signal=-30), Point("home", "secret-123", -70, channel=11), Point("home", "secret-123", -40, channel=1)
        self.begin([near, far, twin], wifi_1_name="near", wifi_2_name="home", wifi_2_password="secret-123", wifi_last=self.last(2, far))
        self.wait_state("JOINED", "home")
        self.assertEqual((self.radio.scans, self.radio.aims), (0, [(11, far.mac)]))     # эфир не слушали, пришли к той же точке
        self.assertEqual(self.settings.log, [])                                         # точка прежняя — записывать нечего
        self.radio.lose()
        self.wait_for(lambda: len(self.radio.joins) == 2)
        self.wait_state("JOINED", "home")
        self.assertEqual((self.radio.scans, self.radio.aims[1]), (0, (11, far.mac)))

    def test_last_point_gone(self) -> None:
        old, weak, new = Point("home", "secret-123"), Point("home", "secret-123", -80, channel=3), Point("home", "secret-123", -60, channel=9)
        self.begin([weak, new], wifi_1_name="home", wifi_1_password="secret-123", wifi_last=self.last(1, old))
        self.wait_state("JOINED", "home")
        self.assertEqual((self.radio.scans, self.radio.aims), (1, [(6, old.mac), (9, new.mac)]))
        self.wait_for(lambda: self.settings.text("wifi.last") == self.last(1, new))
        self.assertEqual(self.app.state()[1], W["WHY_NONE"])

    def test_last_point_spoiled(self) -> None:
        point = Point("home", "secret-123")
        self.begin([point], wifi_1_name="home", wifi_1_password="secret-123", wifi_last="")
        for text in ("home", "0 6 010203040506", "17 6 010203040506", "1 0 010203040506", "1 200 010203040506", "2 6 010203040506", "1 6 0102", "99999999999 6 010203040506", None):
            self.wait_state("JOINED", "home")
            self.assertEqual((self.radio.scans, self.radio.aims), (1, [(6, point.mac)]))
            self.wait_for(lambda: self.settings.text("wifi.last") == self.last(1, point))
            if text is None:
                break
            self.module.stop(True)                                                      # как после выключения: радио свободно, служба начинает заново
            self.settings.values["wifi.last"] = text.encode(), 0
            self.radio.state, self.radio.here, self.radio.scans = R["FREE"], None, 0
            self.radio.aims.clear()
            self.module = Module("wifi")
            self.app = App(name=f"after-{len(self.apps)}")
            self.apps.append(self.app)

    def test_last_place_taken_by_other(self) -> None:
        home, work = Point("home", "secret-123"), Point("work", channel=2)
        self.begin([home, work], wifi_1_name="home", wifi_1_password="secret-123")
        self.wait_state("JOINED", "home")
        self.settings.put("wifi.1.name", "work")
        self.settings.put("wifi.1.password", None)
        self.wait_state("JOINED", "work")
        self.wait_for(lambda: self.settings.text("wifi.last") == self.last(1, work))
        self.assertNotIn(("work", (6, home.mac)), [(name, aim) for (name, _), aim in zip(self.radio.joins, self.radio.aims)])

    def test_next_candidate_and_hidden(self) -> None:
        self.begin([Point("b", "secret-new", -40), Point("h", "secret-hhh", -60, hidden=True)],
                   wifi_1_name="h", wifi_1_password="secret-hhh", wifi_1_hidden="1", wifi_2_name="b", wifi_2_password="secret-old")
        self.wait_state("JOINED", "h")
        self.assertEqual([name for name, _ in self.radio.joins], ["b", "h"])

    def test_wrong_password(self) -> None:
        self.begin([Point("home", "secret-123")])
        self.refused("IO", "PASSWORD", self.app.join, "home", "secret-999")
        self.refused("IO", "ABSENT", self.app.join, "nowhere", "secret-999")
        self.assertEqual(self.app.known(), [])
        self.assertEqual(self.app.state()[:2], (W["ALONE"], W["WHY_ABSENT"]))
        for name, password in (("", ""), ("x" * 33, ""), ("home", "sevens7"), ("home", "x" * 65)):
            self.refused("BAD_VALUE", None, self.app.join, name, password)
        self.refused("TOO_BIG", None, self.app.join, "home", "x" * 200)

    def test_failed_trial_returns_home(self) -> None:
        self.begin([Point("home", "secret-123"), Point("new", "secret-new")], wifi_1_name="home", wifi_1_password="secret-123")
        self.wait_state("JOINED", "home")
        self.refused("IO", "PASSWORD", self.app.join, "new", "secret-bad")
        self.wait_state("JOINED", "home")
        self.app.join("new", "secret-new")
        self.assertEqual(self.app.state()[2], "new")
        self.assertEqual(self.app.known(), ["home", "new"])

    def test_silent_point(self) -> None:
        self.begin([Point("mute", "secret-123", refuse=None)])
        result = []
        thread = threading.Thread(target=lambda: result.append(self.refused("IO", "NO_ANSWER", self.app.join, "mute", "secret-123")), daemon=True)
        thread.start()
        self.wait_for(lambda: self.radio.joins)
        other = App(name="other")
        self.apps.append(other)
        self.refused("BUSY", None, other.join, "mute", "secret-123")                     # одну сеть уже пробуют
        self.assertEqual(self.app.state()[0], W["JOINING"])
        for _ in range(60):                                                             # не одним прыжком: служба могла уже сосчитать срок, но ещё не уснуть
            if result:
                break
            advance(1000)
            time.sleep(0.01)
        self.assertEqual(result, [None])
        self.assertEqual(self.radio.leaves, 1)

    def test_link_lost_and_back(self) -> None:
        self.begin([Point("home", "secret-123")], wifi_1_name="home", wifi_1_password="secret-123")
        self.wait_state("JOINED")
        scans = self.radio.scans
        self.radio.lose()
        self.wait_for(lambda: len(self.radio.joins) == 2)
        self.wait_state("JOINED")
        self.assertEqual(self.radio.scans, scans)                                       # вернулись сразу, эфир не слушали

    def test_point_switched_off(self) -> None:
        self.begin([Point("home", "secret-123")], wifi_1_name="home", wifi_1_password="secret-123")
        self.wait_state("JOINED")
        point = self.radio.points.pop()
        self.radio.lose()
        self.wait_for(lambda: self.app.state()[1] == W["WHY_ABSENT"])
        self.assertEqual(self.app.state()[0], W["SEARCHING"])
        time.sleep(0.2)
        scans = self.radio.scans
        time.sleep(0.2)
        self.assertEqual(self.radio.scans, scans)                                       # пауза
        self.radio.points.append(point)
        advance(31000)
        self.wait_state("JOINED", "home")

    def test_pauses_grow(self) -> None:
        self.begin([], wifi_1_name="home")
        times, start = [], self.radio.scans
        for second in range(130):
            time.sleep(0.05)
            if self.radio.scans != start:
                times.append(second)
                start = self.radio.scans
            advance(1000)
        steps = [b - a for a, b in zip(times, times[1:])]
        self.assertTrue(len(steps) >= 5 and 28 <= steps[-1] <= 33 and steps[0] <= 4, steps)

    def test_forget_and_switch(self) -> None:
        self.begin([Point("home", "secret-123")], wifi_1_name="home", wifi_1_password="secret-123")
        self.wait_state("JOINED")
        self.app.do("SWITCH", 0)
        self.wait_state("OFF")
        self.wait_for(lambda: self.radio.state == R["FREE"])
        self.assertEqual(self.settings.text("wifi.on"), "0")
        self.refused("STOPPED", None, self.app.scan)
        self.app.do("SWITCH", 1)
        self.wait_state("JOINED", "home")
        self.app.do("FORGET", data=b"home")
        self.wait_state("ALONE")
        self.assertEqual([key for key in self.settings.values if key != "wifi.on"], [])
        self.assertEqual(self.radio.state, R["FREE"])
        self.refused("NOT_FOUND", None, lambda: self.app.do("FORGET", data=b"home"))

    def test_switched_off_from_start(self) -> None:
        self.begin([Point("home", "secret-123")], wifi_on="0", wifi_1_name="home", wifi_1_password="secret-123")
        self.wait_state("OFF")
        time.sleep(0.1)
        self.assertEqual((self.radio.scans, self.radio.joins), (0, []))
        self.app.join("home", "secret-123")                                             # назвали сеть — значит, радио нужно
        self.assertEqual((self.app.state()[0], self.settings.text("wifi.on")), (W["JOINED"], "1"))

    def test_settings_changed_by_others(self) -> None:
        self.begin([Point("home", "secret-123"), Point("work", "secret-www", -60)])
        self.wait_state("ALONE")
        self.settings.put("wifi.3.password", "secret-www", SECRET)
        self.settings.put("wifi.3.name", "work")
        self.wait_state("JOINED", "work")
        self.settings.put("wifi.3.name", None)
        self.wait_state("ALONE")
        self.settings.put("wifi.on", "0")
        self.wait_state("OFF")

    def test_rights(self) -> None:
        self.begin([Point("home")])
        guest = App("", "guest")
        self.apps.append(guest)
        self.assertEqual(guest.scan(), [("home", 0)])
        self.refused("DENIED", None, guest.join, "home")
        self.refused("DENIED", None, lambda: guest.do("FORGET", data=b"home"))
        self.refused("DENIED", None, lambda: guest.do("SWITCH", 0))
        self.app.join("home")                                                           # открытая сеть
        self.assertIsNone(self.settings.text("wifi.1.password"))

    def test_program_from_a_disk(self) -> None:
        """По сетям вокруг узнают, где стоит плата. Программе с диска их не покажем: ей хватит того, есть ли связь."""
        self.begin([Point("home")])
        self.app.join("home")
        alien, guest = App("", "game"), App("wifi", "scanner")
        self.apps += [alien, guest]
        alien.placed("/evo/Game.app"), guest.placed("/evo/Scanner.app")
        self.assertEqual(self.app.state()[2], "home")
        self.assertEqual(alien.state()[::2], (self.app.state()[0], ""))
        self.refused("DENIED", None, alien.scan)
        self.refused("DENIED", None, lambda: alien.do("KNOWN", 0, room=33))
        self.assertEqual((guest.state()[2], guest.known()), ("home", ["home"]))

    def test_events(self) -> None:
        self.begin([Point("home", "secret-123")])
        self.wait_state("ALONE")
        port = self.app.port()
        self.app.do("WATCH", give=port)
        self.app.join("home", "secret-123")
        states = []
        while got := self.app.receive(port, 300):
            states.append(got[0].arg[0])
        self.assertEqual(states, [W["JOINING"], W["JOINED"]])

    def test_scan_while_joined_and_many_listeners(self) -> None:
        self.begin([Point("home", "secret-123"), Point("home", "secret-123", -80), Point("", hidden=True)], wifi_1_name="home", wifi_1_password="secret-123")
        self.wait_state("JOINED")
        scans = self.radio.scans
        self.radio.delay = 0.3
        found, threads = [], []
        for index in range(5):
            app = App(name=f"a{index}")
            self.apps.append(app)
            threads.append(threading.Thread(target=lambda app=app: found.append(app.scan())))
            threads[-1].start()
        for thread in threads:
            thread.join(5)
        self.assertEqual(found, [[("home", W["KNOWN_NETWORK"] | W["CURRENT"])]] * 5)    # две точки одной сети — одна строка
        self.assertEqual(self.radio.scans, scans + 1)
        self.assertEqual(self.app.state()[0], W["JOINED"])

    def test_scan_fails(self) -> None:
        self.begin([Point("home", "secret-123")], wifi_1_name="home", wifi_1_password="secret-123")
        self.wait_state("JOINED")
        self.radio.scan_status = E["IO"]
        self.app.scan()                                                                 # прежний список лучше, чем ничего
        self.assertEqual(self.app.state()[0], W["JOINED"])

    def test_service_restarted(self) -> None:
        self.begin([Point("home", "secret-123")], wifi_1_name="home", wifi_1_password="secret-123")
        self.wait_state("JOINED")
        self.module.stop(True)
        self.module = Module("wifi")
        self.app = App(name="again")
        self.apps.append(self.app)
        self.wait_state("JOINED", "home")
        self.assertEqual(len(self.radio.joins), 1)                                      # связь не рвалась
        self.radio.lose()
        self.wait_for(lambda: len(self.radio.joins) == 2)
        self.wait_state("JOINED", "home")

    def test_settings_restarted(self) -> None:
        self.begin([Point("home", "secret-123")])
        self.wait_state("ALONE")
        self.settings.stop(True)
        self.settings = Settings()
        time.sleep(0.1)
        self.settings.put("wifi.1.password", "secret-123", SECRET)
        self.settings.put("wifi.1.name", "home")
        self.wait_state("JOINED", "home")

    def test_sixteen(self) -> None:
        self.begin([Point("new")], **{f"wifi_{i}_name": f"n{i}" for i in range(1, 17)})
        self.assertEqual(self.app.known(), [f"n{i}" for i in range(1, 17)])
        self.refused("FULL", None, self.app.join, "new")
