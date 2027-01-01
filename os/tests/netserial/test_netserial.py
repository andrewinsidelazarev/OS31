"""Консоль и журнал по домашней сети: настоящие службы netserial, console и update, а на другом конце — tools/netline.py."""
import socket
import struct
import sys
import threading
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "update"), str(HERE.parents[1] / "tools")]

import host                                                                             # noqa: E402
import netline                                                                          # noqa: E402
from bench import Slots, Volumes, Web                                                   # noqa: E402
from fakes import Serial, Settings                                                      # noqa: E402
from host import ABI, Client, Module, OsError, Service, advance                         # noqa: E402
from winnet import Net                                                                  # noqa: E402

PROMPT, CODE, PORT = "os31> ", "ABCDEFGHJKLMNPQR", ABI["SERIAL_NET_PORT"]
E = {name[5:]: value for name, value in ABI.items() if name.startswith("OS_E_")}


class Journal(Service):
    """Драйвер journal: последние ROOM байтов."""
    ROOM = 20000

    def __init__(self) -> None:
        self.text, self.run = b"", 7
        super().__init__("journal", "journal", self.answer)

    def add(self, line: str) -> None:
        self.text += line.encode() + b"\n"

    def answer(self, request, data):
        at, end = request.arg[0], len(self.text)
        ready = min(end, self.ROOM)
        if (end - at) & 0xFFFFFFFF > ready:
            at = end - ready
        part = self.text[at:at + request.out_size]
        return 0, (at + len(part), self.run, end), part


class Screen:
    """Экран компьютера: читает линию, пока она жива."""

    def __init__(self, line: netline.NetLine) -> None:
        self.line, self.text, self.over = line, "", None
        line.open()
        self.thread = threading.Thread(target=self.run, daemon=True)
        self.thread.start()

    def run(self) -> None:
        try:
            while True:
                self.text += self.line.read().decode("utf-8", "replace")
        except (OSError, ValueError, AttributeError) as error:
            self.over = error

    def wait(self, what: str, timeout: float = 15) -> str:
        end = time.time() + timeout
        while what not in self.text:
            if time.time() > end:
                raise TimeoutError(f"нет «{what}»: {self.text[-600:]!r}, {self.over!r}")
            time.sleep(0.01)
        before, _, self.text = self.text.partition(what)
        return before

    def wait_end(self, timeout: float = 15) -> None:
        end = time.time() + timeout
        while self.over is None:
            if time.time() > end:
                raise TimeoutError("разговор не кончился")
            advance(100)
            time.sleep(0.01)

    def close(self) -> None:
        self.line.close()
        self.thread.join()


class NetSerialTest(unittest.TestCase):
    def setUp(self) -> None:
        self.settings, self.slots, self.net, self.web, self.files, self.log = Settings(**{"update.code": CODE}), Slots(), Net(), Web(), Volumes(), Journal()
        for number in range(3):
            self.log.add(f"I ({number}) kernel: old line {number}")
        self.cable = Serial()
        self.modules = [Module("update"), Module("netserial"), Module("console")]
        self.cable.wait(PROMPT)
        self.screens = []

    def tearDown(self) -> None:
        for screen in self.screens:
            screen.close()
        faults = sum(module.faults() for module in self.modules)
        for part in [*reversed(self.modules), self.cable, self.log, self.files, self.web, self.net, self.slots, self.settings]:
            part.stop()
        self.assertEqual(faults, 0)

    def port(self) -> int:
        end = time.time() + 10
        while PORT not in self.net.ports:
            if time.time() > end:
                raise TimeoutError("порт не открыт")
            time.sleep(0.01)
        return self.net.ports[PORT]

    def connect(self, code: str = CODE, journal: tuple = netline.NEW_ONLY) -> Screen:
        screen = Screen(netline.NetLine("127.0.0.1", code, journal, self.port()))
        self.screens.append(screen)
        return screen

    def test_console(self) -> None:
        screen = self.connect("abcd-efgh-jklm-npqr")                                    # код набирают как угодно
        screen.line.write(b"\r")
        screen.wait(PROMPT)
        screen.line.write("set net.name моя плата\r".encode())
        screen.wait("моя плата\r\n" + PROMPT)
        self.assertEqual(self.settings.text("net.name"), "моя плата")
        self.cable.wait("моя плата\n" + PROMPT)                                         # на кабеле видно то же самое
        self.cable.type("settings net.\r")                                              # и набирать можно с любой линии
        self.assertIn("net.name = моя плата\r\n", screen.wait("settings net.\r\n") + screen.wait(PROMPT))
        screen.line.write(b"help\r")
        self.assertIn("run PATH", screen.wait("memory ") + screen.wait(PROMPT))

    def test_long_text(self) -> None:
        screen = self.connect()
        for _ in range(3):                                                              # больше, чем помещается в кольце консоли и в одном кадре
            screen.line.write(b"set net.name " + b"z" * 200 + b"\r")
        screen.line.write(("unset net.name\r" * 400).encode())
        for _ in range(3):
            screen.wait("z" * 200 + "\r\n")
        for _ in range(400):
            screen.wait("unset net.name\r\n")

    def test_journal(self) -> None:
        whole = self.connect(journal=netline.FROM_START)
        self.assertEqual(whole.wait("old line 2\r\n"), "I (0) kernel: old line 0\r\nI (1) kernel: old line 1\r\nI (2) kernel: ")
        self.log.add("I (9) net: новая строка")
        whole.wait("I (9) net: новая строка\r\n")
        place = whole.line.place
        self.assertEqual(place, (7, len(self.log.text)))
        whole.close()
        self.log.add("written while nobody listened")
        fresh = self.connect(journal=netline.NEW_ONLY)
        time.sleep(0.3)
        self.log.add("only this one")
        self.assertEqual(fresh.wait("only this one\r\n"), "")
        fresh.close()
        again = self.connect(journal=place)                                             # продолжаем с места, где остановились
        self.assertEqual(again.wait("only this one\r\n"), "written while nobody listened\r\n")
        again.close()
        self.log.run, self.log.text = 8, b"a new life, long enough to pass the old place, " * 9 + b"\n"
        self.assertTrue(self.connect(journal=place).wait("old place, \r\n").startswith("a new life"))

    def test_big_journal(self) -> None:
        for number in range(3000):
            self.log.add(f"line {number}")
        text = self.connect(journal=netline.FROM_START).wait("line 2999\r\n")
        rows = text.split("\r\n")[1:-1]
        self.assertEqual(rows, [f"line {n}" for n in range(2999 - len(rows), 2999)])
        self.assertGreater(len(rows), 1500)

    def test_wrong_code(self) -> None:
        with self.assertRaisesRegex(netline.Refused, "the code is wrong"):
            self.connect("ABCDEFGHJKLMNPQS")
        self.connect().close()                                                          # следующего это не касается
        self.settings.put("update.code", None)
        with self.assertRaisesRegex(netline.Refused, "update lan on"):
            self.connect()

    def test_code_changes(self) -> None:
        screen = self.connect()
        screen.line.write(b"\r")
        screen.wait(PROMPT)
        self.settings.put("update.code", "QRPNMLKJHGFEDCBA")
        for _ in range(3):
            advance(2100)
            try:
                screen.line.write(b"\r")
            except OSError:
                break
            time.sleep(0.1)
        screen.wait_end()
        self.connect("QRPNMLKJHGFEDCBA").line.write(b"\r")
        self.screens[-1].wait(PROMPT)

    def test_damage(self) -> None:
        """Чужие, повторённые и испорченные кадры кончают разговор, а набранного в них консоль не увидит."""
        def spoil(frame: bytes) -> bytes:
            return frame[:4] + bytes([frame[4] ^ 1]) + frame[5:]
        for how in (spoil, lambda frame: frame + frame, lambda frame: frame[:-1] + bytes([frame[-1] ^ 1]), lambda _: b"\0\xFF\xFF" + b"x" * 100, lambda _: b"GET / HTTP/1.1\r\n\r\n"):
            screen = self.connect()
            first = screen.line.out.close(netline.TEXT, b"unset net.name\r")
            screen.line.socket.sendall(how(first))
            end = time.time() + 10
            while screen.over is None and time.time() < end:
                time.sleep(0.01)
            self.assertIsNotNone(screen.over)
            screen.close()
        self.cable.wait("unset net.name\n")                                             # один раз: повтор не прошёл
        self.cable.wait(PROMPT)
        self.assertNotIn("unset", self.cable.screen)

    def test_strangers(self) -> None:
        for greeting in (b"open\n", b"open x y\n", b"A" * 5000, b"\xFF\xFE\n", b""):
            with socket.create_connection(("127.0.0.1", self.port()), 5) as s:
                s.settimeout(10)
                s.recv(200)
                s.sendall(greeting)
                if not greeting:
                    s.shutdown(socket.SHUT_WR)
                try:
                    self.assertIn(s.recv(200), (b"error the code is wrong\n", b""))
                except ConnectionError:
                    pass                                                                # закрыли, не дочитав
        self.connect().line.write(b"\r")
        self.screens[-1].wait(PROMPT)

    def test_silence(self) -> None:
        silent = self.connect()
        silent.line.said = time.monotonic() + 1000                                      # не говорит «я здесь»
        end = time.time() + 10
        while silent.over is None and time.time() < end:
            advance(1000)
            time.sleep(0.05)
        self.assertIsNotNone(silent.over)
        self.connect().line.write(b"\r")
        self.screens[-1].wait(PROMPT)

    def test_only_console(self) -> None:
        self.connect().line.write(b"\r")
        self.screens[-1].wait(PROMPT)                                                   # консоль линию уже заняла
        for kind in (host.PROGRAM, host.SERVICE):                                       # программе нельзя, другой службе — линия занята
            other = Client("spy", kind)
            handle = other.open("serial.net")
            for code in ("SERIAL_READ", "SERIAL_WRITE"):
                with self.assertRaises(OsError) as caught:
                    other.call(handle, ABI[code], room=10)
                self.assertEqual(caught.exception.status, E["DENIED"])
            other.stop()

    def test_restarts(self) -> None:
        screen = self.connect()
        screen.line.write(b"\r")
        screen.wait(PROMPT)
        self.modules[1].stop(restart=True)                                              # служба упала: консоль живёт на кабеле
        self.net.forget()
        self.cable.type("time\r")
        self.cable.wait("time\n")
        self.cable.wait(PROMPT)
        self.modules[1] = Module("netserial")
        self.connect().line.write(b"\r")
        self.screens[-1].wait(PROMPT)
        self.modules[2].stop(restart=True)                                              # и наоборот: консоль запустили заново, а разговор идёт
        self.modules[2] = Module("console")
        self.cable.wait(PROMPT)
        self.screens[-1].text = ""
        self.screens[-1].line.write(b"\r")
        self.screens[-1].wait(PROMPT)


class FrameTest(unittest.TestCase):
    def test_code_on_disk(self) -> None:
        """Код хранится так же, как у send.ps1: Windows откроет его только этому пользователю."""
        import tempfile
        with tempfile.TemporaryDirectory(dir=r"E:\zx\cache\tmp") as folder:
            before, netline.CODES = netline.CODES, Path(folder) / "send.codes"
            try:
                self.assertEqual(netline.saved_code("10.0.0.1"), "")
                netline.save_code("10.0.0.1", "ONE1")
                netline.save_code("10.0.0.2", "TWO2")
                netline.save_code("10.0.0.1", "NEW3")
                self.assertEqual([netline.saved_code(f"10.0.0.{n}") for n in (1, 2, 3)], ["NEW3", "TWO2", ""])
                self.assertNotIn("NEW3", netline.CODES.read_text())
                import subprocess
                secret = netline.CODES.read_text().splitlines()[-1].split()[1]
                shown = subprocess.run(["powershell", "-NoProfile", "-Command", f"(New-Object Management.Automation.PSCredential 'x',(ConvertTo-SecureString '{secret}')).GetNetworkCredential().Password"],
                                       capture_output=True, text=True, timeout=60).stdout.strip()
                self.assertEqual(shown, "NEW3")
            finally:
                netline.CODES = before

    def test_ways(self) -> None:
        a, b = (netline.Way("CODE", "console", "x", "1", "2") for _ in range(2))
        for text in (b"", b"a", b"b" * 32, b"c" * 4096):
            frame = a.close(0, text)
            self.assertNotIn(text[:8] or b"\0" * 9, frame)
            self.assertEqual(b.open(frame[:3], frame[3:-16], frame[-16:]), text)
        self.assertNotEqual(a.close(0, b"same")[3:7], a.close(0, b"same")[3:7])
        self.assertEqual(struct.unpack("<BH", a.close(2, b"")[:3]), (2, 0))


if __name__ == "__main__":
    unittest.main()
