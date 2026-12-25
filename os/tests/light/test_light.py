"""Светодиод: служба light и те, кто сообщает ей о делах."""
import sys
import threading
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "net")]

import host                                                                             # noqa: E402
from fakes import Settings                                                              # noqa: E402
from host import ABI, Client, Disk, Module, Service, advance                            # noqa: E402

WHITE, GREEN, RED, BLUE = 0x1A1A1A, 0x001A00, 0x1A0000, 0x00001A                        # 10 % яркости
RECEIVED, SENT, WRITTEN = ABI["LIGHT_RECEIVED"], ABI["LIGHT_SENT"], ABI["LIGHT_WRITTEN"]
RUNNING, WAITING = ABI["OS_MODULE_RUNNING"], ABI["OS_MODULE_WAITING"]


class Led(Service):
    def __init__(self) -> None:
        self.colors, self.changed = [], threading.Condition()
        super().__init__("led", "led", self.answer)

    def answer(self, request, data):
        with self.changed:
            self.colors.append(request.arg[0])
            self.changed.notify_all()
        return 0, (), b""

    def wait(self, count: int) -> list:
        with self.changed:
            if not self.changed.wait_for(lambda: len(self.colors) >= count, 20):
                raise TimeoutError(f"цвета: {[hex(c) for c in self.colors]}")
            return self.colors[:]


class LightTest(unittest.TestCase):
    def setUp(self) -> None:
        host.set_modules(net=(RUNNING, 1))
        self.settings, self.led = Settings(), Led()
        self.parts = [self.settings, self.led]

    def start(self) -> None:
        self.light = Module("light")
        self.app = Client("app", host.SERVICE)
        self.handle = self.app.open("light")
        self.parts += [self.light, self.app]

    def tearDown(self) -> None:
        for part in reversed(self.parts):
            part.stop()
        self.assertEqual(self.light.faults(), 0)
        host.set_modules()

    def tell(self, what: int) -> None:
        self.assertEqual(self.app.post(self.handle, what), 0)

    def test_white_when_ready(self) -> None:
        host.set_modules(net=(WAITING, 0))
        self.start()
        time.sleep(0.4)
        self.assertEqual(self.led.colors, [])                                           # ОС ещё запускается
        host.set_modules(net=(RUNNING, 1))
        self.assertEqual(self.led.wait(1), [WHITE])

    def test_module_that_never_starts(self) -> None:
        host.set_modules(net=(WAITING, 0))
        self.start()
        advance(9000)
        self.assertEqual(self.led.wait(1), [WHITE])

    def test_each_work_and_back(self) -> None:
        self.start()
        self.led.wait(1)
        for what, color in ((RECEIVED, GREEN), (SENT, RED), (WRITTEN, BLUE)):
            seen = len(self.led.colors)
            self.tell(what)
            self.assertEqual(self.led.wait(seen + 2)[seen:], [color, WHITE])

    def test_long_work_does_not_blink(self) -> None:
        self.start()
        self.led.wait(1)
        for _ in range(20):
            self.tell(RECEIVED)
            time.sleep(0.03)
        self.assertEqual(self.led.colors, [WHITE, GREEN])
        self.assertEqual(self.led.wait(3)[2:], [WHITE])

    def test_two_works_take_turns(self) -> None:
        self.start()
        self.led.wait(1)
        for _ in range(25):
            self.tell(RECEIVED)
            self.tell(WRITTEN)
            time.sleep(0.03)
        colors = self.led.colors[1:]
        self.assertGreaterEqual(len(colors), 5)
        self.assertEqual(colors, ([GREEN, BLUE] * 20)[:len(colors)])

    def test_brightness(self) -> None:
        self.settings.put("light.brightness", "100")
        self.start()
        self.assertEqual(self.led.wait(1), [0xFFFFFF])
        for count, (text, color) in enumerate((("50", 0x808080), ("0", 0), ("1", 0x030303), ("500", 0xFFFFFF), ("-5", 0)), 2):
            self.settings.put("light.brightness", text)
            self.assertEqual(self.led.wait(count)[-1], color, text)
        self.settings.put("light.brightness", None)
        self.assertEqual(self.led.wait(7)[-1], WHITE)

    def test_strange_events(self) -> None:
        self.start()
        self.led.wait(1)
        for code in (0, 4, 1000):
            self.app.post(self.handle, code)
        with self.assertRaises(host.OsError):
            self.app.call(self.handle, RECEIVED)
        time.sleep(0.3)
        self.assertEqual(self.led.colors, [WHITE])


class Reports(Client):
    """Служба light, которая только записывает, что ей сообщили."""

    def __init__(self) -> None:
        super().__init__("light", host.SERVICE)
        host.host().host_declare(b"light")
        self.port_number, self.told, self.running = self.serve("light"), [], True
        self.thread = threading.Thread(target=self.listen, daemon=True)
        self.thread.start()

    def listen(self) -> None:
        while self.running:
            got = self.receive(timeout=50)
            if got and got[0].code != host.DISCONNECT:
                self.told.append(got[0].code)

    def stop(self, restart: bool = False) -> None:
        self.running = False
        self.thread.join()
        super().stop(restart)

    def wait(self, what: int) -> None:
        end = time.time() + 10
        while what not in self.told:
            if time.time() > end:
                raise TimeoutError(f"сообщили: {self.told}")
            time.sleep(0.01)


class ReportTest(unittest.TestCase):
    """Кто и о чём сообщает."""

    def test_files(self) -> None:
        reports, disk = Reports(), Disk(256, 4096, flags=ABI["BLOCK_FLAG_ERASE"])
        disk.load(b"\xFF" * (256 * 4096))
        flash = Client("flash", host.SERVICE)
        disk.port(flash, "block.system")
        files, app = Module("files"), Client("app", host.PROGRAM, "files system.write")
        handle = app.open("files")
        how = ABI["FILES_FOR_READ"] | ABI["FILES_FOR_WRITE"] | ABI["FILES_CREATE"]
        number = app.call(handle, ABI["FILES_OPEN"], how, data=b"/sys/a")[0][0]
        app.call(handle, ABI["FILES_WRITE"], number, 0, 0, data=b"x" * 5000)
        app.call(handle, ABI["FILES_SYNC"], number)
        reports.wait(WRITTEN)
        advance(1000)
        time.sleep(0.2)
        reports.told.clear()
        app.call(handle, ABI["FILES_READ"], number, 0, 0, room=5000)
        time.sleep(0.2)
        self.assertEqual(reports.told, [])                                              # чтение — не запись
        for part in (app, files, flash, reports):
            part.stop()

    def test_net(self) -> None:
        from bench import NetTest                                                       # из tests/net
        case = NetTest()
        reports = Reports()
        case.setUp()
        try:
            app = case.app
            door = app.listen(7000)
            to = app.connect("127.0.0.1", 7000)
            time.sleep(0.2)
            self.assertEqual(reports.told, [])                                          # соединиться — ещё не данные
            inside, _ = app.accept(door)
            app.send(to, b"hello")
            reports.wait(SENT)
            self.assertEqual(app.receive_some(inside), b"hello")
            reports.wait(RECEIVED)
            reports.told.clear()
            udp = app.socket(ABI["NET_UDP"])
            app.do("BIND", udp, 7001)
            advance(100)
            app.send_to(udp, "127.0.0.1", 7001, b"again")
            reports.wait(SENT)
            app.receive_from(udp)
            reports.wait(RECEIVED)
        finally:
            case.tearDown()
            reports.stop()
