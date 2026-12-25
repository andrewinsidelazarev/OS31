"""Дорога через прокси-сервер: служба net против модели сети, в которой прокси — ещё один собеседник."""
import base64

from bench import E, N, NetTest, OsError

PROXY = "10.9.0.44"                                                                     # не в нашей сети: туда — через роутер


class ProxyTest(NetTest):
    def use(self, **settings) -> None:
        for key, value in ({"on": "yes", "address": f"{PROXY}:3128"} | settings).items():
            self.settings.put(f"net.proxy.{key}", value)
        self.settle()

    def settle(self) -> None:
        self.app.info()                                                                 # служба ответила — значит, и настройки уже прочла

    def begin(self, host: str = "shop.org", port: int = 443, at: int = 3128):
        """Программа просит соединить, а мы — прокси, к которому за этим пришли."""
        self.world.listen(at)
        number = self.app.socket()
        self.refused("TIMEOUT", None, self.app.do, "CONNECT_TO", number, 0, port, data=host.encode())
        return number, self.world.accept(at)

    def ready(self, number: int) -> None:
        try:
            self.app.do("CONNECT_TO", number, 5000, 443, data=b"shop.org")
        except OsError as error:                                                        # соединилось раньше, чем мы спросили
            self.assertEqual(error.status, E["EXISTS"])

    def talk(self, number: int, peer) -> None:
        self.app.send(number, b"hello")
        self.assertEqual(peer.receive(5), b"hello")
        peer.send(b"world")
        self.assertEqual(self.app.receive_all(number, 5), b"world")

    def test_http(self) -> None:
        self.use()
        number, peer = self.begin()
        ask = b"CONNECT shop.org:443 HTTP/1.1\r\nHost: shop.org:443\r\n\r\n"
        self.assertEqual(peer.receive(len(ask)), ask)
        peer.send(b"HTTP/1.1 200 Connection established\r\nVia: 1.1 home\r\n")
        self.refused("TIMEOUT", None, self.app.do, "CONNECT_TO", number, 100, 443, data=b"shop.org")  # ответ ещё не весь
        peer.send(b"\r\nbanner")                                                        # за ответом прокси — сразу слова сервера
        self.ready(number)
        self.assertEqual(self.app.receive_all(number, 6), b"banner")
        self.talk(number, peer)

    def test_http_password(self) -> None:
        self.use(user="ann", password="s e:cret")
        number, peer = self.begin()
        word = base64.b64encode(b"ann:s e:cret")
        ask = b"CONNECT shop.org:443 HTTP/1.1\r\nHost: shop.org:443\r\nProxy-Authorization: Basic " + word + b"\r\n\r\n"
        self.assertEqual(peer.receive(len(ask)), ask)
        for byte in b"HTTP/1.0 200 OK\n\n":                                             # и по байту, и без \r
            peer.send(bytes([byte]))
        self.ready(number)
        self.talk(number, peer)

    def test_http_refuses(self) -> None:
        self.use()
        for answer, why in ((b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 4\r\n\r\nnope", 407), (b"HTTP/1.1 403 No\r\n\r\n", 403),
                            (b"SSH-2.0-OpenSSH\r\n\r\n", 502), (b"\r\n\r\n", 502)):
            number, peer = self.begin()
            peer.send(answer)
            error = self.refused("IO", "PROXY", self.app.do, "CONNECT_TO", number, 5000, 443, data=b"shop.org")
            self.assertEqual(error.ret[1], why, answer)
            self.app.do("CLOSE", number)

    def test_silent_proxy(self) -> None:
        self.use()
        number, peer = self.begin()
        peer.close()                                                                    # положил трубку, не ответив
        self.assertEqual(self.refused("IO", "PROXY", self.app.do, "CONNECT_TO", number, 5000, 443, data=b"shop.org").ret[1], 0)
        self.use(address=f"{PROXY}:3129")                                               # а здесь никто не слушает
        self.refused("IO", "PROXY", self.app.do, "CONNECT_TO", self.app.socket(), 5000, 443, data=b"shop.org")
        self.use(address="no-such.org:3129")
        self.refused("IO", "PROXY", self.app.do, "CONNECT_TO", self.app.socket(), 5000, 443, data=b"shop.org")

    def test_socks(self) -> None:
        self.use(kind="socks", address=PROXY)
        number, peer = self.begin(at=1080)
        self.assertEqual(peer.receive(3), b"\5\1\0")
        peer.send(b"\5\0")
        self.assertEqual(peer.receive(15), b"\5\1\0\3\x08shop.org\x01\xbb")
        peer.send(b"\5\0\0\1\1\2\3\4\5\6banner")
        self.ready(number)
        self.assertEqual(self.app.receive_all(number, 6), b"banner")
        self.talk(number, peer)
        self.app.do("CLOSE", number)
        number, peer = self.begin("8.8.8.8", 53, at=1080)                               # адрес вместо имени; в ответе — тоже имя
        peer.receive(3)
        peer.send(b"\5\0")
        self.assertEqual(peer.receive(10), b"\5\1\0\1\x08\x08\x08\x08\0\x35")
        peer.send(b"\5\0\0\3\x03abc\5\6")
        self.ready(number)
        self.talk(number, peer)

    def test_socks_password(self) -> None:
        self.use(kind="socks", address=PROXY, user="ann", password="secret")
        for good in (True, False):
            number, peer = self.begin(at=1080)
            self.assertEqual(peer.receive(4), b"\5\2\0\2")
            peer.send(b"\5\2")
            self.assertEqual(peer.receive(12), b"\1\3ann\6secret")
            peer.send(b"\1\0" if good else b"\1\1")
            if good:
                peer.receive(15)
                peer.send(b"\5\0\0\1" + bytes(6))
                self.ready(number)
                self.talk(number, peer)
            else:
                self.assertEqual(self.refused("IO", "PROXY", self.app.do, "CONNECT_TO", number, 5000, 443, data=b"shop.org").ret[1], 407)

    def test_socks_refuses(self) -> None:
        self.use(kind="socks", address=PROXY)
        for answers, why in (((b"\5\xff",), 407), ((b"\4\0",), 502), ((b"\5\0", b"\5\2\0\1"), 403), ((b"\5\0", b"\5\5\0\1"), 504)):
            number, peer = self.begin(at=1080)
            for answer in answers:
                peer.receive(3)
                peer.send(answer)
            self.assertEqual(self.refused("IO", "PROXY", self.app.do, "CONNECT_TO", number, 5000, 443, data=b"shop.org").ret[1], why)

    def test_directly(self) -> None:
        """Своя сеть, перечисленное человеком и выключенный прокси — без посредника."""
        self.use(**{"except": "shop.org, *.lan  10.7.*"})
        self.world.names |= {"nas": "10.0.0.5", "printer.local": "10.0.0.5", "www.shop.org": "10.0.0.5", "shop.org": "10.0.0.5", "a.b.lan": "10.0.0.5"}
        self.world.listen(80)
        for host in ("nas", "printer.local", "www.shop.org", "SHOP.org", "a.b.lan", "10.0.0.5", "10.7.1.2"):
            with self.subTest(host):
                number = self.app.socket()
                self.app.do("CONNECT_TO", number, 5000, 80, data=host.encode())
                self.world.accept(80)
        self.world.names["myshop.org"] = "10.0.0.5"                                     # похоже, да не то
        self.begin("myshop.org", 80)
        self.settings.put("net.proxy.on", "no")
        self.settle()
        self.app.do("CONNECT_TO", self.app.socket(), 5000, 80, data=b"myshop.org")
