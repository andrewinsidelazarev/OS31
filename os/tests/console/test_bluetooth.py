"""Команда bluetooth: консоль и настоящая служба bluetooth, а эфир — из стенда tests/bluetooth."""
import re
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "bluetooth")]

from bench import KEYBOARD, PLAIN_MOUSE, BluetoothTest, ClassicHid, HidLe, LeDevice, Module, advance   # noqa: E402
from sound import headphones, phone                                                     # noqa: E402
from fakes import Serial                                                                # noqa: E402

PROMPT = "os31> "


class ConsoleBluetoothTest(BluetoothTest):
    def setUp(self) -> None:
        super().setUp()
        self.serial = self.add(Serial())
        self.add(Module("console"))
        self.serial.wait(PROMPT)
        self.ready()

    def run_command(self, line: str, until: str = PROMPT) -> str:
        self.serial.type(line + "\r")
        self.serial.wait(line + "\n")
        return self.serial.wait(until)

    def scan(self, line: str, until: str) -> str:
        """Поиск длится десять секунд: подвинуть время, когда всё уже услышано."""
        self.serial.type(line + "\r")
        self.serial.wait("Listening for 10 seconds…\n")
        for device in self.air.devices:
            if device.kind and device.near:
                device.call()
        self.until(lambda: self.air.inquiring, "не ищет")
        self.air.event(0x01, b"\0")
        self.until(lambda: self.user.state()[1] == 1 and len(self.user.devices()) == len([d for d in self.air.devices if d.near]), "не всё услышано")
        advance(10_000)
        return self.serial.wait(until)

    def test_pair_mouse_and_forget(self) -> None:
        self.assertEqual(self.run_command("bluetooth"), "Bluetooth is on, address 02:11:22:33:44:56.\nNo paired devices. Pair one: bluetooth pair\n")
        self.air.add(HidLe("Мышь", 0x3C2, PLAIN_MOUSE, (0,)))
        self.air.add(LeDevice("", title=""))
        shown = self.scan("bluetooth pair", "Device number: ")
        self.assertRegex(shown, r"^  1  Мышь {24} mouse, -50 dBm\nWithout a name: 1\. Show them too: bluetooth scan all\n$")
        self.assertRegex(self.run_command("1"), r"^Pairing…\nPaired\.\n  1  Мышь {24} mouse, connected.*\n$")
        self.until(lambda: self.user.device("Мышь")["battery"] == 87)
        self.assertRegex(self.run_command("bluetooth"), r"\n  1  Мышь {24} mouse, connected, battery 87%\n$")
        self.assertIn("(secret)", self.run_command("settings bluetooth.1.key"))
        self.assertIn("No such paired", self.run_command("bluetooth forget 2"))
        self.assertIn("No such paired", self.run_command("bluetooth forget"))
        self.assertEqual(self.run_command("bluetooth forget 1"), '"Мышь" is forgotten.\n')
        self.assertRegex(self.scan("bluetooth scan all", PROMPT), r"\n  2  [0-9A-F:]{17} {12}device, -50 dBm\n|\n  1  [0-9A-F:]{17}")

    def test_numbers(self) -> None:
        """Клавиатура, экран и отказ."""
        keys, screen = self.air.add(HidLe("Keys", 0x3C1, KEYBOARD, (1,), 1, able=2)), self.air.add(HidLe("Screen", 0x3C1, KEYBOARD, (1,), 1, able=1))
        old = self.air.add(HidLe("Old", 0x3C1, KEYBOARD, (1,), 1, able=0, new=False))
        shown = self.scan("bluetooth scan", PROMPT)
        numbers = {name: re.search(rf"  (\d)  {name} ", shown)[1] for name in ("Keys", "Screen", "Old")}
        for device in (keys, screen, old):
            device.stays = True
        shown = self.run_command(f"bluetooth pair {numbers['Keys']}", "then press Enter on it.\n")
        keys.type(int(re.search(r"Type (\d{6}) on the keyboard", shown)[1]))
        self.assertIn("Paired.", self.serial.wait(PROMPT))
        shown = self.run_command(f"bluetooth pair {numbers['Screen']}", "(yes/no): ")
        self.assertIn(f"show {screen.shown:06}?", shown)
        self.assertIn("Failed: cancelled.", self.run_command("no"))
        self.run_command(f"bluetooth pair {numbers['Screen']}", "(yes/no): ")
        self.assertIn("Paired.", self.run_command("yes"))
        self.run_command(f"bluetooth pair {numbers['Old']}", "by the device: ")
        self.assertIn("Failed: the number did not match.", self.run_command(f"{(old.shown + 1) % 1000000}"))
        self.run_command(f"bluetooth pair {numbers['Old']}", "by the device: ")
        self.assertIn("Paired.", self.run_command(f"{old.shown}"))
        self.assertIn("No such number", self.run_command("bluetooth pair 9"))
        self.assertIn("Usage: bluetooth,", self.run_command("bluetooth what"))

    def test_phone_finds_us(self) -> None:
        """ОС видна: телефон приходит сам."""
        device = self.air.add(phone("Телефон"))
        self.serial.type("bluetooth visible\r")
        self.serial.wait("Look for OS31 on the phone.\n")
        self.until(lambda: self.air.page == 3, "не видна")
        device.invite()
        shown = self.serial.wait("(yes/no): ")
        self.assertEqual(shown, f"A phone wants to pair, address {device.text()}. Does it show {device.number:06}? ")
        self.assertRegex(self.run_command("yes"), r"^Paired\.\n  1  Телефон {21} phone, connected\n$")
        self.serial.type("bluetooth visible 5\r")
        self.serial.wait("on the phone.\n")
        self.until(lambda: self.air.page == 3, "не видна")
        advance(5000)
        self.assertEqual(self.serial.wait(PROMPT), "Nobody came.\n")
        box = self.air.add(phone("Box", able=3))
        self.serial.type("bluetooth visible\r")
        self.serial.wait("on the phone.\n")
        self.until(lambda: self.air.page == 3, "не видна")
        box.invite()
        self.assertEqual(self.serial.wait("(yes/no): "), f"A phone wants to pair, address {box.text()}. Allow? ")
        self.assertEqual(self.run_command("no"), "Failed: cancelled.\n")
        self.assertIn("Usage: bluetooth visible", self.run_command("bluetooth visible 999"))

    def test_connect_by_hand(self) -> None:
        phones, mouse = self.air.add(headphones()), self.air.add(HidLe("Mouse", 0x3C2, PLAIN_MOUSE, (0,)))
        self.pair(phones)
        self.pair(mouse)
        self.assertEqual(self.run_command("bluetooth disconnect Phones"), "Disconnected.\n")
        self.until(lambda: phones.handle is None, "не отпустили")
        self.assertIn("headphones or speaker, not connected\n", self.run_command("bluetooth"))
        self.assertEqual(self.run_command("bluetooth connect 1"), "Connecting…\nConnected.\n")
        self.assertEqual(self.run_command("bluetooth connect 1"), "Connecting…\nConnected.\n")
        self.run_command("bluetooth disconnect 1")
        self.until(lambda: phones.handle is None, "не отпустили")
        phones.near = False
        self.assertEqual(self.run_command("bluetooth connect 1"), "Connecting…\nFailed: it does not answer. Is it on and near?\n")
        self.assertIn("connects by itself", self.run_command("bluetooth connect 2"))
        self.assertIn("No such paired", self.run_command("bluetooth connect"))

    def test_off_and_restart(self) -> None:
        self.assertEqual(self.run_command("bluetooth off"), "Done.\n")
        self.until(lambda: self.user.state()[0] == 0)
        self.assertEqual(self.run_command("bluetooth"), "Bluetooth is off. Turn it on: bluetooth on\n")
        self.assertIn("the service is stopped or turned off", self.run_command("bluetooth pair"))
        self.assertEqual(self.run_command("bluetooth on"), "Done.\n")
        self.ready()
        device = self.air.add(ClassicHid("Keys", 0x40, KEYBOARD, able=2))
        self.scan("bluetooth scan", PROMPT)
        self.run_command("bluetooth pair 1", "then press Enter on it.\n")
        self.service.stop(restart=True)                                                 # служба упала посреди сопряжения
        self.assertIn("was restarted", self.serial.wait(PROMPT))
        self.parts[self.parts.index(self.service)] = self.service = Module("bluetooth")
        self.until(lambda: "is on" in self.run_command("bluetooth"), "служба не вернулась")
        device.leave()
        shown = self.run_command("bluetooth pair 1", "then press Enter on it.\n")
        device.type(int(re.search(r"Type (\d{6})", shown)[1]))
        self.assertIn("Paired.", self.serial.wait(PROMPT))


if __name__ == "__main__":
    unittest.main()
