"""Служба nettime: время из сети. Служба clock здесь настоящая."""
import time

from bench import ABI, Client, Module, NetTest, OsError, advance

C = {name[6:]: value for name, value in ABI.items() if name.startswith("CLOCK_")}
N = {name[8:]: value for name, value in ABI.items() if name.startswith("NETTIME_")}


class TimeTest(NetTest):
    settings_values = {"nettime.server": "one.test two.test"}

    def prepare(self) -> None:
        self.world.names |= {"one.test": "10.0.0.5", "two.test": "10.0.0.6", "pool.ntp.org": "10.0.0.7"}
        self.clock = Module("clock")
        self.shift = 40 * 86400                                                         # в мире — через сорок дней
        self.world.time = lambda: time.time() + self.shift

    def setUp(self) -> None:
        super().setUp()
        self.user = self.reader()

    def reader(self, rights: str = "clock"):
        client = Client("user", 3, rights)
        client.clock = client.open("clock")
        self.apps.append(client)
        return client

    def begin(self) -> None:
        self.nettime = Module("nettime")
        self.apps.insert(0, self.nettime)

    def tearDown(self) -> None:
        super().tearDown()
        self.clock.stop()

    def now(self, client=None) -> tuple:
        client = client or self.user
        seconds, micros, _, source = client.call(client.clock, C["GET"])[0]
        return seconds + micros / 1e6, source

    def wait_time(self, client=None) -> None:
        self.wait_for(lambda: self.now(client)[1] == C["FROM_NETWORK"])
        self.assertAlmostEqual(self.now(client)[0], self.world.time(), delta=0.1)

    def test_watchers_are_shared(self) -> None:
        """Одной программе — 12 подписок из 64, следующим меньше; службы и остальные программы всё равно подписываются."""
        taken = []
        for greedy in [self.reader() for _ in range(4)]:
            count = 0
            with self.assertRaises(OsError) as caught:
                while True:
                    greedy.call(greedy.clock, C["WATCH"], give=greedy.port())
                    count += 1
            self.assertEqual(caught.exception.status, ABI["OS_E_FULL"])
            taken.append(count)
        self.assertEqual(taken, [12, 9, 7, 5])
        mine = self.user.port()
        self.user.call(self.user.clock, C["WATCH"], give=mine)
        self.user.call(self.user.clock, C["SET"], 1800000000, 0, C["FROM_USER"])
        self.assertEqual(self.user.receive(mine)[0].code, C["CHANGED"])

    def test_first_server(self) -> None:
        self.begin()
        self.wait_time()
        self.assertEqual(self.world.time_asked, ["10.0.0.5"])
        self.shift += 5                                                                 # часы сервера подвели; через час сверимся
        advance(3500 * 1000)
        time.sleep(0.2)
        self.assertEqual(len(self.world.time_asked), 1)
        self.shift += 3600
        advance(101 * 1000)
        self.wait_for(lambda: len(self.world.time_asked) == 2)
        self.wait_for(lambda: abs(self.now()[0] - self.world.time()) < 0.1)

    def test_silent_and_wrong_servers(self) -> None:
        for spoil in (None, {0: b"\xe4"}, {1: b"\0"}, {1: b"\x10"}, {24: b"\0\0"}, {0: b"\x23"}, {40: bytes(8)}):
            self.world.time_spoil["10.0.0.5"] = spoil
            self.begin()
            self.wait_for(lambda: self.world.time_asked[-1:] == ["10.0.0.6"], text=str(spoil))  # спросили второго
            self.wait_time()
            self.assertEqual(self.world.time_asked, ["10.0.0.5", "10.0.0.6"])
            self.world.time_asked.clear()
            self.apps.pop(0).stop()

    def test_nobody_then_again(self) -> None:
        self.world.time_spoil = {"10.0.0.5": {1: b"\0"}, "10.0.0.6": {1: b"\0"}}
        self.begin()
        self.wait_for(lambda: len(self.world.time_asked) == 2)
        time.sleep(0.3)
        self.assertEqual(len(self.world.time_asked), 2)                                 # пауза: серверы не долбим
        advance(5100)
        self.wait_for(lambda: len(self.world.time_asked) == 4)
        time.sleep(0.1)
        advance(5100)
        time.sleep(0.2)
        self.assertEqual(len(self.world.time_asked), 4)                                 # вторая пауза — вдвое длиннее
        self.world.time_spoil = {}
        advance(5000)
        self.wait_time()

    def test_default_and_changed_server(self) -> None:
        self.settings.put("nettime.server", None)
        self.begin()
        self.wait_time()
        self.assertEqual(self.world.time_asked, ["10.0.0.7"])
        self.settings.put("nettime.server", "10.0.0.6")
        self.wait_for(lambda: self.world.time_asked == ["10.0.0.7", "10.0.0.6"])

    def test_clock_restarted(self) -> None:
        self.begin()
        self.wait_time()
        self.clock.stop(True)
        self.clock = Module("clock")
        self.wait_time(self.reader())

    def test_net_restarted(self) -> None:
        self.begin()
        self.wait_time()
        self.module.stop(True)
        self.module = Module("net")
        time.sleep(0.5)
        count = len(self.world.time_asked)
        self.shift += 3600
        advance(3601 * 1000)
        self.wait_for(lambda: len(self.world.time_asked) > count)
        self.wait_for(lambda: abs(self.now()[0] - self.world.time()) < 0.1)

    def test_person_knows_better(self) -> None:
        self.user.call(self.user.clock, C["SET"], 1800000000, 0, C["FROM_USER"])
        self.begin()
        self.wait_for(lambda: self.world.time_asked)
        time.sleep(0.3)
        self.assertEqual(self.now()[1], C["FROM_USER"])
        self.assertLess(self.now()[0], 1800000010)

    def state(self) -> tuple:
        ret, server = self.user.call(self.link_time(), N["STATE"], room=64)
        return ret[0], ret[1], ret[2], server.decode()

    def link_time(self) -> int:
        if not hasattr(self.user, "nettime"):
            self.user.nettime = self.user.open("nettime")
        return self.user.nettime

    def test_state(self) -> None:
        self.begin()
        self.wait_time()
        self.wait_for(lambda: self.state()[0] == N["GOOD"])
        state, when, by, server = self.state()
        self.assertLess(abs(when - self.world.time()), 3)
        self.assertEqual((by, server), (0, "one.test"))                                 # прежнего времени не было — и поправки нет
        self.shift += 5
        self.user.call(self.link_time(), N["SYNC"])                                     # «сверить сейчас»
        self.assertAlmostEqual(self.now()[0], self.world.time(), delta=0.2)
        self.assertAlmostEqual(self.state()[2], 5000, delta=300)

    def test_sync_now_beats_the_person(self) -> None:
        self.user.call(self.user.clock, C["SET"], 1800000000, 0, C["FROM_USER"])
        self.begin()
        self.user.call(self.link_time(), N["SYNC"])
        self.assertEqual(self.now()[1], C["FROM_NETWORK"])
        self.world.time_spoil = {"10.0.0.5": {1: b"\0"}, "10.0.0.6": {1: b"\0"}}
        for error in ("OS_E_IO", "OS_E_ABSENT"):
            with self.assertRaises(OsError) as caught:
                self.user.call(self.link_time(), N["SYNC"])
            self.assertEqual(caught.exception.status, ABI[error])
            self.link.set_up(False)
            self.wait_for(lambda: not self.app.info()["flags"] & 1)
            time.sleep(0.1)

    def test_switched_off(self) -> None:
        self.settings.put("nettime.on", "no")
        self.begin()
        self.wait_for(lambda: self.state()[0] == N["OFF"])
        advance(3601 * 1000)
        time.sleep(0.3)
        self.assertEqual(self.world.time_asked, [])
        self.user.call(self.user.clock, C["SET"], 1800000000, 0, C["FROM_USER"])        # выключив, человек поставил время сам
        self.user.call(self.link_time(), N["SYNC"])                                     # но попросить сверить можно и так
        self.assertEqual((self.now()[1], self.state()[0]), (C["FROM_NETWORK"], N["OFF"]))
        self.user.call(self.user.clock, C["SET"], 1800000000, 0, C["FROM_USER"])
        self.settings.put("nettime.on", "yes")                                          # включил снова — время опять из интернета
        self.wait_time()
        self.wait_for(lambda: self.state()[0] == N["GOOD"])

    def test_after_2036(self) -> None:
        """Счёт секунд NTP начнётся с нуля 7 февраля 2036 года."""
        self.shift = 2100000000 - time.time()
        self.begin()
        self.wait_time()
        self.assertGreater(self.now()[0], 2099999999)

    def test_no_net_no_questions(self) -> None:
        self.link.set_up(False)
        self.wait_for(lambda: not self.app.info()["flags"] & 1)
        self.begin()
        time.sleep(0.5)
        self.assertEqual((self.world.time_asked, self.now()[1]), ([], 0))
        self.link.set_up(True)
        self.wait_time()
