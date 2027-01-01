"""Клавиатура и мышь по домашней сети: настоящие службы netinput, input и update, а на другом конце — tools/hands.py."""
import sys
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / where) for where in ("host", "update", "input")] + [str(HERE.parents[1] / "tools")]

import hands as pc                                                                      # noqa: E402
import netline                                                                          # noqa: E402
from bench import Slots, Volumes, Web                                                   # noqa: E402
from fakes import Settings                                                              # noqa: E402
from host import ABI, Module, advance                                                   # noqa: E402
from test_input import Listener, signs                                                  # noqa: E402
from winnet import Net                                                                  # noqa: E402

CODE, PORT = "ABCDEFGHJKLMNPQR", ABI["INPUT_NET_PORT"]
CTRL, SHIFT, ALT = 224, 225, 226


class HandsTest(unittest.TestCase):
    def setUp(self) -> None:
        self.settings = Settings(**{"update.code": CODE, "input.languages": "en ru"})
        self.slots, self.net, self.web, self.files = Slots(), Net(), Web(), Volumes()
        self.modules = [Module("update"), Module("input"), Module("netinput")]
        self.listener, self.guests = Listener(), []

    def tearDown(self) -> None:
        for guest in self.guests:
            guest.close()
        faults = sum(module.faults() for module in self.modules)
        for part in [*reversed(self.modules), self.listener, self.files, self.web, self.net, self.slots, self.settings]:
            part.stop()
        self.assertEqual(faults, 0)

    def port(self) -> int:
        end = time.time() + 10
        while PORT not in self.net.ports:
            if time.time() > end:
                raise TimeoutError("порт не открыт")
            time.sleep(0.01)
        return self.net.ports[PORT]

    def connect(self, code: str = CODE) -> pc.Hands:
        guest = pc.Hands("127.0.0.1", code, self.port())
        self.guests.append(guest)
        guest.open()
        return guest

    def events(self, *kinds: str) -> list[dict]:
        for guest in self.guests:
            if guest.socket:
                guest.sync()
        return [e for e in self.listener.events() if not kinds or e["kind"] in kinds]

    def names(self) -> list[str]:
        out = []
        while True:
            try:
                out.append(self.listener.call(self.listener.link, ABI["INPUT_DEVICES"], len(out), room=48)[1].decode())
            except Exception:
                return out

    def gone(self) -> None:
        end = time.time() + 10
        while self.names():
            self.assertLess(time.time(), end, "устройства остались")
            time.sleep(0.02)

    def test_port(self) -> None:
        self.assertEqual(pc.Hands.PORT, PORT)
        self.assertEqual((pc.KEYBOARD, pc.MOUSE, pc.PLACE), (ABI["INPUT_KEYBOARD"], ABI["INPUT_MOUSE"], ABI["INPUT_PLACE"]))
        for word, name in {"enter": "ENTER", "pagedown": "PAGE_DOWN", "up": "UP", "menu": "MENU", "gui": "LEFT_GUI", "ralt": "RIGHT_ALT", "f12": "F12", "louder": "LOUDER"}.items():
            self.assertEqual(pc.KEYS[word], ABI[f"INPUT_KEY_{name}"], word)

    def test_devices_come_and_go(self) -> None:
        self.assertEqual(self.names(), [])
        guest = self.connect("abcd-efgh-jklm-npqr")
        self.assertEqual(self.names(), ["Network keyboard", "Network mouse"])
        guest.do("hold ctrl")
        guest.do("press")
        self.assertEqual([e["buttons"] for e in self.events("mouse")], [1])
        netline.Talk.close(guest)                                                       # связь пропала: всё, что держали, отпущено
        self.gone()
        self.assertEqual([(e["kind"], e.get("key"), e.get("pressed"), e.get("buttons")) for e in self.listener.events() if e["kind"] in ("key", "mouse")],
                         [("key", CTRL, False, None), ("mouse", None, None, 0)])

    def test_place(self) -> None:
        guest = self.connect()
        for x, y in ((0, 0), (1279, 719), (640, 360), (1, 1), (1278, 718), (333, 217)):
            guest.at(x, y)
            (one,) = self.events("place")
            across, down = one["value"] & 0xFFFF, one["value"] >> 16
            self.assertEqual((across * 1280 >> 16, down * 720 >> 16), (x, y))           # так её поймёт экран
        guest.at(5000, -5)                                                              # за край не выйти
        (one,) = self.events("place")
        self.assertEqual(((one["value"] & 0xFFFF) * 1280 >> 16, one["value"] >> 16), (1279, 0))

    def test_mouse(self) -> None:
        guest = self.connect()
        guest.do("move -5 7")
        guest.do("wheel -2")
        self.assertEqual([(e["x"], e["y"], e["wheel"]) for e in self.events("mouse")], [(-5, 7, 0), (0, 0, -1), (0, 0, -1)])
        for step, buttons in (("click 10 20", [1, 0]), ("right", [2, 0]), ("middle", [4, 0]), ("double 10 20", [1, 0, 1, 0])):
            guest.do(step)
            self.assertEqual([e["buttons"] for e in self.events("mouse")], buttons, step)
        guest.do("drag 100 100 300 200")
        events = self.events("mouse", "place")
        self.assertEqual([e["buttons"] for e in events if e["kind"] == "mouse"], [1, 0])
        self.assertTrue(all(e["more"] >> 16 == 1 for e in events[2:-1]))                # всю дорогу кнопку держат

    def test_keys(self) -> None:
        guest = self.connect()
        guest.do("key ctrl+shift+esc")
        found = [(e["key"], e["pressed"], e["mods"]) for e in self.events("key") if e["key"] == 41]
        self.assertEqual(found, [(41, True, 3), (41, False, 3)])
        for step in ("hold alt", "key tab", "key tab", "free alt"):
            guest.do(step)
        self.assertEqual([(e["key"], e["pressed"]) for e in self.events("key")],
                         [(ALT, True), (43, True), (43, False), (43, True), (43, False), (ALT, False)])

    def test_text(self) -> None:
        guest = self.connect()
        for text in ("Hello, World! ~1`2@3#", "Привет, Ёжик №5; \"да\"?", "Файл README.md, копия"):
            guest.text(text)
            self.assertEqual(signs(self.events("key")), text)
            self.assertEqual(guest.sync(), "en")                                        # язык вернулся
        guest.text("a\tb\n")                                                            # у Tab и Enter букв нет, есть клавиши
        self.assertEqual([e["key"] for e in self.events("key") if e["pressed"]], [pc.KEYS[key] for key in ("a", "tab", "b", "enter")])
        guest.do("language ru")
        guest.do("text да")
        self.assertEqual(signs(self.events("key")), "да")
        self.assertEqual(guest.sync(), "ru")
        with self.assertRaises(ValueError):
            guest.do("language xx")

    def test_strangers(self) -> None:
        with self.assertRaisesRegex(netline.Refused, "the code is wrong"):
            self.connect("ABCDEFGHJKLMNPQS")
        self.assertEqual(self.names(), [])
        with self.assertRaisesRegex(netline.Refused, "the code is wrong"):              # ключи консоли сюда не подходят
            class Wrong(pc.Hands):
                WHAT = "console"
            Wrong("127.0.0.1", CODE, self.port()).open()
        self.settings.put("update.code", None)
        with self.assertRaisesRegex(netline.Refused, "update lan on"):
            self.connect()

    def test_code_changes(self) -> None:
        guest = self.connect()
        self.settings.put("update.code", "QRPNMLKJHGFEDCBA")
        with self.assertRaises(OSError):
            for _ in range(5):
                advance(2100)
                guest.sync()
        netline.Talk.close(guest)
        self.gone()
        self.assertEqual(self.connect("QRPNMLKJHGFEDCBA").sync(), "en")

    def test_restarts(self) -> None:
        guest = self.connect()
        self.modules[1].stop(restart=True)                                              # служба ввода упала: клавиатура вернётся сама
        self.modules[1] = Module("input")
        self.listener.stop()
        self.listener = Listener()
        guest.do("text ok")
        self.assertEqual(signs(self.events("key")), "ok")
        self.assertEqual(self.names(), ["Network keyboard", "Network mouse"])

    def test_silence(self) -> None:
        guest = self.connect()
        end = time.time() + 10
        while self.names() and time.time() < end:
            advance(1000)
            time.sleep(0.05)
        self.assertEqual(self.names(), [])
        netline.Talk.close(guest)
        self.assertEqual(self.connect().sync(), "en")


if __name__ == "__main__":
    unittest.main()
