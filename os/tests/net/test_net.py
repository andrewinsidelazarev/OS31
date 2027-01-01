"""Служба net против модели сети."""
import random
import struct
import time

from bench import ABI, E, N, TCP, UDP, FOREVER, Link, NetTest, OsError, advance, host
from world import World, ip

CAN_RECEIVE, CAN_SEND, FAILED = N["CAN_RECEIVE"], N["CAN_SEND"], N["FAILED"]


def noise(size: int, seed: int = 1) -> bytes:
    return random.Random(seed).randbytes(size)


class AddressTest(NetTest):
    def test_dhcp(self) -> None:
        info = self.app.info()
        self.assertEqual((info["link"], info["address"], info["mask"], info["gateway"], info["dns"]), ("link.wifi", "10.0.0.77", "255.255.255.0", "10.0.0.1", "10.0.0.1"))
        self.assertEqual(info["flags"], N["ONLINE"] | N["LINK"] | N["MAIN"] | N["AUTOMATIC"])
        self.assertEqual((info["mac"], info["name"], self.world.host), (self.link.mac, "os31", "os31"))
        self.refused("NOT_FOUND", None, self.app.info, 1)

    def test_ping(self) -> None:
        for size in (0, 56, 1400, 3000):
            data = noise(size)
            answer = self.world.ping(data)
            self.assertEqual((answer[0], answer[8:]), (0, data), size)

    def test_ping_out(self) -> None:
        """Проба связи изнутри: ОС спрашивает машину и получает время в пути и TTL. Молчащая машина — отказ по сроку."""
        to = self.app.pack
        ret, _ = self.app.do("PING", 5000, 7, data=to("93.184.216.34", 0))
        self.assertLess(ret[0], 2000)                                                   # миллисекунды в пути
        self.assertEqual(ret[1], 64)                                                    # TTL ответа
        self.app.do("PING", 5000, 8, data=to("127.0.0.1", 0))                           # и сама себе отвечает
        self.world.deaf.add(ip("10.0.0.9"))
        silent = self.aside(lambda: self.app.do("PING", 300, 9, data=to("10.0.0.9", 0)))
        time.sleep(0.3)
        advance(400)                                                                    # срок вышел, ответа нет
        with self.assertRaises(OsError) as late:
            silent.result()
        self.assertEqual(late.exception.status, E["TIMEOUT"])
        self.refused("BAD_VALUE", None, self.app.do, "PING", 300, 1, data=b"short")
        stranger = self.make_app(rights="")
        self.refused("DENIED", None, stranger.do, "PING", 300, 1, data=to("10.0.0.1", 0))   # без права net нельзя
        found = []                                                                      # соседи по сети: роутер, через который шли пробы
        for index in range(16):
            try:
                found.append(self.app.do("NEIGHBOUR", index, room=12)[1])
            except OsError:
                break
        self.assertIn(ip("10.0.0.1") + self.world.mac + b"\0\0", found)

    def test_renew(self) -> None:
        self.assertEqual(self.world.dhcp, [1, 3])
        for second in range(3700):                                                      # половина срока аренды — пора продлить
            advance(1000)
            if len(self.world.dhcp) > 2:
                break
            if second % 60 == 0:
                time.sleep(0.02)
        self.wait_for(lambda: len(self.world.dhcp) > 2)
        self.assertEqual(self.world.dhcp[2], 3)
        self.assertEqual(self.app.info()["address"], "10.0.0.77")

    def test_link_lost_and_back(self) -> None:
        port = self.app.port()
        self.app.do("WATCH", 0, give=port)
        news = lambda: self.app.receive(port, 5000)[0].arg[0]                           # noqa: E731
        self.assertEqual(news(), N["ONLINE"])
        self.world.listen(80)
        number = self.app.connect("10.0.0.5", 80)
        peer = self.world.accept(80)
        self.link.set_up(False)
        self.assertEqual(news(), 0)
        self.assertEqual(self.app.info()["flags"] & (N["ONLINE"] | N["LINK"]), 0)
        self.assertEqual(self.app.send(number, b"while away"), 10)                      # TCP подождёт
        self.link.set_up(True)
        self.wait_online()
        self.assertEqual(self.world.dhcp, [1, 3, 3])                                    # спросили, можно ли оставить адрес
        self.assertEqual(peer.receive(10), b"while away")

    def test_other_network(self) -> None:
        """Связь вернулась, но уже в другой сети: прежние соединения кончаются."""
        self.world.listen(80)
        number = self.app.connect("10.0.0.5", 80)
        self.world.accept(80)
        self.link.set_up(False)
        self.wait_for(lambda: not self.app.info()["flags"] & N["LINK"])
        self.world.lease = ip("10.0.0.99")
        self.link.set_up(True)
        self.wait_for(lambda: self.app.info()["address"] == "10.0.0.99", 40)
        self.refused("IO", "LOST", self.app.receive_some, number)

    def test_name_and_fixed_address(self) -> None:
        self.settings.put("net.name", "evo")
        self.settings.put("net.wifi.gateway", "10.0.0.1")
        self.settings.put("net.wifi.dns", "10.0.0.1 10.0.0.2")
        self.settings.put("net.wifi.address", "10.0.0.50/24")
        self.wait_for(lambda: self.app.info()["address"] == "10.0.0.50")
        info = self.app.info()
        self.assertEqual((info["name"], info["mask"], info["gateway"], info["dns"], info["dns_second"]), ("evo", "255.255.255.0", "10.0.0.1", "10.0.0.1", "10.0.0.2"))
        self.assertFalse(info["flags"] & N["AUTOMATIC"])
        self.world.lease = ip("10.0.0.50")
        self.assertEqual(self.app.find("example.org"), "93.184.216.34")
        self.settings.put("net.wifi.address", None)                                     # обратно к DHCP
        self.world.lease = ip("10.0.0.78")
        self.wait_for(lambda: self.app.info()["address"] == "10.0.0.78", 40)
        self.assertEqual(self.world.host, "evo")
        self.settings.put("net.name", None)                                             # и обычное имя
        self.wait_for(lambda: self.app.info()["name"] == "os31")

    def test_bad_address_setting(self) -> None:
        self.settings.put("net.wifi.address", "10.0.0/99")
        self.settings.put("net.wifi.address", "10.0.0.50/99")
        time.sleep(0.2)
        self.assertEqual(self.app.info()["address"], "10.0.0.77")

    def test_service_restarted(self) -> None:
        self.module.stop(True)
        from bench import Module
        self.module = Module("net")
        self.app = self.make_app()
        self.wait_online()
        self.world.listen(80)
        self.app.connect("10.0.0.5", 80)


class FixedStartTest(NetTest):
    settings_values = {"net.wifi.address": "10.0.0.60"}

    def test_fixed_from_start(self) -> None:
        info = self.app.info()
        self.assertEqual((info["address"], info["mask"], info["gateway"]), ("10.0.0.60", "255.255.255.0", "0.0.0.0"))
        self.assertEqual(self.world.dhcp, [])
        self.refused("IO", "NO_WAY", self.app.connect, "8.8.8.8", 80)                    # роутер не назван: дороги наружу нет
        self.refused("IO", "NO_DNS", self.app.find, "example.org")


class OfflineTest(NetTest):
    online = False

    def prepare(self) -> None:
        self.world.dhcp_silent = True

    def test_no_dhcp(self) -> None:
        self.wait_for(lambda: self.world.dhcp)
        self.assertEqual(self.app.info()["flags"], N["LINK"] | N["AUTOMATIC"])
        self.refused("IO", "NO_WAY", self.app.connect, "10.0.0.5", 80)
        self.refused("IO", "NO_WAY", self.app.send_to, self.app.socket(UDP), "10.0.0.5", 80, b"x")
        self.refused("IO", "NO_DNS", self.app.find, "example.org")
        self.assertEqual(self.app.find("localhost"), "127.0.0.1")
        self.world.dhcp_silent = False                                                  # сервер ожил
        for _ in range(60):
            if self.app.info()["flags"] & N["ONLINE"]:
                break
            advance(1000)
            time.sleep(0.02)
        self.wait_online()


class TwoLinksTest(NetTest):
    def prepare(self) -> None:
        self.wire = Link("link.wire", b"\x02\x99\0\0\0\x01")
        self.other = World(self.wire.deliver, 2)
        self.other.lease, self.other.address, self.other.dns_address = ip("10.9.0.7"), ip("10.9.0.1"), ip("10.9.0.1")
        self.other.names = {"example.org": "10.9.0.44"}
        self.wire.world = self.other

    def tearDown(self) -> None:
        super().tearDown()
        self.other.stop()
        self.wire.stop()

    def test_wire_first(self) -> None:
        self.wait_online(0)
        self.wait_online(1)
        wire, wifi = self.app.info(0), self.app.info(1)
        self.assertEqual((wire["link"], wifi["link"]), ("link.wire", "link.wifi"))
        self.assertEqual((wire["flags"] & N["MAIN"], wifi["flags"] & N["MAIN"]), (N["MAIN"], 0))
        self.assertEqual((wire["dns"], wifi["dns"]), ("10.9.0.1", "10.0.0.1"))
        self.assertEqual(self.app.find("example.org"), "10.9.0.44")
        self.other.listen(80)
        self.world.listen(80)
        self.app.connect("5.5.5.5", 80)
        self.other.accept(80)
        self.app.connect("10.0.0.5", 80)                                                # своя сеть радио — через радио
        self.world.accept(80)
        self.wire.set_up(False)
        self.wait_for(lambda: self.app.info(1)["flags"] & N["MAIN"])
        self.app.connect("5.5.5.5", 80)
        self.world.accept(80)


class TcpTest(NetTest):
    def pair(self) -> tuple:
        self.world.listen(80)
        number = self.app.connect("93.184.216.34", 80)
        return number, self.world.accept(80)

    def test_talk(self) -> None:
        number, peer = self.pair()
        self.assertEqual(self.app.send(number, b"GET / HTTP/1.0\r\n\r\n"), 18)
        self.assertEqual(peer.receive(18), b"GET / HTTP/1.0\r\n\r\n")
        peer.send(b"hello")
        peer.close()
        self.assertEqual(self.app.receive_some(number, flags=N["PEEK"]), b"hello")
        self.assertEqual(self.app.receive_some(number, 2), b"he")
        self.assertEqual(self.app.receive_all(number), b"llo")
        self.assertEqual(self.app.receive_some(number), b"")
        self.assertEqual(self.app.address(number, 1), ("93.184.216.34", 80))
        self.assertEqual(self.app.address(number)[0], "10.0.0.77")
        self.app.do("CLOSE", number)
        peer.wait(lambda: peer.ended)
        self.refused("BAD_HANDLE", None, self.app.receive_some, number)

    def exchange(self, size: int) -> None:
        number, peer = self.pair()
        up, down = noise(size, 5), noise(size, 6)
        sender = self.aside(self.app.send, number, up, FOREVER)
        giver = self.aside(peer.send, down)
        taker = self.aside(peer.receive, size, 80)
        self.assertEqual(self.app.receive_all(number, size), down)
        self.assertEqual(sender.result(), size)
        self.assertEqual(taker.result(), up)
        giver.result()

    def test_big_both_ways(self) -> None:
        self.exchange(1500000)
        self.assertEqual(self.world.repeats, 0)

    def test_big_over_bad_wire(self) -> None:
        self.world.loss, self.world.copies, self.world.shuffle = 0.02, 0.02, 0.05
        self.exchange(300000)
        self.assertGreater(self.world.dropped, 0)

    def test_refused_and_silent(self) -> None:
        self.refused("IO", "REFUSED", self.app.connect, "10.0.0.5", 81)
        number = self.app.socket()
        self.world.loss = 1.0
        self.refused("TIMEOUT", None, self.app.do, "CONNECT", number, 300, data=self.app.pack("10.0.0.5", 80))
        self.world.listen(80)
        self.world.loss = 0.0
        self.app.do("CONNECT", number, 20000, data=self.app.pack("10.0.0.5", 80))       # подождать ещё
        self.world.accept(80)
        self.refused("EXISTS", None, self.app.do, "CONNECT", number, 0, data=self.app.pack("10.0.0.5", 80))

    def test_nobody_answers(self) -> None:
        self.world.loss = 1.0
        waiting = self.aside(self.app.connect, "10.0.0.5", 80, FOREVER)
        for _ in range(400):
            advance(1000)
            time.sleep(0.01)
            if not waiting.is_alive():
                break
        self.refused("IO", "LOST", waiting.result)

    def test_reset(self) -> None:
        number, peer = self.pair()
        waiting = self.aside(self.app.receive_some, number)
        time.sleep(0.1)
        peer.abort()
        self.refused("IO", "RESET", waiting.result)
        self.refused("IO", "RESET", self.app.send, number, b"x")

    def test_finish(self) -> None:
        number, peer = self.pair()
        self.app.send(number, b"question")
        self.app.do("FINISH", number)
        self.assertEqual(peer.receive(100), b"question")
        self.assertTrue(peer.ended)
        self.refused("IO", "NOT_CONNECTED", self.app.send, number, b"more")
        peer.send(noise(50000))
        peer.close()
        self.assertEqual(self.app.receive_all(number), noise(50000))
        self.assertEqual(self.app.receive_some(number), b"")
        self.app.do("FINISH", number)
        self.app.do("CLOSE", number)

    def test_both_finish_then_time_passes(self) -> None:
        """Соединение кончилось с обеих сторон, lwIP забыл его, а сокет ещё открыт."""
        number, peer = self.pair()
        self.app.do("FINISH", number)
        peer.wait(lambda: peer.ended)
        peer.close()
        self.assertEqual(self.app.receive_some(number), b"")
        for _ in range(130):
            advance(1000)
        time.sleep(0.2)
        self.assertEqual(self.app.receive_some(number), b"")
        self.refused("IO", "NOT_CONNECTED", self.app.send, number, b"x")
        self.app.do("CLOSE", number)

    def test_slow_reader(self) -> None:
        """Программа не читает: окно закрывается, данные ждут у собеседника и доходят все."""
        number, peer = self.pair()
        data = noise(600000)
        peer.send(data)
        time.sleep(1)
        waiting = len(self.app.receive_some(number, 1000000, flags=N["PEEK"]))
        self.assertTrue(60000 < waiting <= 131072 + 1460, waiting)
        self.assertEqual(self.app.receive_all(number, len(data)), data)

    def test_slow_peer(self) -> None:
        """Собеседник не читает: SEND ждёт, а срок возвращает, сколько взято."""
        number, peer = self.pair()
        peer.room = 20000
        data = noise(300000)
        taken = self.app.send(number, data, 500)
        self.assertTrue(20000 <= taken < 200000, taken)
        self.refused("TIMEOUT", None, self.app.send, number, b"x", 200)
        rest = self.aside(self.app.send, number, data[taken:], FOREVER)
        self.assertEqual(b"".join(peer.receive(10000) for _ in range(30)), data)
        rest.result()

    def test_server(self) -> None:
        listener = self.app.listen(8080)
        self.refused("TIMEOUT", None, self.app.accept, listener, 100)
        waiting = self.aside(self.app.accept, listener)
        peer = self.world.connect(8080, source=30001)
        number, who = waiting.result()
        self.assertEqual(who, ("10.0.0.5", 30001))
        peer.send(b"ping")
        self.assertEqual(self.app.receive_some(number), b"ping")
        self.app.send(number, b"pong")
        self.assertEqual(peer.receive(4), b"pong")
        first, second = self.world.connect(8080, source=30002), self.world.connect(8080, source=30003)
        self.assertEqual([self.app.accept(listener)[1][1] for _ in range(2)], [30002, 30003])  # по порядку прихода
        self.world.connect(8080, source=30004)
        self.app.do("CLOSE", listener)                                                  # непринятое соединение обрывается, принятые живут
        first.send(b"still here")
        self.assertFalse(first.reset or second.reset)
        self.assertEqual(self.app.listen(8080) > 0, True)                               # порт снова свободен

    def test_ports(self) -> None:
        self.app.listen(8080)
        other = self.app.socket()
        self.refused("IO", "PORT_BUSY", self.app.listen, 8080)
        taken = self.app.socket(UDP)
        self.app.do("BIND", taken, 8080)                                                # у UDP порты свои
        self.refused("IO", "PORT_BUSY", self.app.do, "BIND", self.app.socket(UDP), 8080)
        weak = self.make_app(rights="net", name="weak")
        number = weak.socket()
        self.refused("DENIED", None, weak.do, "BIND", number, 80)
        self.refused("DENIED", None, weak.do, "LISTEN", number, 1)
        nobody = self.make_app(rights="", name="nobody")
        self.refused("DENIED", None, nobody.socket)
        self.refused("DENIED", None, nobody.find, "example.org")
        self.assertEqual(nobody.info()["address"], "10.0.0.77")
        self.refused("BAD_HANDLE", None, weak.do, "CLOSE", other)                       # чужой сокет

    def test_wrong_use(self) -> None:
        number = self.app.socket()
        self.refused("IO", "NOT_CONNECTED", self.app.send, number, b"x")
        self.refused("IO", "NOT_CONNECTED", self.app.receive_some, number)
        self.refused("BAD_VALUE", None, self.app.do, "CONNECT", number, 0, data=b"short")
        self.refused("BAD_VALUE", None, self.app.do, "ACCEPT", number, 0, room=20)
        self.refused("BAD_VALUE", None, self.app.do, "OPEN", 7)
        self.refused("NO_OPERATION", None, self.app.call, self.app.net, 99)
        self.refused("BAD_VALUE", None, self.app.do, "READY", 0, data=b"123", room=100)
        self.refused("BAD_VALUE", None, self.app.do, "WATCH", 0)

    def test_two_senders(self) -> None:
        """Два потока пишут в один сокет: слова не перемешиваются."""
        number, peer = self.pair()
        peer.room = 5000
        a = self.aside(self.app.send, number, b"a" * 150000, FOREVER)
        time.sleep(0.1)
        b = self.aside(self.app.send, number, b"b" * 150000, FOREVER)
        peer.room = 200000
        got = b"".join(peer.receive(50000) for _ in range(6))
        self.assertEqual(got, b"a" * 150000 + b"b" * 150000)
        a.result(), b.result()

    def test_loopback(self) -> None:
        """Две программы одной ОС: через 127.0.0.1 и через свой же адрес, и без всякой сети."""
        other = self.make_app(name="other")
        listener = other.listen(9000)
        self.link.set_up(False)
        for address in ("127.0.0.1", "10.0.0.77"):
            if address == "10.0.0.77":
                self.link.set_up(True)
                self.wait_online()
            number = self.app.connect(address, 9000)
            there, _ = other.accept(listener)
            data = noise(3000000)
            sender = self.aside(self.app.send, number, data, FOREVER)
            self.assertEqual(other.receive_all(there, len(data)), data)
            sender.result()
            self.app.do("CLOSE", number)
            self.assertEqual(other.receive_some(there), b"")
            other.do("CLOSE", there)

    def test_program_dies(self) -> None:
        dying = self.make_app(name="dying")
        self.world.listen(80)
        dying.connect("10.0.0.5", 80)
        listener = dying.listen(8080)
        waiting = self.aside(dying.accept, listener)
        peer = self.world.accept(80)
        pending = self.world.connect(8080)
        waiting.result()
        dying.stop()
        peer.wait(lambda: peer.ended)
        pending.wait(lambda: pending.ended)
        self.refused("IO", "REFUSED", self.app.connect, "127.0.0.1", 8080)

    def test_keep_alive(self) -> None:
        number, peer = self.pair()
        self.app.do("SET", number, N["KEEP_ALIVE"], 10)
        self.app.do("SET", number, N["NO_DELAY"], 1)
        for _ in range(60):                                                             # собеседник жив и отвечает на пробы
            advance(1000)
            time.sleep(0.005)
        self.refused("TIMEOUT", None, self.app.receive_some, number, 10, 0)
        self.world.loss = 1.0                                                           # исчез молча
        for _ in range(60):
            advance(1000)
            time.sleep(0.005)
        self.refused("IO", "LOST", self.app.receive_some, number)

    def test_first_numbers_differ(self) -> None:
        self.world.listen(80)
        seen = set()
        for _ in range(8):
            self.app.connect("10.0.0.5", 80)
            seen.add(self.world.accept(80).expected >> 16)
        self.assertGreater(len(seen), 6)

    def test_adapter_is_full(self) -> None:
        """Адаптер берёт по нескольку кадров: ничего не теряется, хотя повторов мир не видит."""
        number, peer = self.pair()
        self.link.budget = 3
        data = noise(200000)
        sender = self.aside(self.app.send, number, data, FOREVER)
        for _ in range(400):
            if len(peer.inbox) >= len(data):
                break
            time.sleep(0.01)
            self.link.give_room(7)
        self.link.give_room()
        self.assertEqual(peer.receive(len(data)), data)
        sender.result()
        self.assertEqual(self.app.info()["counts"][2], 0)

    def test_memory_comes_back(self) -> None:
        """Закрытые соединения возвращают память."""
        self.world.listen(80)
        def round_trip() -> None:
            numbers = [self.app.connect("10.0.0.5", 80) for _ in range(20)]
            for number in numbers:
                peer = self.world.accept(80)
                peer.send(noise(2000))
                peer.close()
            for number in numbers:
                self.assertEqual(self.app.receive_all(number), noise(2000))
                self.app.do("CLOSE", number)
            for _ in range(130):
                advance(1000)
            time.sleep(0.2)
        round_trip()
        before = self.module.memory()
        for _ in range(3):
            round_trip()
        self.assertEqual(self.module.memory()[1], before[1])


class ShareTest(NetTest):
    """Что бы ни взяла одна программа, другим остаётся (modules/common/fair.hpp)."""

    def take(self, action, limit: int = 300) -> int:
        """Сколько раз получится."""
        for count in range(limit):
            try:
                action()
            except OsError as error:
                self.assertEqual(error.status, E["FULL"])
                return count
        return limit

    def test_sockets(self) -> None:
        first = [self.app.socket(UDP) for _ in range(24)]
        self.refused("FULL", None, self.app.socket)
        self.app.net = self.app.open("net")                                             # вторая связь со службой лишнего не даёт
        self.refused("FULL", None, self.app.socket)
        self.assertEqual([self.take(self.make_app(name=f"p{i}").socket) for i in range(5)], [18, 14, 10, 8, 6])
        service = self.make_app(name="service", kind=host.SERVICE)
        self.assertEqual(self.take(service.socket), (240 - 80) // 2)                    # службам — своё, но и одной службе не всё
        self.assertGreater(self.take(self.make_app(name="another", kind=host.SERVICE).socket), 30)
        self.app.net = 1
        self.app.do("CLOSE", first[0])
        self.assertEqual(self.take(self.app.socket), 0)                                 # у неё и так больше, чем у других
        self.apps[1].stop()                                                             # программа ушла — место свободно
        self.wait_for(lambda: self.take(self.make_app(name="late").socket) == 9)

    def test_accepted(self) -> None:
        """Чужие соединения занимают долю той программы, что их ждёт."""
        listener = self.app.listen(8080, 16)
        peers = [self.world.connect(8080, source=20000 + i) for i in range(12)]
        accepted = [self.app.accept(listener)[0] for _ in peers]
        more = [self.world.connect(8080, source=21000 + i) for i in range(11)]
        accepted += [self.app.accept(listener)[0] for _ in more]
        extra = self.world.connect(8080, source=22000)                                  # двадцать пятый сокет: соединение обрывается
        self.wait_for(lambda: extra.reset)
        self.make_app(name="other").listen(8081)
        self.world.connect(8081, source=23000)
        self.app.do("CLOSE", accepted[0])
        self.app.do("CLOSE", accepted[1])                                                # у other два сокета, значит здесь теперь можно только 23
        self.world.connect(8080, source=24000)
        self.assertEqual(self.app.accept(listener)[1][1], 24000)

    def test_leaving(self) -> None:
        """Программа отправляет тому, кто не читает, и закрывает: lwIP досылает сам, но место занимает она."""
        self.world.listen(80)
        other = self.make_app(name="other")
        theirs = other.connect("10.0.0.5", 80)
        friend = self.world.accept(80)
        peers = []
        for _ in range(60):
            number = self.app.socket()
            self.app.do("CONNECT", number, 20000, data=self.app.pack("10.0.0.5", 80))
            peer = self.world.accept(80)
            peer.room = 0
            peers.append(peer)
            try:
                self.app.send(number, bytes(60000), 1)
            except OsError as error:
                self.assertEqual(error.status, E["TIMEOUT"])
            self.app.do("CLOSE", number)
        self.assertLess(self.module.memory()[0], 24 * 70000 + 400000)
        self.assertGreaterEqual(sum(peer.reset for peer in peers), 60 - 25)
        other.send(theirs, b"alive")
        self.assertEqual(friend.receive(5), b"alive")

    def test_open_and_close_forever(self) -> None:
        """Соединяться и закрывать без конца: номера портов и память остаются другим."""
        listener = self.app.listen(9000, 16)
        for _ in range(1200):
            number = self.app.connect("127.0.0.1", 9000)
            there = self.app.accept(listener)[0]
            self.app.do("CLOSE", number)
            self.app.do("CLOSE", there)
        self.assertLess(self.module.memory()[1], 900)
        self.make_app(name="other").connect("127.0.0.1", 9000)

    def test_unread(self) -> None:
        """Непрочитанного программа держит не больше своей доли, а с остальным сеть работает."""
        self.world.listen(80)
        greedy = []
        for i in range(3):
            app = self.make_app(name=f"greedy{i}")
            for _ in range(13):
                number = app.connect("10.0.0.5", 80)
                peer = self.world.accept(80)
                peer.send(noise(120000, i))
                greedy.append((app, number, peer))
        time.sleep(1)
        self.assertLess(self.module.memory()[0], 3 << 20)
        number = self.app.connect("10.0.0.5", 80)                                       # а обычная программа передаёт в обе стороны
        peer = self.world.accept(80)
        data = noise(400000, 9)
        peer.send(data)
        sender = self.aside(self.app.send, number, data, FOREVER)
        self.assertEqual(self.app.receive_all(number, len(data)), data)
        self.assertEqual(peer.receive(len(data)), data)
        sender.result()
        for i, (app, number, _) in enumerate(greedy):                                   # жадные начали читать: ничего не пропало
            self.assertEqual(app.receive_all(number, 120000), noise(120000, i // 13), i)

    def test_empty_datagrams(self) -> None:
        """Пустая посылка тоже занимает память: счёт идёт и на них."""
        number = self.app.socket(UDP)
        self.app.do("BIND", number, 7000)
        for _ in range(8000):
            self.world.send_udp((ip("10.0.0.5"), 7), (self.world.lease, 7000), b"")
        self.assertEqual(self.app.find("example.org"), "93.184.216.34")
        self.assertLess(self.module.memory()[1], 4000)

    def test_names(self) -> None:
        """Программа ждёт имён, на которые никто не ответит, а другая свои узнаёт."""
        self.world.names["good.org"] = "10.0.0.9"
        self.world.dns_silent = True
        count = 0

        def ask() -> None:
            nonlocal count
            count += 1
            try:
                self.app.find(f"n{count}.org", 1)
            except OsError as error:
                if error.status != E["TIMEOUT"]:
                    raise
        self.assertEqual(self.take(ask), 12)
        self.world.dns_silent = False
        self.assertEqual(self.make_app(name="other").find("good.org"), "10.0.0.9")

    def test_news(self) -> None:
        """Подписок на новости сети тоже хватает не одной программе."""
        watch = lambda app: app.do("WATCH", 0, give=app.port())                         # noqa: E731
        self.assertEqual(self.take(lambda: watch(self.app)), 8)
        self.assertEqual(self.take(lambda other=self.make_app(name="other"): watch(other)), 6)


class FlowTest(NetTest):
    """Что передаётся прямо сейчас: рассказы программ и счёт байтов там, где программа промолчала."""
    FORM = "<IBBH2I2III20s24s128s64s"

    def flows(self) -> list[dict]:
        data = self.app.do("FLOWS", 0, room=20 * struct.calcsize(self.FORM))[1]
        names = ("number", "way", "state", "pause", "done", "high", "total", "total_high", "speed", "ms", "peer", "client", "name", "host")
        text = lambda raw: raw.split(b"\0")[0].decode()                                 # noqa: E731
        return [dict(zip(names, one)) | {"client": text(one[11]), "name": text(one[12]), "host": text(one[13]), "peer": ".".join(map(str, one[10][:4]))}
                for one in struct.iter_unpack(self.FORM, data)]

    def tell(self, app, number: int = 0, state: str = "RUNS", done: int = 0, total: int = 0, name: str = "song.mp3", way: str = "COMES", pause: int = 0) -> int:
        peer = app.pack("10.0.0.5", 80)
        return app.do("FLOW", data=struct.pack(self.FORM, number, N[way], N["FLOW_" + state], pause, done, 0, total, 0, 0, 0, peer, b"", name.encode(), b""))[0][0]

    def test_counts_by_itself(self) -> None:
        self.assertEqual(self.flows(), [])
        news = self.app.port()
        self.app.do("WATCH", 0, give=news)
        self.world.names["files.example.org"] = "93.184.216.34"
        self.world.listen(80)
        number = self.app.socket()
        self.app.do("CONNECT_TO", number, 20000, 80, data=b"files.example.org")
        peer = self.world.accept(80)
        self.assertEqual(self.flows(), [])                                              # соединились, но ничего ещё не передали
        peer.send(noise(200000, 1))
        self.app.receive_all(number, 200000)
        [flow] = self.flows()
        self.assertEqual((flow["client"], flow["host"], flow["peer"], flow["way"], flow["state"], flow["done"], flow["total"], flow["name"]),
                         ("app", "files.example.org", "93.184.216.34", N["COMES"], N["FLOW_RUNS"], 200000, 0, ""))
        self.wait_for(lambda: self.app.receive(news)[0].code == N["FLOWING"])
        self.app.send(number, noise(300000, 2))
        self.assertEqual((self.flows()[0]["way"], self.flows()[0]["done"]), (N["GOES"], 300000))
        advance(3500)                                                                   # соединение цело, но давно молчит: передачи нет
        self.assertEqual(self.flows(), [])

    def test_told_by_the_program(self) -> None:
        self.world.listen(80)
        other = self.make_app(name="other")
        socket = other.connect("10.0.0.5", 80)
        self.world.accept(80).send(noise(100000, 3))
        other.receive_all(socket, 100000)
        number = self.tell(other, done=100000, total=400000)
        [flow] = self.flows()                                                           # рассказ заменяет догадку, а не стоит рядом с ней
        self.assertEqual((flow["number"], flow["client"], flow["name"], flow["done"], flow["total"], flow["peer"]), (number, "other", "song.mp3", 100000, 400000, "10.0.0.5"))
        advance(1000)
        self.assertEqual(self.tell(other, number, done=300000, total=400000), number)
        self.assertAlmostEqual(self.flows()[0]["speed"], 300000, delta=9000)
        self.assertAlmostEqual(self.flows()[0]["ms"], 1000, delta=30)
        self.refused("NOT_FOUND", None, self.tell, self.app, number, "DONE")            # чужой рассказ закончить нельзя
        self.tell(other, number, "DONE", 400000, 400000)
        self.assertEqual([flow["state"] for flow in self.flows()], [N["FLOW_DONE"]])
        advance(5500)
        self.assertNotIn(number, [flow["number"] for flow in self.flows()])

    def test_ends_without_a_word(self) -> None:
        other = self.make_app(name="other")
        series, single = self.tell(other, name="1.jpg", pause=2), self.tell(other, name="film.avi")
        state = lambda number: {flow["number"]: flow["state"] for flow in self.flows()}.get(number)   # noqa: E731
        advance(2500)                                                                   # череда мелких файлов кончилась, а большой мог и задуматься
        self.assertEqual((state(series), state(single)), (N["FLOW_DONE"], N["FLOW_RUNS"]))
        other.stop()                                                                    # программа ушла посреди передачи
        self.wait_for(lambda: state(single) == N["FLOW_BROKEN"])

    def test_who_may_speak_for_others(self) -> None:
        self.refused("DENIED", None, self.app.do, "OPEN", TCP, data=b"music")           # выдать себя за другую программу нельзя
        relay = self.make_app(rights="net net.relay", name="tls")
        self.world.listen(443)
        number = relay.do("OPEN", TCP, data=b"music")[0][0]
        relay.do("CONNECT", number, 20000, data=relay.pack("10.0.0.5", 443))
        self.world.accept(443).send(noise(70000, 4))
        relay.receive_all(number, 70000)
        self.assertEqual([flow["client"] for flow in self.flows()], ["music"])
        self.refused("DENIED", None, self.make_app(rights="", name="quiet").do, "FLOW", data=bytes(struct.calcsize(self.FORM)))


class UdpTest(NetTest):
    def test_datagrams(self) -> None:
        number = self.app.socket(UDP)
        self.assertEqual(self.app.send_to(number, "10.0.0.5", 7000, b"question"), 8)
        self.world.wait(lambda: self.world.datagrams.get(7000))
        source, target, body = self.world.datagrams[7000][0]
        self.assertEqual((source[0], target, body), (self.world.lease, ip("10.0.0.5"), b"question"))
        self.assertEqual(self.app.address(number)[1], source[1])
        self.world.send_udp((ip("10.0.0.5"), 7000), source, b"answer one")
        self.world.send_udp((ip("10.0.0.6"), 7001), source, b"")
        self.assertEqual(self.app.receive_from(number), (b"answer one", ("10.0.0.5", 7000)))
        self.assertEqual(self.app.receive_from(number), (b"", ("10.0.0.6", 7001)))
        self.refused("TIMEOUT", None, self.app.receive_from, number, 100)

    def test_group(self) -> None:
        """Посылку, адресованную группе, сокет получает, только вступив в неё (NET_JOIN): так Windows ищет компьютеры
        для раздела «Сеть». О вступлении и выходе ОС говорит роутеру сообщениями IGMP."""
        group, port = ip("239.255.255.250"), 3702
        number = self.app.socket(UDP)
        self.app.do("BIND", number, port)
        asker = (ip("10.0.0.5"), 5000)
        self.world.send_udp(asker, (group, port), b"before")
        self.refused("TIMEOUT", None, self.app.receive_from, number, 200)              # не в группе — посылка не наша
        self.app.do("SET", number, N["JOIN"], int.from_bytes(group, "little"))
        self.world.wait(lambda: (0x16, group) in self.world.reports)                    # 0x16 — «я в группе» (IGMP версии 2)
        self.world.send_udp(asker, (group, port), b"who is here?")
        self.assertEqual(self.app.receive_from(number), (b"who is here?", ("10.0.0.5", 5000)))
        self.assertEqual(self.app.send_to(number, "10.0.0.5", 5000, b"me"), 2)          # ответ — лично спросившему
        self.world.wait(lambda: self.world.datagrams.get(5000))
        self.assertEqual(self.world.datagrams[5000][0][1:], (ip("10.0.0.5"), b"me"))
        self.assertEqual(self.app.send_to(number, "239.255.255.250", port, b"hello"), 5)  # и своё слово — всей группе
        self.world.wait(lambda: self.world.datagrams.get(port))
        self.assertEqual(self.world.datagrams[port][0][1:], (group, b"hello"))
        self.refused("BAD_VALUE", None, self.app.do, "SET", number, N["JOIN"], int.from_bytes(group, "little"))            # уже в группе
        other = self.app.socket(UDP)
        self.refused("BAD_VALUE", None, self.app.do, "SET", other, N["JOIN"], int.from_bytes(ip("10.0.0.9"), "little"))    # не адрес группы
        self.refused("BAD_VALUE", None, self.app.do, "SET", self.app.socket(TCP), N["JOIN"], int.from_bytes(group, "little"))
        self.app.do("CLOSE", number)
        self.world.wait(lambda: (0x17, group) in self.world.reports)                    # 0x17 — «я ушёл»
        self.assertEqual(self.world.errors, [])

    def test_long_in_parts(self) -> None:
        number = self.app.socket(UDP)
        data = noise(20000)
        self.app.send_to(number, "10.0.0.5", 7000, data)
        self.world.wait(lambda: self.world.datagrams.get(7000))
        source, _, body = self.world.datagrams[7000][0]
        self.assertEqual(body, data)
        self.world.send_udp((ip("10.0.0.5"), 7000), source, data[:9000])
        self.assertEqual(self.app.receive_from(number)[0], data[:9000])
        self.world.send_udp((ip("10.0.0.5"), 7000), source, data[:9000])                # места меньше, чем пришло
        ret, got = self.app.do("RECEIVE", number, 5000, 0, room=100)
        self.assertEqual((ret[:2], got), ([100, 9000], data[:100]))
        self.refused("TOO_BIG", None, self.app.send_to, number, "10.0.0.5", 7000, bytes(65508))

    def test_connected(self) -> None:
        number = self.app.connect("10.0.0.5", 7000, kind=UDP)
        self.app.send(number, b"one")
        self.world.wait(lambda: self.world.datagrams.get(7000))
        source = self.world.datagrams[7000][0][0]
        self.world.send_udp((ip("10.0.0.6"), 7000), source, b"stranger")                # от чужого не принимаем
        self.world.send_udp((ip("10.0.0.5"), 7000), source, b"friend")
        self.assertEqual(self.app.receive_some(number), b"friend")

    def test_flood(self) -> None:
        """Никто не читает — лишнее пропадает, служба жива и память ограничена."""
        number = self.app.socket(UDP)
        self.app.do("BIND", number, 7000)
        for _ in range(500):
            self.world.send_udp((ip("10.0.0.5"), 7), (self.world.lease, 7000), bytes(1400))
        time.sleep(0.5)
        self.assertLess(self.module.memory()[0], 400000)
        self.assertEqual(self.app.find("example.org"), "93.184.216.34")
        self.assertEqual(len(self.app.receive_some(number)), 1400)


class FindTest(NetTest):
    def test_names(self) -> None:
        self.assertEqual(self.app.find("example.org"), "93.184.216.34")
        self.assertEqual(self.app.find("example.org"), "93.184.216.34")
        self.assertEqual(len(self.world.queries), 1)                                    # второй раз — из памяти
        self.assertEqual(self.app.find("192.168.7.8"), "192.168.7.8")
        self.assertEqual(self.app.find("localhost"), "127.0.0.1")
        self.refused("IO", "NO_NAME", self.app.find, "nowhere.example")
        self.refused("BAD_VALUE", None, self.app.find, "")
        self.refused("BAD_VALUE", None, self.app.find, "x" * 300)
        self.refused("BAD_VALUE", None, self.app.find, "exa\0mple")
        self.assertEqual(self.app.find("example.org"), "93.184.216.34")

    def connect_to(self, name: str, port: int, ms: int = 20000) -> int:
        number = self.app.socket()
        self.app.do("CONNECT_TO", number, ms, port, data=name.encode())
        return number

    def test_connect_by_name(self) -> None:
        """Узнать адрес и соединиться одним вызовом."""
        self.world.names["shop.org"] = "10.0.0.5"
        self.world.listen(80)
        for name in ("shop.org", "shop.org", "10.0.0.5"):                               # второй раз имя уже известно, третий — и узнавать нечего
            number = self.connect_to(name, 80)
            peer = self.world.accept(80)
            self.app.send(number, b"hello")
            self.assertEqual(peer.receive(5), b"hello")
            self.assertEqual(self.app.address(number, 1), ("10.0.0.5", 80))
            self.refused("EXISTS", None, self.app.do, "CONNECT_TO", number, 0, 80, data=b"shop.org")
        self.refused("IO", "NO_NAME", self.connect_to, "nowhere.example", 80)
        self.refused("IO", "REFUSED", self.connect_to, "shop.org", 81)
        for name, port in (("", 80), ("a" * 300, 80), ("a\0b", 80), ("shop.org", 0), ("shop.org", 65536)):
            self.refused("BAD_VALUE", None, self.connect_to, name, port)
        self.refused("BAD_VALUE", None, self.app.do, "CONNECT_TO", self.app.socket(UDP), 100, 80, data=b"shop.org")

    def test_connect_by_name_aside(self) -> None:
        """Не ждать: сокет сам скажет, когда соединится, а не выйдет — почему."""
        self.world.names["shop.org"] = "10.0.0.5"
        self.world.listen(80)
        for name, port, mask, why in (("shop.org", 80, CAN_SEND, None), ("nowhere.example", 80, CAN_SEND | FAILED, "NO_NAME"), ("shop.org", 81, CAN_SEND | FAILED, "REFUSED")):
            number = self.app.socket()
            self.refused("TIMEOUT", None, self.app.do, "CONNECT_TO", number, 0, port, data=name.encode())
            self.assertEqual(self.app.ready([(number, CAN_SEND)], 20000), [mask], name)
            if why:
                self.refused("IO", why, self.app.do, "CONNECT_TO", number, 0, port, data=name.encode())
        self.world.dns_silent = True                                                    # закрыть, пока имя ещё узнают
        number = self.app.socket()
        self.refused("TIMEOUT", None, self.app.do, "CONNECT_TO", number, 100, 80, data=b"slow.org")
        self.app.do("CLOSE", number)
        for _ in range(60):
            advance(1000)
            time.sleep(0.005)
        self.assertTrue(self.app.info()["flags"] & N["ONLINE"])

    def test_silence(self) -> None:
        self.world.dns_silent = True
        self.refused("TIMEOUT", None, self.app.find, "example.org", 200)
        waiting = self.aside(self.app.find, "other.org", FOREVER)
        for _ in range(60):
            advance(1000)
            time.sleep(0.01)
        self.refused("IO", "NO_NAME", waiting.result)

    def test_false_answers(self) -> None:
        """Чужой ответ — с другим номером или от другого сервера — не принимаем."""
        self.world.dns_silent = True
        waiting = self.aside(self.app.find, "example.org")
        self.world.wait(lambda: self.world.queries)
        name, port, number = self.world.queries[0]
        body = struct.pack(">HHHHHH", 0, 0x8180, 1, 1, 0, 0) + b"\7example\3org\0\0\1\0\1\xc0\x0c" + struct.pack(">HHIH", 1, 1, 60, 4) + ip("6.6.6.6")
        for wrong in (number ^ 1, number ^ 0x8000):
            self.world.send_udp((ip("10.0.0.1"), 53), (self.world.lease, port), struct.pack(">H", wrong) + body[2:])
        self.world.send_udp((ip("10.0.0.9"), 53), (self.world.lease, port), struct.pack(">H", number) + body[2:])
        time.sleep(0.2)
        self.world.dns_silent = False
        self.assertEqual(waiting.result(), "93.184.216.34")

    def test_many(self) -> None:
        for i in range(40):
            self.world.names[f"n{i}.org"] = f"1.1.1.{i}"
        apps = [self.make_app(name=f"a{i}") for i in range(4)]
        found = [self.aside(app.find, f"n{i}.org") for i, app in enumerate(apps)]
        self.assertEqual([f.result() for f in found], [f"1.1.1.{i}" for i in range(4)])
        self.assertEqual([self.app.find(f"n{i}.org") for i in range(40)], [f"1.1.1.{i}" for i in range(40)])


class ReadyTest(NetTest):
    def test_select(self) -> None:
        self.world.listen(80)
        a, listener, udp = self.app.connect("10.0.0.5", 80), self.app.listen(8080), self.app.socket(UDP)
        peer = self.world.accept(80)
        wants = [(a, CAN_RECEIVE), (listener, CAN_RECEIVE), (udp, CAN_RECEIVE)]
        self.assertEqual(self.app.ready(wants), [0, 0, 0])
        start = time.time()
        self.assertEqual(self.app.ready(wants, 200), [0, 0, 0])
        self.assertGreater(time.time() - start, 0.15)
        self.assertEqual(self.app.ready([(a, CAN_SEND | CAN_RECEIVE)]), [CAN_SEND])
        waiting = self.aside(self.app.ready, wants, FOREVER)
        peer.send(b"x")
        self.assertEqual(waiting.result(), [CAN_RECEIVE, 0, 0])
        self.world.connect(8080)
        self.wait_for(lambda: self.app.ready(wants) == [CAN_RECEIVE, CAN_RECEIVE, 0])
        peer.abort()
        self.wait_for(lambda: self.app.ready(wants)[0] & FAILED)
        self.assertEqual(self.app.ready([(999, CAN_RECEIVE)]), [FAILED])

    def test_events(self) -> None:
        self.world.listen(80)
        number, port = self.app.connect("10.0.0.5", 80), self.app.port()
        peer = self.world.accept(80)
        self.app.do("WATCH", number, CAN_RECEIVE, give=port)
        news = lambda ms=5000: (got := self.app.receive(port, ms)) and tuple(got[0].arg)[:2]  # noqa: E731
        self.assertIsNone(news(100))
        peer.send(b"one")
        self.assertEqual(news(), (number, CAN_RECEIVE))
        peer.send(b"two")
        self.assertIsNone(news(200))                                                    # о том же второй раз не говорим
        self.assertEqual(self.app.receive_all(number, 6), b"onetwo")
        peer.send(b"three")
        self.assertEqual(news(), (number, CAN_RECEIVE))
        peer.abort()
        self.assertEqual(news()[1] & FAILED, FAILED)

    def test_waiting_calls_are_bounded(self) -> None:
        """Вызовы, чьи клиенты не дождались, не занимают места вечно."""
        number = self.app.socket(UDP)
        for _ in range(70):
            with self.assertRaises(OsError) as caught:
                self.app.call(self.app.net, N["RECEIVE"], number, FOREVER, 0, room=10, timeout=1)
            self.assertEqual(caught.exception.status, E["TIMEOUT"])
        self.assertEqual(self.app.find("example.org"), "93.184.216.34")


class GarbageTest(NetTest):
    """Мусор из сети не роняет службу: у неё нет ни сбоев, ни утечки памяти."""

    def throw(self, seed: int) -> None:
        self.world_checked = False
        self.world.listen(80)
        self.app.listen(8080)
        udp = self.app.socket(UDP)
        self.app.do("BIND", udp, 7000)
        number = self.app.connect("10.0.0.5", 80)
        peer = self.world.accept(80)
        dice = random.Random(seed)
        samples = []
        real = self.world.send_frame
        self.world.send_frame = lambda frame: samples.append(frame)
        with self.world.lock:
            self.world.send_udp((ip("10.0.0.5"), 7), (self.world.lease, 7000), noise(300))
            self.world.send_udp((ip("10.0.0.5"), 7), (self.world.lease, 7000), noise(4000))
            self.world.send_udp((self.world.address, 53), (self.world.lease, 7000), noise(60))
            self.world.send_ip(self.world.address, self.world.lease, 1, struct.pack(">BBHHH", 8, 0, 0xF7FF, 0, 0))
            peer.segment(16 | 8, noise(100))
            peer.segment(2, options=b"\2\4\5\xb4\3\3\7\1")
            self.world.lease_out(bytes(240) + b"\x35\1\1\xff")
            good = (b"\xff" * 6 + self.world.mac + b"\x08\x06" + struct.pack(">HHBBH", 1, 0x800, 6, 4, 1) + self.world.mac + self.world.address + bytes(6) + self.world.lease)
            samples.append(good)
        self.world.send_frame = real
        for _ in range(6000):
            frame = bytearray(dice.choice(samples))
            for _ in range(dice.randrange(1, 6)):
                kind = dice.randrange(4)
                at = dice.randrange(min(len(frame), 80))
                if kind == 0:
                    frame[at] = dice.randrange(256)
                elif kind == 1:
                    frame[at] = dice.choice((0, 1, 0x7F, 0x80, 0xFF))
                elif kind == 2:
                    frame = frame[:max(14, dice.randrange(len(frame) + 1))]
                elif len(frame) > 60:
                    frame += dice.randbytes(dice.randrange(200))
            if dice.random() < 0.8 and len(frame) > 34 and frame[12:14] == b"\x08\0":     # починить суммы, чтобы испорченное прошло глубже
                from world import checksum
                size = (frame[14] & 15) * 4
                frame[24:26] = b"\0\0"
                frame[24:26] = struct.pack(">H", checksum(bytes(frame[14:14 + size])))
                body = bytes(frame[14 + size:14 + struct.unpack(">H", frame[16:18])[0]])
                place = {6: 16, 17: 6}.get(frame[23])
                if place and len(body) > place + 2:
                    body = body[:place] + b"\0\0" + body[place + 2:]
                    total = checksum(bytes(frame[26:34]) + struct.pack(">BBH", 0, frame[23], len(body)) + body)
                    frame[14 + size + place:16 + size + place] = struct.pack(">H", total)
            self.link.deliver(bytes(frame[:1514]))
            if dice.random() < 0.02:
                time.sleep(0.005)
        self.wait_for(lambda: not self.link.queue)
        self.link.deliver(good)                                                         # испорченный ARP мог подменить адрес роутера
        self.assertEqual(self.module.faults(), 0)
        self.world.names["alive.test"] = "1.2.3.4"
        if self.app.info()["address"] == "10.0.0.77":
            self.assertEqual(self.app.find("alive.test"), "1.2.3.4")
        self.app.do("CLOSE", number)
        self.assertLess(self.module.memory()[0], 700000)

    def test_garbage_1(self) -> None:
        self.throw(1)

    def test_garbage_2(self) -> None:
        self.throw(2)

    def test_garbage_3(self) -> None:
        self.throw(3)
