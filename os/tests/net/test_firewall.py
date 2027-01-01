"""Кому можно в сеть: правила net.access.* и чужие из интернета (modules/net/firewall.cpp)."""
import struct
import time

from bench import N, TCP, UDP, NetTest
from world import SYN, Peer, checksum, ip

HOME, ALL = N["ACCESS_HOME"], N["ACCESS_ALL"]
FAR, NEAR = "93.184.216.34", "10.0.0.5"                                                 # сервер в интернете и компьютер дома


class RulesTest(NetTest):
    """Правила для программ: куда пускают и что слышит программа, которую не пустили."""

    def setUp(self) -> None:
        super().setUp()
        self.world.names |= {"nas.lan": NEAR, "printer": NEAR, "liar.lan": FAR}
        for port in (80, 53):
            self.world.listen(port)
        self.person = self.make_app(rights="net settings.write", name="preferences")

    def rule(self, value: str | None, name: str = "app") -> None:
        """Человек сменил правило. Служба узнаёт о нём событием, поэтому дождаться, что оно действует."""
        self.settings.put(f"net.access.{name}", value)
        access = {None: ALL, "home": HOME}.get(value, 0)
        probe = self.make_app(name=name.replace(".r", "R"))
        def ready() -> bool:
            number = probe.socket()
            mine = [talk for talk in self.talks() if talk["client"] == probe.name]
            probe.do("CLOSE", number)
            return mine[0]["access"] == access
        self.wait_for(ready)
        probe.stop()
        self.apps.remove(probe)

    def forbidden(self, wanted: int, action, *args) -> None:
        why = self.refused("IO", "FORBIDDEN", action, *args)
        self.assertEqual(why.ret[1], wanted)

    def to(self, name: str, port: int = 80, app=None) -> int:
        app = app or self.app
        number = app.socket()
        app.do("CONNECT_TO", number, 20000, port, data=name.encode())
        return number

    def talks(self) -> list[dict]:
        ret, data = self.person.do("TALKS", 0, room=20000)
        size = 24 + 64 + 20 + 20 + 4
        self.assertEqual(len(data), ret[0] * size)
        out = []
        for at in range(0, len(data), size):
            one = data[at:at + size]
            kind, state, came, access = one[128:132]
            out.append({"client": self.text(one[:24]), "host": self.text(one[24:88]), "peer": self.person.unpack(one[108:128]), "kind": kind, "state": state, "came": came, "access": access})
        return out

    def blocks(self) -> list[dict]:
        ret, data = self.person.do("BLOCKS", 0, room=20000)
        size = 24 + 64 + 20 + 12
        self.assertEqual(len(data), ret[0] * size)
        out = []
        for at in range(0, len(data), size):
            one = data[at:at + size]
            wanted, times, ms = struct.unpack("<3I", one[108:120])
            peer = self.person.unpack(one[88:108]) if one[106] else None
            out.append({"client": self.text(one[:24]), "host": self.text(one[24:88]), "peer": peer, "wanted": wanted, "times": times, "ms": ms})
        return out

    def torn(self, peer: Peer) -> None:
        peer.wait(lambda: False)                                                        # ждёт, пока соединение не оборвут
        self.assertTrue(peer.reset)

    @staticmethod
    def text(data: bytes) -> str:
        return data.split(b"\0")[0].decode()

    def test_everything_by_default(self) -> None:
        for name in ("example.org", "nas.lan"):
            self.to(name)
            self.world.accept(80)
        self.app.connect(FAR, 80)
        self.assertEqual(self.blocks(), [])

    def test_only_home(self) -> None:
        self.rule("home")
        for name in ("nas.lan", "printer", NEAR):
            self.to(name)
            self.world.accept(80)
        self.app.connect(NEAR, 80)
        self.app.connect("127.0.0.1", self.app.address(self.app.listen(0))[1])         # и сама с собой
        self.app.do("PING", 5000, 1, data=self.app.pack(NEAR, 0))
        self.assertEqual(self.app.find("nas.lan"), NEAR)
        asked = len(self.world.queries)
        self.forbidden(ALL, self.to, "example.org")
        self.forbidden(ALL, self.app.find, "example.org")
        self.assertEqual(len(self.world.queries), asked)                                # и вопроса об имени в интернет не ушло
        self.forbidden(ALL, self.to, FAR)
        self.forbidden(ALL, self.app.connect, FAR, 80)
        self.forbidden(ALL, self.to, "liar.lan")                                        # имя домашнее, а адрес — нет
        self.forbidden(ALL, self.app.connect, NEAR, 53)                                 # сервер имён передаст сказанное дальше
        self.forbidden(ALL, lambda: self.app.do("PING", 300, 1, data=self.app.pack(FAR, 0)))
        number = self.app.socket(UDP)
        self.assertEqual(self.app.send_to(number, NEAR, 5000, b"hello"), 5)
        self.forbidden(ALL, self.app.send_to, number, FAR, 5000, b"hello")
        self.forbidden(ALL, self.app.connect, FAR, 5000, 0, UDP)
        self.world.wait(lambda: self.world.datagrams.get(5000))
        self.assertEqual(len(self.world.datagrams[5000]), 1)

    def test_right_for_home_only(self) -> None:
        """Право net.home: дальше дома хода нет, что бы ни выбрал человек, и беспокоить его отказом незачем."""
        home = self.make_app(rights="net.home net.listen", name="netinput")
        for value in (None, "internet"):
            self.settings.put("net.access.netinput", value)
            self.to("nas.lan", app=home)
            self.world.accept(80)
            self.assertEqual(home.find("nas.lan"), NEAR)
            home.do("PING", 5000, 1, data=home.pack(NEAR, 0))
            self.forbidden(ALL, self.to, "example.org", 80, home)
            self.forbidden(ALL, home.find, "example.org")
            self.forbidden(ALL, home.connect, FAR, 80)
            self.forbidden(ALL, lambda: home.do("PING", 300, 1, data=home.pack(FAR, 0)))
        self.assertEqual(self.blocks(), [])
        home.listen(5079)
        self.rule("none", "netinput")
        self.forbidden(HOME, self.to, "nas.lan", 80, home)                              # а запретить ей и дом человек может
        self.assertEqual([one["client"] for one in self.blocks()], ["netinput"])

    def test_nowhere(self) -> None:
        for word in ("none", "слово из будущего"):                                      # незнакомое слово — тоже запрет
            self.rule(word)
            self.forbidden(HOME, self.app.connect, NEAR, 80)
            self.forbidden(HOME, self.app.connect, "127.0.0.1", 80)
            self.forbidden(ALL, self.app.connect, FAR, 80)
            self.forbidden(HOME, self.to, "printer")
            self.forbidden(ALL, self.to, "example.org")
            self.forbidden(HOME, self.app.find, "nas.lan")
            self.forbidden(HOME, self.app.listen, 8080)
            number = self.app.socket(UDP)
            self.forbidden(HOME, self.app.do, "BIND", number, 5000)
            self.forbidden(HOME, self.app.send_to, number, NEAR, 5000, b"hello")
            self.forbidden(HOME, self.app.do, "SET", number, N["JOIN"], struct.unpack("<I", ip("239.255.255.250"))[0])
        self.rule(None)
        self.app.connect(NEAR, 80)

    def test_names_with_capitals(self) -> None:
        """В ключах настроек больших букв нет: Radio записана как «.radio»."""
        self.rule("none", ".radio")
        big, small = self.make_app(name="Radio"), self.make_app(name="radio")
        self.forbidden(HOME, big.connect, NEAR, 80)
        small.connect(NEAR, 80)

    def test_middleman(self) -> None:
        """tls открывает соединения для других — правило судит того, для кого."""
        tls = self.make_app(rights="net net.relay", name="tls")
        self.rule("home")
        number = tls.do("OPEN", TCP, data=b"app")[0][0]
        self.forbidden(ALL, lambda: tls.do("CONNECT_TO", number, 20000, 443, data=b"example.org"))
        self.to("example.org", app=tls)                                                 # самой ей можно
        self.assertEqual([(b["client"], b["host"]) for b in self.blocks()], [("app", "example.org")])

    def test_proxy_is_the_internet(self) -> None:
        self.world.names["gate.lan"] = "10.0.0.9"
        self.world.listen(3128)
        self.settings.put("net.proxy.address", "gate.lan:3128")
        self.settings.put("net.proxy.on", "yes")
        talk = self.aside(lambda: self.to("example.org"))
        proxy = self.world.accept(3128)                                                 # кому можно всё, идёт через прокси
        ask = b"CONNECT example.org:80 HTTP/1.1\r\nHost: example.org:80\r\n\r\n"
        self.assertEqual(proxy.receive(len(ask)), ask)
        proxy.send(b"HTTP/1.1 200 OK\r\n\r\n")
        number = talk.result()
        self.rule("home")                                                               # адрес у прокси домашний, а собеседник — нет
        self.refused("IO", "FORBIDDEN", self.app.receive_some, number)
        self.forbidden(ALL, self.to, "example.org")
        self.forbidden(ALL, self.app.connect, "10.0.0.9", 3128)                         # и самой к нему нельзя
        self.to("nas.lan")
        self.assertEqual(self.world.listeners[3128], [])

    def test_proxy_before_it_is_known(self) -> None:
        """Прокси назван именем, а какой у него адрес, ещё никто не спрашивал. Чужая программа не должна проскочить через него по адресу."""
        self.world.names["gate.lan"] = "10.0.0.9"
        self.world.listen(3128)
        self.settings.put("net.proxy.address", "gate.lan:3128")
        self.settings.put("net.proxy.on", "yes")
        self.rule("home")
        self.forbidden(ALL, self.app.connect, "10.0.0.9", 3128)
        self.forbidden(ALL, self.app.connect, NEAR, 3128)                               # может, прокси — это он: пока неизвестно
        other = self.make_app(name="other")
        talk = self.aside(lambda: self.to("example.org", app=other))
        self.world.accept(3128)                                                         # узнали, где прокси
        self.app.connect(NEAR, 3128)                                                    # этот — просто компьютер в доме
        self.forbidden(ALL, self.app.connect, "10.0.0.9", 3128)
        other.stop()
        self.apps.remove(other)
        with self.assertRaises(Exception):
            talk.result()

    def test_datagrams(self) -> None:
        """UDP: после запрета не ждём и ответов из интернета на то, что спросили раньше."""
        number = self.app.socket(UDP)
        self.app.do("BIND", number, 5000)
        self.app.send_to(number, FAR, 7000, b"question")
        self.world.wait(lambda: self.world.datagrams.get(7000))
        self.rule("home")
        self.world.send_udp((ip(FAR), 7000), (self.world.lease, 5000), b"late answer")
        self.world.send_udp((ip(NEAR), 7000), (self.world.lease, 5000), b"from home")
        self.assertEqual(self.app.receive_from(number), (b"from home", (NEAR, 7000)))
        self.forbidden(ALL, self.app.send_to, number, FAR, 7000, b"more")
        waiting = self.aside(lambda: self.app.receive_from(number))
        self.rule("none")
        self.forbidden(HOME, waiting.result)                                            # кто ждал — узнал сразу
        self.rule(None)
        self.app.send_to(number, FAR, 7000, b"again")                                   # сокет цел: разрешили — снова при деле

    def test_names_of_the_house_stay_home(self) -> None:
        """Сервер имён назначен из интернета: программе «только домашняя сеть» он не поможет, и спрашивать его за неё незачем."""
        self.world.dns_address = ip(FAR)
        self.link.set_up(False)
        self.link.set_up(True)
        self.wait_for(lambda: self.app.info(0)["dns"] == FAR)
        self.rule("home")
        began = time.monotonic()
        self.refused("IO", "NO_NAME", self.to, "secret-from-home.lan")
        self.assertLess(time.monotonic() - began, 1)                                    # спросили бы — ждали бы ответа, а его нет
        self.app.connect(NEAR, 80)                                                      # по адресу — можно

    def test_wide_mask(self) -> None:
        """Сервер DHCP назвал маску в ноль единиц: весь интернет стал бы «нашей сетью». Не станет."""
        self.world.mask = ip("128.0.0.0")
        self.link.set_up(False)
        self.link.set_up(True)
        self.wait_for(lambda: self.app.info(0)["mask"] == "128.0.0.0")
        self.rule("home")
        self.forbidden(ALL, self.app.connect, "9.0.0.1", 80)

    def test_neighbours(self) -> None:
        """Кто ещё есть в доме, программе с диска без права на сеть не скажем. Своим — пожалуйста."""
        self.app.connect(NEAR, 80)
        self.assertTrue(self.app.do("NEIGHBOUR", 0, room=12)[1])
        own, alien = self.make_app(rights="", name="clock"), self.make_app(rights="", name="game")
        alien.placed("/evo/APPS/Game.app")
        self.assertTrue(own.do("NEIGHBOUR", 0, room=12)[1])
        self.refused("DENIED", None, alien.do, "NEIGHBOUR", 0, room=12)

    def test_change_cuts(self) -> None:
        """Новое правило действует сразу: лишнее обрывается, разрешённое живёт."""
        far, waits = self.app.connect(FAR, 80), self.app.listen(8080)
        there = self.world.accept(80)
        near = self.app.connect(NEAR, 80)
        friend = self.world.accept(80)
        there.send(b"last words")
        self.wait_for(lambda: self.app.receive_some(far, flags=N["PEEK"]) == b"last words")
        self.rule("home")
        self.assertEqual(self.app.receive_some(far), b"last words")                     # пришедшее раньше — её
        self.forbidden(ALL, self.app.receive_some, far)
        self.forbidden(ALL, self.app.send, far, b"more")
        self.torn(there)
        self.assertEqual(self.app.send(near, b"still here"), 10)
        self.assertEqual(friend.receive(10), b"still here")
        guest = self.world.connect(8080)
        self.app.accept(waits)
        waiting = self.aside(lambda: self.app.accept(waits))
        self.rule("none")
        self.forbidden(HOME, waiting.result)
        self.forbidden(HOME, self.app.receive_some, near)
        self.torn(guest)
        self.torn(friend)
        self.rule(None)
        self.app.connect(FAR, 80)                                                       # передумал — снова можно

    def test_waiting_for_an_address(self) -> None:
        """Правило сменили, пока узнавали адрес: соединяться уже не с кем."""
        self.world.dns_silent = True
        number = self.app.socket()
        self.refused("TIMEOUT", None, lambda: self.app.do("CONNECT_TO", number, 0, 80, data=b"example.org"))
        self.rule("home")
        self.refused("IO", "FORBIDDEN", self.app.receive_some, number)

    def test_blocks(self) -> None:
        """Отказ — новость один раз, а не сто: её покажут человеку."""
        port = self.person.port()
        self.person.do("WATCH", 0, give=port)
        self.assertEqual(self.person.receive(port, 5000)[0].code, N["CHANGED"])
        self.rule("home")
        for _ in range(5):
            self.forbidden(ALL, self.to, "example.org")
        self.assertEqual(self.person.receive(port, 5000)[0].code, N["BLOCKED"])
        self.assertIsNone(self.person.receive(port, 300))
        block, = self.blocks()
        self.assertEqual((block["client"], block["host"], block["peer"], block["wanted"], block["times"]), ("app", "example.org", None, ALL, 5))
        self.forbidden(ALL, self.app.connect, FAR, 443)
        self.assertEqual([(b["host"], b["peer"], b["times"]) for b in self.blocks()], [("", (FAR, 443), 6)])
        self.assertEqual(self.person.receive(port, 5000)[0].code, N["BLOCKED"])         # новая попытка — снова новость, но не чаще раза в секунду
        self.rule(None)
        self.assertEqual(self.blocks(), [])                                             # разрешили — говорить не о чем
        self.refused("DENIED", None, self.app.do, "BLOCKS", 0)
        self.refused("DENIED", None, self.app.do, "TALKS", 0)

    def test_talks(self) -> None:
        self.to("example.org")
        self.app.listen(8080)
        guest = self.world.connect(8080, NEAR, 40000)
        ours = lambda: [t for t in self.talks() if t["client"] == "app"]                # noqa: E731
        self.wait_for(lambda: len(ours()) == 3)                                         # гость считает себя подключённым чуть раньше, чем плата
        mine = ours()
        self.assertEqual([(t["host"], t["peer"][0], t["state"], t["came"]) for t in mine],
                         [("", NEAR, N["TALK_RUNS"], 1), ("", "0.0.0.0", N["TALK_LISTENS"], 0), ("example.org", FAR, N["TALK_RUNS"], 0)])
        self.assertTrue(guest.open)
        first = self.person.do("TALKS", 0, room=132)                                    # не поместилось — сказали, с какого продолжить
        self.assertEqual(first[0][:2], [1, 1])


class StrangerTest(NetTest):
    """Из интернета к плате: начать разговор нельзя, ответить на наш — можно."""

    def test_tcp(self) -> None:
        self.app.listen(8080)
        for port in (8080, 9):                                                          # и на занятый порт, и на свободный
            key = ip(FAR), 40000 + port, self.world.lease, port
            with self.world.lock:
                peer = self.world.peers[key] = Peer(self.world, key)
                peer.hello(SYN)
            time.sleep(0.4)
            self.assertFalse(peer.open or peer.reset, port)                             # тишина: ни «да», ни «нет»
            with self.world.lock:
                del self.world.peers[key]
        self.world.connect(8080)                                                        # из дома — пожалуйста

    def test_ping(self) -> None:
        with self.world.lock:
            question = struct.pack(">BBHHH", 8, 0, 0, 7, 1) + b"are you there"
            self.world.send_ip(ip(FAR), self.world.lease, 1, question[:2] + struct.pack(">H", checksum(question)) + question[4:])
        time.sleep(0.3)
        self.assertEqual(self.world.pings, [])
        self.assertEqual(self.world.ping(b"home")[8:], b"home")

    def test_udp(self) -> None:
        number = self.app.socket(UDP)
        self.app.do("BIND", number, 5000)
        stranger, ours = (ip(FAR), 7000), (self.world.lease, 5000)
        self.world.send_udp(stranger, ours, b"knock knock")
        self.world.send_udp(stranger, (self.world.lease, 5001), b"nobody here")         # свободный порт: и отказа не посылаем
        self.world.send_udp((ip(NEAR), 7000), ours, b"from home")
        self.assertEqual(self.app.receive_from(number), (b"from home", (NEAR, 7000)))
        self.app.send_to(number, FAR, 7000, b"question")
        self.world.wait(lambda: self.world.datagrams.get(7000))
        self.world.send_udp(stranger, ours, b"answer")
        self.assertEqual(self.app.receive_from(number), (b"answer", (FAR, 7000)))
        self.assertEqual(self.world.pings, [])                                          # ICMP «порт закрыт» наружу не ушёл

    def test_home_is_wider_than_the_net(self) -> None:
        """Дома бывает и две сети: адреса 192.168.* роутеры интернета не передают."""
        self.app.listen(8080)
        self.world.connect(8080, "192.168.7.7")
