"""Служба tls: соединения, отказы, порча, сертификаты пользователя."""
import random
import ssl
import time

from bench import E, FOREVER, N, T, Net, OsError, Server, TlsTest, advance, certificates, host

CAN_RECEIVE, CAN_SEND, FAILED = N["CAN_RECEIVE"], N["CAN_SEND"], N["FAILED"]
V12, V13 = ssl.TLSVersion.TLSv1_2, ssl.TLSVersion.TLSv1_3


def noise(size: int, seed: int = 1) -> bytes:
    return random.Random(seed).randbytes(size)


class TalkTest(TlsTest):
    trusted = ("root", "other-root")

    def test_versions(self) -> None:
        for certificate in ("good", "rsa"):
            for version, number in ((V13, 0x304), (V12, 0x303)):
                self.certificate, self.versions = certificate, version
                socket, server = self.pair()
                info = self.app.info(socket)
                self.assertEqual((info["version"], info["resumed"], server.tls.version()), (number, 0, {0x304: "TLSv1.3", 0x303: "TLSv1.2"}[number]))
                self.assertTrue(info["name"].startswith("TLS"))
                self.assertEqual(self.app.send(socket, b"hello"), 5)
                self.assertEqual(server.receive(5), b"hello")
                self.net.reply_from(server, b"good day")
                self.assertEqual(self.app.receive_some(socket), b"good day")
                self.net.goodbye(server)
                self.assertEqual(self.app.receive_some(socket), b"")
                self.app.do("CLOSE", socket)
        self.assertEqual(self.net.names, [("shop.org", 443)] * len(self.servers))

    def test_suites(self) -> None:
        """Каждый способ защиты TLS 1.2 и каждая кривая: против OpenSSL, с данными в обе стороны."""
        for suite, certificate in ((s + "-" + c, k) for s, k in (("ECDHE-ECDSA", "good"), ("ECDHE-RSA", "rsa")) for c in ("CHACHA20-POLY1305", "AES128-GCM-SHA256", "AES256-GCM-SHA384")):
            self.talk(certificate, V12, lambda context, suite=suite: context.set_ciphers(suite), suite)
        for curve in ("prime256v1", "X25519", "secp384r1", "secp521r1"):
            self.talk("good", V13, lambda context, curve=curve: context.set_ecdh_curve(curve), None)

    def talk(self, certificate: str, version, changes, suite: str | None) -> None:
        self.contexts.clear()
        self.certificate, self.versions, self.context_changes = certificate, version, changes
        socket, server = self.pair()
        if suite:
            self.assertEqual(server.tls.cipher()[0], suite)
        data = noise(40000)
        self.app.send(socket, data)
        self.assertEqual(server.receive(len(data)), data)
        self.net.reply_from(server, data[::-1])
        self.assertEqual(self.app.receive_all(socket, len(data)), data[::-1])

    def test_much_both_ways(self) -> None:
        socket, server = self.pair()
        self.net.piece = 1000                                                           # сеть отдаёт понемногу
        up, down = noise(700000, 1), noise(600000, 2)
        self.net.reply_from(server, down)
        sending = self.aside(self.app.send, socket, up)
        self.assertEqual(self.app.receive_all(socket, len(down)), down)
        self.assertEqual(sending.result(), len(up))
        self.assertEqual(server.receive(len(up)), up)

    def test_slow_road(self) -> None:
        """Сеть берёт по нескольку байтов: запись уходит частями, а порядок и содержимое целы."""
        socket, server = self.pair()
        self.net.set_room(100)
        data = noise(50000)
        sending = self.aside(self.app.send, socket, data)
        while len(server.received) < len(data):
            self.net.set_room(random.randrange(1, 3000))
            time.sleep(0.001)
        self.assertEqual(sending.result(), len(data))
        self.assertEqual(server.receive(len(data)), data)

    def test_stuck_road(self) -> None:
        """Место кончилось: часть взята — сказать сколько; ничего не взято — срок вышел. Потом всё идёт дальше."""
        socket, server = self.pair()
        self.net.set_room(20000)
        data = noise(100000)
        taken = self.app.send(socket, data, 100)
        self.assertEqual(taken, 2 * 16383)                                              # две записи: первая ушла, вторая — наполовину
        self.assertEqual(self.app.ready([(socket, CAN_SEND)], 0), [0])
        self.refused("TIMEOUT", None, self.app.send, socket, b"more", 50)
        self.net.set_room(None)
        self.assertEqual(self.app.ready([(socket, CAN_SEND)], 5000), [CAN_SEND])
        self.assertEqual(self.app.send(socket, data[taken:]), len(data) - taken)
        self.assertEqual(server.receive(len(data)), data)

    def test_finish(self) -> None:
        """Сказать «я закончил» и дочитать ответ."""
        socket, server = self.pair()
        self.app.send(socket, b"question")
        self.app.do("FINISH", socket)
        self.assertEqual(server.receive(100), b"question")
        self.assertTrue(server.closed)
        self.assertTrue(self.net.last().finished)
        self.refused("IO", "NOT_CONNECTED", self.app.send, socket, b"more")
        self.net.reply_from(server, b"answer")
        self.net.goodbye(server)
        self.assertEqual(self.app.receive_all(socket), b"answer")

    def test_forbidden(self) -> None:
        """Человек не пускает программу в интернет: через tls она узнаёт то же, что и прямо от net, — и чего ей не хватило."""
        self.serve = lambda name, port: "FORBIDDEN"
        why = self.refused("IO", "FORBIDDEN", self.app.connect)
        self.assertEqual(why.ret[1], N["ACCESS_ALL"])

    def test_close_says_goodbye(self) -> None:
        """Закрыли сразу после отправки, а сеть занята: последнее всё равно доходит, и сервер видит честный конец."""
        socket, server = self.pair()
        self.net.set_room(10)
        self.assertEqual(self.app.send(socket, b"last words" * 100, 50), 1000)
        self.app.do("CLOSE", socket)
        self.refused("BAD_HANDLE", None, self.app.send, socket, b"x")
        self.assertFalse(server.cut)
        self.net.set_room(None)
        self.assertEqual(server.receive(2000), b"last words" * 100)
        server.wait(lambda: server.closed and server.cut)

    def test_close_while_stuck(self) -> None:
        socket, server = self.pair()
        self.net.set_room(10)
        self.app.send(socket, b"last words" * 100, 50)
        self.app.do("CLOSE", socket)
        for _ in range(12):
            advance(1000)
            time.sleep(0.01)
        server.wait(lambda: server.cut)                                                 # ждать вечно нельзя

    def test_peek(self) -> None:
        socket, server = self.pair()
        self.net.reply_from(server, b"abcdef")
        self.assertEqual(self.app.receive_some(socket, 4, flags=N["PEEK"]), b"abcd")
        self.assertEqual(self.app.receive_some(socket, 4), b"abcd")
        self.assertEqual(self.app.receive_some(socket), b"ef")
        self.refused("TIMEOUT", None, self.app.receive_some, socket, 10, 30)
        self.refused("TIMEOUT", None, self.app.receive_some, socket, 10, 0)

    def test_full(self) -> None:
        """Программа не читает — служба не копит без конца, а потом отдаёт всё."""
        socket, server = self.pair()
        data = noise(300000)
        self.net.reply_from(server, data)
        self.app.ready([(socket, CAN_RECEIVE)], 5000)
        time.sleep(0.1)
        self.assertGreater(len(self.net.last().inbox), 200000)
        self.assertEqual(self.app.receive_all(socket, len(data)), data)

    def test_ready_and_watch(self) -> None:
        port = self.app.port()
        socket = self.app.socket()
        self.app.do("WATCH", socket, CAN_RECEIVE | CAN_SEND, give=port)
        news = lambda: list(self.app.receive(port, 5000)[0].arg[:2])                    # noqa: E731
        self.refused("TIMEOUT", None, self.app.dial, socket, ms=0)
        self.assertEqual(news(), [socket, CAN_SEND])
        self.refused("EXISTS", None, self.app.dial, socket)
        server = self.servers[-1]
        self.assertEqual(self.app.ready([(socket, CAN_RECEIVE)], 0), [0])               # билеты сервера — это ещё не данные
        waiting = self.aside(self.app.ready, [(socket, CAN_RECEIVE)], FOREVER)
        self.net.reply_from(server, b"x")
        self.assertEqual(waiting.result(), [CAN_RECEIVE])
        self.assertEqual(news(), [socket, CAN_SEND | CAN_RECEIVE])
        self.app.receive_some(socket)
        self.net.fail(server, "RESET")
        self.assertEqual(news(), [socket, CAN_SEND | CAN_RECEIVE | FAILED])
        self.refused("IO", "RESET", self.app.receive_some, socket)
        self.refused("IO", "RESET", self.app.send, socket, b"x")
        self.assertEqual(self.app.ready([(99, CAN_SEND)], 0), [FAILED])

    def test_many_connections(self) -> None:
        sockets = [self.app.connect(name=f"n{i}.shop.org") for i in range(12)]
        servers = list(self.servers)
        for i, (socket, server) in enumerate(zip(sockets, servers)):
            self.app.send(socket, b"%d" % i)
            self.net.reply_from(server, b"answer %d" % i)
        for i, (socket, server) in reversed(list(enumerate(zip(sockets, servers)))):
            self.assertEqual((server.receive(len(str(i))), self.app.receive_some(socket)), (b"%d" % i, b"answer %d" % i))
        sockets += [self.app.socket() for _ in range(4)]
        self.refused("FULL", None, self.app.socket)                                     # шестнадцать — доля одной программы (fair.hpp)
        self.app.do("CLOSE", sockets[0])
        self.app.socket()
        other = self.make_app(name="other")
        self.assertEqual(len([other.socket() for _ in range(12)]), 12)
        self.refused("FULL", None, other.socket)

    def test_leaving_takes_place(self) -> None:
        """Закрытые, но ещё не попрощавшиеся соединения занимают место программы; нужно новое — самое старое из них обрывается."""
        sockets = [self.app.connect() for _ in range(16)]
        servers = list(self.servers)
        self.net.set_room(0)
        for socket in sockets:
            self.app.do("CLOSE", socket)
        self.assertFalse(any(server.cut for server in servers))
        for _ in range(3):
            self.app.socket()
        self.wait_for(lambda: [server.cut for server in servers] == [True] * 3 + [False] * 13)

    def test_two_apps(self) -> None:
        other = self.make_app(name="other")
        socket, server = self.pair()
        self.refused("BAD_HANDLE", None, other.send, socket, b"x")
        self.refused("BAD_HANDLE", None, other.receive_some, socket)
        self.assertEqual(other.ready([(socket, CAN_SEND)]), [FAILED])
        his = other.connect()
        self.assertNotEqual(his, socket)
        other.stop()                                                                    # программы не стало — её соединения закрыты
        self.servers[-1].wait(lambda: self.servers[-1].closed and self.servers[-1].cut)
        self.app.send(socket, b"still here")
        self.assertEqual(server.receive(10), b"still here")

    def test_bad_calls(self) -> None:
        self.refused("DENIED", None, self.make_app(rights="", name="poor").socket)
        self.refused("BAD_VALUE", None, self.app.do, "OPEN", N["UDP"])
        socket = self.app.socket()
        for name, port in (("", 443), (".", 443), ("a" * 256, 443), ("a b", 443), ("a\0b", 443), ("пример.рф", 443), ("shop.org", 0), ("shop.org", 65536)):
            self.refused("BAD_VALUE", None, self.app.dial, socket, name, port)
        for action in ("SEND", "RECEIVE", "FINISH", "INFO"):
            self.refused("IO", "NOT_CONNECTED", self.app.do, action, socket, 0, data=b"x" if action == "SEND" else b"", room=76)
        self.refused("NOT_FOUND", None, self.app.presented, socket)
        for name in ("BIND", "LISTEN", "ACCEPT", "SEND_TO", "RECEIVE_FROM", "FIND", "CONNECT"):
            self.refused("NO_OPERATION", None, self.app.do, name, socket)
        self.app.dial(socket, "SHOP.org.")                                              # большие буквы и точка в конце — то же имя
        self.assertEqual(self.net.names[-1], ("shop.org", 443))
        self.assertEqual(self.app.do("ADDRESS", socket, 1, room=20)[1][:4], bytes([10, 0, 0, 5]))
        self.app.do("SET", socket, N["KEEP_ALIVE"], 60)
        self.assertEqual(self.net.last().set, {N["NO_DELAY"]: 1, N["KEEP_ALIVE"]: 60})

    def test_memory_returns(self) -> None:
        def once() -> None:
            socket, server = self.pair()
            self.app.send(socket, b"x" * 1000)
            server.receive(1000)
            self.net.reply_from(server, b"y" * 1000)
            self.app.receive_all(socket, 1000)
            self.app.do("CLOSE", socket)
        for _ in range(4):
            once()
        before = self.module.memory()
        for _ in range(20):
            once()
        after = self.module.memory()
        self.assertLess(abs(after[0] - before[0]), 3000, (before, after))
        self.assertEqual(after[1], before[1])


class ResumeTest(TlsTest):
    def test_each_program_has_its_own(self) -> None:
        """Билет одной программы не достанется другой: сервер решил бы, что это она же."""
        socket, server = self.pair()
        self.net.reply_from(server, b"x")
        self.app.receive_some(socket)
        first, self.app = self.app, self.make_app(name="other")
        fresh, second = self.pair()
        self.assertEqual((self.app.info(fresh)["resumed"], second.tls.session_reused), (0, False))
        self.app = first
        again, third = self.pair()
        self.assertEqual((self.app.info(again)["resumed"], third.tls.session_reused), (1, True))

    def test_resumed(self) -> None:
        """Второе соединение с тем же сервером продолжает прежний разговор: без сертификатов."""
        for version in (V13, V12):
            self.versions = version
            socket, server = self.pair()
            self.assertEqual(self.app.info(socket)["resumed"], 0)
            self.net.reply_from(server, b"x")
            self.app.receive_some(socket)
            again, second = self.pair()
            self.assertEqual((self.app.info(again)["resumed"], second.tls.session_reused), (1, True), version)
            self.assertEqual(self.app.presented(again), self.app.presented(socket))
            self.app.send(again, b"hello")
            self.assertEqual(second.receive(5), b"hello")
            other, third = self.pair(port=444)                                          # другой порт — может быть и другой сервер
            self.assertEqual((self.app.info(other)["resumed"], third.tls.session_reused), (0, False))
            self.app.trust(certificates.pem("other-root"))                              # список доверия сменился — всё проверить заново
            fresh, fourth = self.pair()
            self.assertEqual((self.app.info(fresh)["resumed"], fourth.tls.session_reused), (0, False))
            self.contexts.clear()

    def test_forgotten_by_server(self) -> None:
        socket, server = self.pair()
        self.net.reply_from(server, b"x")
        self.app.receive_some(socket)
        self.contexts.clear()                                                           # сервер перезапустили: билеты он не узнает
        again, second = self.pair()
        self.assertEqual((self.app.info(again)["resumed"], second.tls.session_reused), (0, False))


    def test_server_changed(self) -> None:
        """Сервер обновили, и той версии TLS, что была в прошлый раз, он больше не знает: соединиться всё равно с первого раза."""
        for before, after, number in ((V12, V13, 0x304), (V13, V12, 0x303)):
            self.versions = before
            socket, server = self.pair()
            self.net.reply_from(server, b"x")
            self.app.receive_some(socket)
            self.versions, count = after, len(self.servers)
            again, second = self.pair()
            info = self.app.info(again)
            self.assertEqual((info["version"], info["resumed"], len(self.servers) - count), (number, 0, 2))
            self.app.send(again, b"hello")
            self.assertEqual(second.receive(5), b"hello")
            self.app.distrust(self.app.trust(certificates.pem("other-root"))["print"])  # забыть билеты перед вторым кругом


class RefusalTest(TlsTest):
    def bad(self, certificate: str, why: str, name: str = "shop.org") -> OsError:
        self.certificate = certificate
        socket = self.app.socket()
        error = self.refused("IO", why, self.app.dial, socket, name)
        self.refused("IO", why, self.app.send, socket, b"secret")                        # и дальше — тот же отказ
        self.refused("IO", why, self.app.receive_some, socket)
        self.assertEqual(self.servers[-1].received, b"")
        shown = ssl.PEM_cert_to_DER_cert(certificates.pem(certificate).decode())
        self.assertEqual(self.app.presented(socket), shown)
        self.app.do("CLOSE", socket)
        return error

    def test_certificates(self) -> None:
        for version in (V13, V12):
            self.versions = version
            self.bad("rsa", "NOT_TRUSTED")
            self.bad("own", "NOT_TRUSTED")
            self.bad("from-leaf", "NOT_TRUSTED")
            self.bad("expired", "EXPIRED")
            self.bad("early", "TOO_EARLY")
            self.bad("other-name", "OTHER_NAME")
            self.bad("good", "OTHER_NAME", "shop.org.evil.com")
            self.bad("good", "OTHER_NAME", "a.b.shop.org")
            self.bad("good", "OTHER_NAME", "10.0.0.6")
            self.bad("client-only", "BAD_CERTIFICATE")
            self.bad("weak", "BAD_CERTIFICATE")
            if version == V13:                                                          # в 1.3 сервер с SHA-1 сам отказывается говорить с нами
                continue
            self.bad("old-hash", "BAD_CERTIFICATE")

    def test_by_address(self) -> None:
        """Сервер названа адресом: адрес должен быть в сертификате, а в приветствии его быть не должно."""
        names = []
        self.context_changes = lambda context: setattr(context, "sni_callback", lambda tls, name, _: names.append(name))
        for name in ("10.0.0.5", "shop.org"):
            socket, server = self.pair(name=name)
            self.app.send(socket, b"hello")
            self.assertEqual(server.receive(5), b"hello")
        self.assertEqual(names, [None, "shop.org"])

    def test_server_refuses(self) -> None:
        self.context_changes = lambda context: setattr(context, "sni_callback", lambda *_: ssl.ALERT_DESCRIPTION_UNRECOGNIZED_NAME)
        error = self.refused("IO", "REFUSED", self.app.connect)
        self.assertEqual(error.ret[1], 112)

    def test_nothing_common(self) -> None:
        self.versions = ssl.TLSVersion.TLSv1_1
        self.refused("IO", "NO_COMMON", self.app.connect)
        self.versions, self.context_changes = V12, lambda context: context.set_ciphers("AES128-SHA")
        self.refused("IO", "NO_COMMON", self.app.connect)
        self.serve = lambda name, port: Plain(b"SSH-2.0-OpenSSH_9.6\r\n")
        self.refused("IO", "NO_COMMON", self.app.connect)
        self.serve = lambda name, port: Plain(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")
        self.refused("IO", "NO_COMMON", self.app.connect)

    def test_no_network(self) -> None:
        for why in ("NO_NAME", "NO_DNS", "REFUSED", "LOST"):
            self.serve = lambda name, port, why=why: why
            self.refused("IO", why, self.app.connect)

    def test_silent_server(self) -> None:
        self.serve = lambda name, port: Plain(b"")
        socket = self.app.socket()
        self.refused("TIMEOUT", None, self.app.dial, socket, ms=50)
        waiting = self.aside(lambda: self.app.dial(socket, ms=FOREVER))
        for _ in range(32):
            advance(1000)
            time.sleep(0.01)
        self.refused("IO", "LOST", waiting.result)

    def test_slow_dialing(self) -> None:
        slow = Server(self.context())
        slow.slow = True
        self.serve = lambda name, port: slow
        socket = self.app.socket()
        self.refused("TIMEOUT", None, self.app.dial, socket, ms=50)
        waiting = self.aside(self.app.dial, socket)
        time.sleep(0.05)
        self.net.connected(max(self.net.sockets))
        waiting.result()
        self.app.send(socket, b"hello")
        self.assertEqual(slow.receive(5), b"hello")

    def test_cut(self) -> None:
        """Обрыв без прощания — не конец данных."""
        for version in (V13, V12):
            self.versions = version
            socket, server = self.pair()
            self.net.reply_from(server, b"half of the")
            self.net.hang_up(server)
            self.assertEqual(self.app.receive_some(socket), b"half of the")
            self.refused("IO", "CUT", self.app.receive_some, socket)
        self.net.spoil = lambda data: b""
        for ended in (True, False):                                                     # и посреди знакомства
            socket = self.app.socket()
            self.refused("TIMEOUT", None, self.app.dial, socket, "new.shop.org", ms=0)
            server = self.servers[-1]
            self.net.hang_up(server) if ended else self.net.fail(server, "RESET")
            self.refused("IO", "CUT" if ended else "RESET", self.app.dial, socket, "new.shop.org")

    def test_spoiled(self) -> None:
        """Один испорченный бит — и данные до программы не доходят."""
        for version in (V13, V12):
            self.versions = version
            for at in (0, 3, 5, 100, -1):
                socket, server = self.pair()
                self.net.reply_from(server, b"before")
                self.assertEqual(self.app.receive_some(socket), b"before")

                def spoil(data: bytes) -> bytes:
                    data = bytearray(data)
                    data[at] ^= 1
                    return bytes(data)
                self.net.spoil = spoil
                self.net.reply_from(server, noise(1000))
                self.net.spoil = lambda data: data
                if at == 3:                                                             # длина стала другой: остальное — ещё не всё
                    self.net.hang_up(server)
                with self.assertRaises(OsError) as caught:
                    self.app.receive_some(socket)
                self.assertIn(caught.exception.ret[0], (T["E_SPOILED"], T["E_CUT"]), (version, at))

    def test_spoiled_handshake(self) -> None:
        """Портим по одному байту в разных местах знакомства: соединиться не должно ни разу, упасть — тоже."""
        self.versions = V12
        socket, server = self.pair()
        self.app.do("CLOSE", socket)
        rng = random.Random(7)
        for turn in range(60):
            self.versions = V12 if turn % 2 else V13
            place, state = rng.randrange(0, 1800), {"at": 0}

            def spoil(data: bytes) -> bytes:
                at = place - state["at"]
                state["at"] += len(data)
                if 0 <= at < len(data):
                    data = bytearray(data)
                    data[at] ^= rng.randrange(1, 256)
                    state["done"] = True
                return bytes(data)
            self.net.spoil = spoil
            socket = self.app.socket()
            try:
                self.app.dial(socket, name=f"n{turn}.shop.org", ms=300)
                connected = True
            except OsError as error:
                connected = False
                self.assertIn(error.status, (E["IO"], E["TIMEOUT"]))
            self.assertFalse(connected and state.get("done") and not self.harmless(self.servers[-1], place), (turn, place))
            self.app.do("CLOSE", socket)
        self.net.spoil = lambda data: data
        self.assertEqual(self.module.faults(), 0)
        self.app.connect()

    @staticmethod
    def harmless(server: Server, place: int) -> bool:
        """Билеты TLS 1.3 идут после знакомства: порча в них видна только при чтении."""
        return server.shaken

    def test_garbage(self) -> None:
        """Мусор вместо ответа сервера: служба цела."""
        rng = random.Random(3)
        for turn in range(150):
            kind = rng.choice((22, 22, 22, 21, 20, 23, 24))
            body = rng.randbytes(rng.choice((0, 1, 2, 5, 60, 1000)))
            if kind == 22 and rng.random() < 0.7:
                body = bytes([rng.choice((2, 4, 8, 11, 12, 13, 14, 15, 20))]) + len(body).to_bytes(3, "big") + body
            head = bytes([kind, 3, 3]) + (len(body) if rng.random() < 0.9 else rng.randrange(65536)).to_bytes(2, "big")
            self.serve = lambda name, port, answer=head + body: Plain(answer)
            socket = self.app.socket()
            with self.assertRaises(OsError):
                self.app.dial(socket, ms=20)
            self.app.do("CLOSE", socket)
        self.assertEqual(self.module.faults(), 0)

    def test_net_restarts(self) -> None:
        socket, server = self.pair()
        reading = self.aside(self.app.receive_some, socket)
        time.sleep(0.05)
        self.net.stop(restart=True)
        self.net = Net(lambda name, port: self.serve(name, port))
        self.refused("IO", "LOST", reading.result)
        self.refused("IO", "LOST", self.app.send, socket, b"x")
        socket, server = self.pair()
        self.app.send(socket, b"again")
        self.assertEqual(server.receive(5), b"again")


class Plain(Server):
    """Сервер, который TLS не знает: на первые же слова отвечает своим."""

    def __init__(self, answer: bytes) -> None:
        super().__init__(ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER))
        self.text = answer

    def step(self) -> None:
        if self.text:
            self.outgoing.write(self.text)
            self.text = b""


class TimeTest(TlsTest):
    now = 0

    def test_waits_for_time(self) -> None:
        """ОС только включилась и времени ещё не знает: подождать его, а не отказать сразу."""
        waiting = self.aside(self.app.connect)
        time.sleep(0.1)
        self.assertEqual(self.net.names, [])
        self.clock.set(certificates.NOW)
        self.app.send(waiting.result(), b"hello")
        self.assertEqual(self.servers[-1].receive(5), b"hello")

    def test_no_time(self) -> None:
        waiting = self.aside(self.app.connect)
        for _ in range(11):
            advance(1000)
            time.sleep(0.01)
        self.refused("IO", "NO_TIME", waiting.result)

    def test_time_changes(self) -> None:
        self.clock.set(certificates.NOW - 10 * 365 * 86400)
        self.certificate = "expired"
        self.refused("IO", "TOO_EARLY", self.app.connect)
        self.clock.set(1590000000)                                                      # май 2020 года: тогда он был годен
        time.sleep(0.05)
        self.app.connect(name="a.shop.org")
        self.clock.set(certificates.NOW)
        time.sleep(0.05)
        self.refused("IO", "EXPIRED", self.app.connect)


class TrustTest(TlsTest):
    trusted = ()

    def test_builtin(self) -> None:
        roots = self.app.list()
        self.assertEqual(len(roots), 142)
        self.assertEqual([r for r in roots if not (r["flags"] == T["CENTER"] and r["name"] and r["until"] > r["from"] and not r["host"])], [])
        self.assertIn("ISRG Root X1", [r["name"] for r in roots])
        found = next(r for r in roots if r["name"] == "ISRG Root X1")
        self.assertEqual((found["print"].hex(), found["from"], found["until"]), ("96bcec06264976f37460779acf28c5a7cfe8a3c0aae11a8ffcee05c0bddf08c6", 1433415878, 2064567878))
        self.app.distrust(found["print"])
        self.app.distrust(found["print"])
        self.assertEqual([r["name"] for r in self.app.list() if r["flags"] & T["OFF"]], ["ISRG Root X1"])
        self.module.stop(restart=True)                                                  # перемена пережила перезапуск
        self.module = host.Module("tls")
        self.app = self.make_app(name="after")
        self.assertEqual([r["name"] for r in self.app.list() if r["flags"] & T["OFF"]], ["ISRG Root X1"])
        untouched = lambda: not [r for r in self.app.list() if r["flags"] & (T["OFF"] | T["OWN"])]  # noqa: E731
        self.app.trust(self.root_der("ISRG Root X1"))                                   # поверить ему снова — то же, что вернуть
        self.assertTrue(untouched())
        for back in (found["print"], b""):
            self.app.distrust(found["print"])
            self.app.do("RESTORE", data=back)
            self.assertTrue(untouched())
        self.refused("NOT_FOUND", None, self.app.do, "RESTORE", data=bytes(32))
        self.refused("BAD_VALUE", None, self.app.do, "RESTORE", data=bytes(5))
        self.refused("NOT_FOUND", None, self.app.distrust, bytes(32))
        self.refused("BAD_VALUE", None, self.app.distrust, bytes(31))

    @staticmethod
    def root_der(name: str) -> bytes:
        import base64
        import re
        text = (host.OS_ROOT / "third_party/mozilla/roots.pem").read_text(encoding="utf-8")
        ders = [base64.b64decode(b) for b in re.findall(r"-----BEGIN CERTIFICATE-----(.+?)-----END CERTIFICATE-----", text, re.S)]
        return next(d for d in ders if name.encode() in d)

    def test_own_center(self) -> None:
        self.refused("IO", "NOT_TRUSTED", self.app.connect)
        pem = certificates.pem("root")
        looked = self.app.look(pem)
        self.assertEqual((looked["name"], looked["issuer"], looked["flags"], looked["from"]), ("Test Root", "Test Root", T["CENTER"], 1577836800))
        self.refused("IO", "NOT_TRUSTED", self.app.connect)                             # посмотреть — ещё не поверить
        added = self.app.trust(pem)
        self.assertEqual((added["print"], added["flags"]), (looked["print"], T["CENTER"] | T["OWN"]))
        self.app.trust(ssl.PEM_cert_to_DER_cert(pem.decode()))                          # он же, но в DER: второй раз не добавляется
        self.assertEqual(self.app.list()[0], added)
        self.assertEqual(len(self.app.list()), 143)
        self.app.connect()
        self.module.stop(restart=True)
        self.module = host.Module("tls")
        self.app = self.make_app(name="after")
        self.app.connect()
        self.app.distrust(added["print"])
        self.refused("IO", "NOT_TRUSTED", self.app.connect)
        self.assertEqual(len(self.app.list()), 142)

    def test_list_is_not_read(self) -> None:
        """Диск на миг отказал: сертификаты человека не пропали, и новый не ляжет поверх них."""
        added = self.app.trust(certificates.pem("root"))
        self.module.stop(restart=True)
        self.files.broken.add("/sys/trust.dat")
        self.module = host.Module("tls")
        self.app = self.make_app(name="after")
        self.refused("IO", None, self.app.trust, certificates.pem("other-root"))
        self.refused("IO", None, self.app.do, "LIST", 0, room=500)
        self.files.broken.clear()
        self.assertEqual(self.app.list()[0], added)
        self.app.trust(certificates.pem("other-root"))
        self.assertEqual(len(self.app.list()), 144)
        self.app.connect()

    def test_one_server(self) -> None:
        """Самодельный сертификат роутера: верим ему, но только у этого сервера."""
        for certificate in ("own", "own-expired", "other-name", "rsa"):
            self.certificate = certificate
            pem = certificates.pem(certificate)
            self.refused("BAD_VALUE", None, self.app.trust, pem)                        # центром он быть не может
            for name in ("192.168.1.1", "router.home"):
                self.refused("IO", "NOT_TRUSTED", self.app.connect, name=name)
            added = self.app.trust(pem, "Router.home.")
            self.assertEqual(added["host"], "router.home")
            socket, server = self.pair(name="router.home")
            self.app.send(socket, b"hello")
            self.assertEqual(server.receive(5), b"hello")
            self.refused("IO", "NOT_TRUSTED", self.app.connect, name="other.home")
            self.app.trust(pem, "192.168.1.1")
            self.app.connect(name="192.168.1.1")
            self.app.distrust(added["print"], "router.home")
            self.refused("IO", "NOT_TRUSTED", self.app.connect, name="router.home")
            self.refused("NOT_FOUND", None, self.app.distrust, added["print"], "router.home")
            self.app.distrust(added["print"], "192.168.1.1")
            self.app.stop()                                                             # её соединения закроются
            self.app = self.make_app()
        self.app.trust(certificates.pem("own"), "router.home")
        self.certificate = "own-expired"                                                # сервер показал другой: подмена
        self.refused("IO", "NOT_TRUSTED", self.app.connect, name="router.home")

    def test_one_server_without_time(self) -> None:
        self.app.trust(certificates.pem("own"), "router.home")
        self.clock.set(0)
        self.certificate = "own"
        self.app.connect(name="router.home")

    def test_names_are_safe(self) -> None:
        self.assertEqual(self.app.look(certificates.pem("own-expired"))["name"], "?[31mred")
        self.assertEqual(self.app.look(certificates.pem("own"))["name"], "Мой роутер")

    def test_bad_certificates(self) -> None:
        good = certificates.pem("root")
        for data, status in ((b"", "BAD_VALUE"), (b"hello", "BAD_VALUE"), (good[:-200], "BAD_VALUE"), (good + certificates.pem("other-root"), "BAD_VALUE"), (b"x" * 40000, "TOO_BIG"),
                             (ssl.PEM_cert_to_DER_cert(good.decode())[:-1], "BAD_VALUE")):
            self.refused(status, None, self.app.look, data)
            self.refused(status, None, self.app.trust, data)
        self.refused("BAD_VALUE", None, self.app.do, "TRUST", data=b"no zero", room=500)
        self.app.look(b"Bag Attributes\n  friendlyName: root\n" + good)                 # описание перед сертификатом — обычное дело
        self.app.look(good.replace(b"\n", b"\r\n"))
        poor = self.make_app(rights="net", name="poor")
        self.assertEqual(len(poor.list()), 142)
        poor.look(good)
        self.refused("DENIED", None, poor.trust, good)
        self.refused("DENIED", None, poor.distrust, bytes(32))

    def test_disk_refuses(self) -> None:
        """Записать не вышло — ничего не изменилось и в памяти."""
        self.app.trust(certificates.pem("root"))
        before = self.app.list()
        self.files.fail = True
        self.refused("NO_SPACE", None, self.app.trust, certificates.pem("other-root"))
        self.refused("NO_SPACE", None, self.app.distrust, before[0]["print"])
        self.refused("NO_SPACE", None, self.app.distrust, before[5]["print"])
        self.assertEqual(self.app.list(), before)
        self.files.fail = False
        self.app.trust(certificates.pem("other-root"))

    def test_spoiled_file(self) -> None:
        self.app.trust(certificates.pem("root"))
        self.app.trust(certificates.pem("own"), "router.home")
        whole = self.files.files["/sys/trust.dat"]
        for spoiled in (whole[:-1], whole[:9], whole[:30], b"", b"TRUST2\0\0" + whole[8:], whole[:8] + b"\xff" * 12 + whole[20:]):
            self.files.files["/sys/trust.dat"] = spoiled
            self.module.stop(restart=True)
            host.journal()
            self.module = host.Module("tls")
            app = self.make_app(name="after")
            self.assertGreaterEqual(len(app.list()), 142)
            self.assertTrue(any("is damaged" in line for line in host.journal()))
            self.assertEqual(self.module.faults(), 0)

    def test_many(self) -> None:
        for i in range(64):
            self.app.trust(certificates.pem("own"), f"r{i}.home")
        self.refused("FULL", None, self.app.trust, certificates.pem("own"), "r64.home")
        self.app.distrust(self.app.list()[10]["print"], "r10.home")
        self.app.trust(certificates.pem("own"), "r64.home")
        self.assertEqual({c["host"] for c in self.app.list() if c["flags"] & T["OWN"]}, {f"r{i}.home" for i in range(65)} - {"r10.home"})


class HardwareTest(TlsTest):
    """Тяжёлое считает драйвер crypto."""
    trusted, hardware = ("root", "other-root"), ""

    def exchange(self, certificate: str, version, suite: str, changes=lambda context: None) -> None:
        self.contexts.clear()
        self.certificate, self.versions, self.context_changes = certificate, version, changes
        socket, server = self.pair()
        self.assertEqual(server.tls.cipher()[0], suite)
        data = noise(20000)
        self.app.send(socket, data)
        self.assertEqual(server.receive(len(data)), data)
        self.net.reply_from(server, data[::-1])
        self.assertEqual(self.app.receive_all(socket, len(data)), data[::-1])

    def test_everything_goes_to_the_chip(self) -> None:
        for certificate, version, suite, wanted in (("good", V13, "TLS_AES_256_GCM_SHA384", ("POINT", "INVERSE", "SEAL", "OPEN")),
                                                    ("good", V12, "ECDHE-ECDSA-AES128-GCM-SHA256", ("POINT", "INVERSE", "SEAL", "OPEN")),
                                                    ("rsa", V12, "ECDHE-RSA-AES256-GCM-SHA384", ("POINT", "POWER", "SEAL", "OPEN"))):
            with self.subTest(suite):
                self.crypto.calls.clear()
                self.exchange(certificate, version, suite, lambda context, suite=suite: version == V12 and context.set_ciphers(suite))
                for name in wanted:
                    self.assertGreater(self.crypto.count(name), 0, name)

    def test_aes_is_first(self) -> None:
        """Драйвер есть — сервер, который уступает выбор нам, возьмёт AES."""
        def polite(context: ssl.SSLContext) -> None:
            context.options &= ~ssl.OP_CIPHER_SERVER_PREFERENCE
        self.exchange("good", V13, "TLS_AES_128_GCM_SHA256", polite)

    def test_other_curves(self) -> None:
        """P-384 микросхема тоже умеет, P-521 — нет. X25519 предлагаем со второй попытки: сервер, знающий только её, сначала откажет."""
        for curve, calls in (("secp384r1", 1), ("secp521r1", 1), ("X25519", 2)):
            for version in (V13, V12):
                with self.subTest(curve, version=version):
                    self.contexts.clear()
                    self.certificate, self.versions, self.context_changes = "rsa", version, lambda context, curve=curve: context.set_ecdh_curve(curve)
                    before = len(self.servers)
                    socket, server = self.pair(name=f"{curve.lower()}-{version}.shop.org")   # с новым именем нет и прежних билетов
                    self.app.send(socket, b"hello")
                    self.assertEqual(server.receive(5), b"hello")
                    self.assertEqual(len(self.servers) - before, calls)


class HardwareRefusalTest(RefusalTest):
    """Те же отказы и та же порча, когда считает драйвер: только то, где важны записи и ключи."""
    hardware = ""

    def test_nothing_common(self) -> None:
        super().test_nothing_common()                                                   # к каждому серверу — не больше двух попыток
        self.assertLessEqual(len(self.servers), 4)

    def test_spoiled(self) -> None:
        super().test_spoiled()

    def test_spoiled_handshake(self) -> None:
        super().test_spoiled_handshake()

    def test_certificates(self) -> None:
        super().test_certificates()


class SickHardwareTest(HardwareTest):
    """Драйвер отказывает: всё досчитает программа, и никто ничего не заметит."""
    hardware = "refuse"

    def test_still_works(self) -> None:
        self.exchange("good", V13, "TLS_AES_256_GCM_SHA384")
        self.exchange("rsa", V12, "ECDHE-RSA-AES256-GCM-SHA384", lambda context: context.set_ciphers("ECDHE-RSA-AES256-GCM-SHA384"))
        self.assertGreater(len(self.crypto.calls), 10)


class LyingHardwareTest(SickHardwareTest):
    """Микросхема ошибается в счёте: точка не на кривой, обратное — не обратное. Служба это видит и считает сама."""
    hardware = "lie"

    def test_still_works(self) -> None:
        super().test_still_works()

