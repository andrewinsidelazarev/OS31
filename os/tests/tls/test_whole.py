"""Служба tls над настоящей службой net: рукопожатие, большие передачи и плохой провод — всё вместе, как на плате."""
import importlib.util
import random
import sys
import threading
import time
import unittest

from bench import HERE, N, App, OsError, Server, TlsTest, certificates, host

sys.path.insert(0, str(HERE.parent / "net"))
spec = importlib.util.spec_from_file_location("net_bench", HERE.parent / "net" / "bench.py")
net_bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(net_bench)
from fakes import Files, Settings                                                       # noqa: E402
from world import World                                                                 # noqa: E402


class Wire(threading.Thread):
    """Соединение TCP мира, а на его конце — сервер TLS."""

    def __init__(self, peer, context) -> None:
        super().__init__(daemon=True)
        self.peer, self.server = peer, Server(context)
        self.start()

    def flush(self) -> None:
        with self.server.changed:
            if self.server.outgoing.pending:
                self.peer.send(self.server.outgoing.read())

    def say(self, data: bytes) -> None:
        self.server.wait(lambda: self.server.shaken)                                     # клиент уже соединился, а его последний пакет ещё в пути
        with self.server.changed:
            for at in range(0, len(data), 16384):
                self.server.tls.write(data[at:at + 16384])
            self.flush()

    def run(self) -> None:
        try:
            while data := self.peer.receive(1, 60):
                self.server.feed(data + self.peer.receive(len(self.peer.inbox)))
                self.flush()
        except TimeoutError:
            pass
        with self.server.changed:
            self.server.cut = True
            self.server.changed.notify_all()


class WholeTest(unittest.TestCase):
    modules = ("net", "clock", "nettime", "tls")

    def setUp(self) -> None:
        self.settings, self.files, self.link = Settings(), Files(), net_bench.Link()
        self.world = World(self.link.deliver)
        self.world.names.update({"shop.org": "10.0.0.5", "pool.ntp.org": "10.0.0.5"})
        self.world.time = lambda: certificates.NOW + 0.5
        self.world.listen(443)
        self.link.world = self.world
        self.running = [host.Module(name) for name in self.modules]
        self.app = App()
        self.app.trust(certificates.pem("root"))
        self.certificate, self.versions, self.context_changes, self.contexts = "good", None, lambda context: None, {}
        self.context = TlsTest.context.__get__(self)

    def tearDown(self) -> None:
        journal = host.journal()
        print(*journal, sep="\n")
        for part in [self.app, *reversed(self.running), self.world, self.link, self.files, self.settings]:
            part.stop()

    def pair(self) -> tuple[int, Wire]:
        """Соединиться сразу после включения: ни адреса, ни времени у ОС ещё нет."""
        socket, out = self.app.socket(), []
        accepting = threading.Thread(target=lambda: out.append(Wire(self.world.accept(443), self.context())))
        accepting.start()
        self.app.dial(socket, ms=40000)
        accepting.join()
        return socket, out[0]

    def talk(self, size: int) -> None:
        socket, wire = self.pair()
        up, down = random.Random(1).randbytes(size), random.Random(2).randbytes(size)
        wire.say(down)
        sending = threading.Thread(target=lambda: self.assertEqual(self.app.send(socket, up, 60000), size))
        sending.start()
        self.assertEqual(self.app.receive_all(socket, size), down)
        self.assertEqual(wire.server.receive(size), up)
        sending.join()
        self.app.send(socket, b"goodbye")
        self.app.do("CLOSE", socket)
        self.assertEqual(wire.server.receive(100), b"goodbye")
        wire.server.wait(lambda: wire.server.closed and wire.server.cut)

    def test_good_wire(self) -> None:
        self.talk(1000000)

    def test_bad_wire(self) -> None:
        self.world.loss, self.world.copies, self.world.shuffle = 0.02, 0.02, 0.02
        self.talk(150000)

    def test_server_vanishes(self) -> None:
        socket, wire = self.pair()
        wire.say(b"half")
        self.assertEqual(self.app.receive_some(socket), b"half")
        wire.peer.abort()
        with self.assertRaises(OsError) as caught:
            self.app.receive_some(socket)
        self.assertEqual(caught.exception.ret[0], N["E_RESET"])

    def test_net_falls(self) -> None:
        """Служба net упала и поднялась: старые соединения потеряны, новые работают."""
        socket, _ = self.pair()
        self.running[0].stop(restart=True)
        self.running[0] = host.Module("net")
        with self.assertRaises(OsError) as caught:
            self.app.receive_some(socket)
        self.assertEqual(caught.exception.ret[0], N["E_LOST"])
        time.sleep(0.1)
        socket, wire = self.pair()
        self.app.send(socket, b"again")
        self.assertEqual(wire.server.receive(5), b"again")
