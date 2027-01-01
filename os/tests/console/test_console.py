"""Консоль целиком: человек печатает команды, а под ними работают настоящие службы wifi, net, nettime и clock."""
import sys
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "net")]

import host                                                                             # noqa: E402
from bench import Link                                                                  # noqa: E402
from fakes import Files, Point, Radio, Serial, Settings                                 # noqa: E402
from host import ABI, Module, Service                                                   # noqa: E402
from world import World                                                                 # noqa: E402

PROMPT = "os31> "


class AirLink(Link):
    """Адаптер радио: кадры ходят, только пока радио в сети."""


class ConsoleTest(unittest.TestCase):
    modules = ("wifi", "net", "clock", "nettime", "console")

    def setUp(self) -> None:
        self.settings = Settings(**{"clock.zone": "180"})
        self.radio = Radio([Point("Дом", "secret-123"), Point("Кафе", signal=-75), Point("office", "x" * 10, -85, security=5)])
        self.link = AirLink(up=False)
        self.world = World(self.link.deliver)
        self.world.names["pool.ntp.org"] = "10.0.0.5"
        self.world.time = lambda: 1798027323.5                                          # 23.12.2026 12:02:03 по Гринвичу
        self.link.world = self.world
        news = self.radio.news

        def news_and_link(state: int, why: int = 0) -> None:
            news(state, why)
            if self.link.watcher:
                self.link.set_up(state == 2)
        self.radio.news = news_and_link
        self.serial = Serial()
        self.restarts = []                                                              # что просили у службы slots: перезапуск платы
        self.slots = Service("slots", "slots", lambda request, data: (self.restarts.append(request.code), (0, (), b""))[1])
        self.running = [Module(name) for name in self.modules]
        self.serial.wait("All commands: help")
        self.serial.wait(PROMPT)

    def tearDown(self) -> None:
        journal = host.journal()
        for part in [*reversed(self.running), self.slots, self.world, self.radio, self.link, self.serial, self.settings]:
            part.stop()
        self.assertFalse([line for line in journal if "secret" in line])

    def run_command(self, line: str) -> str:
        self.serial.type(line + "\r")
        self.serial.wait(line + "\n")
        return self.serial.wait(PROMPT)

    def test_join_from_list(self) -> None:
        self.assertIn("No known networks", self.run_command("wifi"))
        self.assertRegex(self.run_command("net"), r"Wi-Fi: not connected. MAC ([0-9A-F]{2}-){5}[0-9A-F]{2}\n")
        self.assertIn("does not know the time yet", self.run_command("time"))
        self.serial.type("wifi join\r")
        shown = self.serial.wait("Network number or name: ")
        self.assertRegex(shown, r"  1  Дом {30} -50 dBm  WPA2\n  2  Кафе {29} -75 dBm  open\n  3  office {27} -85 dBm  enterprise\n")
        self.serial.type("1\r")
        self.serial.wait("open network): ")
        self.serial.type("secret-123\r")
        shown = self.serial.wait(PROMPT)
        self.assertIn("**********\nJoining \"Дом\"…\nConnected. The network and its password are saved.\nAddress: 10.0.0.77\n", shown)
        self.assertNotIn("secret", shown)
        self.assertIn("Joined \"Дом\". Signal -50 dBm, strong. Channel 6.\nKnown networks: \"Дом\"\n", self.run_command("wifi"))
        self.assertIn("Wi-Fi: address 10.0.0.77, given by the network; main\n  mask 255.255.255.0, router 10.0.0.1, DNS 10.0.0.1\n", self.run_command("net"))
        self.assertEqual(self.run_command("find example.org"), "93.184.216.34\n")
        self.assertEqual(self.run_command("nslookup example.org"), "93.184.216.34\n")   # имена, к которым привыкли в других системах
        self.assertIn("Wi-Fi: address 10.0.0.77", self.run_command("ipconfig"))
        shown = self.run_command("ping example.org")                                    # четыре пробы, по одной в секунду
        self.assertIn("Pinging example.org [93.184.216.34], 32 bytes:\n", shown)
        self.assertEqual(shown.count("Reply from 93.184.216.34: time "), 4, shown)
        self.assertIn("TTL 64", shown)
        self.assertIn("Sent 4, received 4, lost 0 (0%).", shown)
        self.assertIn("10.0.0.1         02-00-00-00-00-01\n", self.run_command("arp"))  # роутер: через него шли пробы
        self.assertIn("Usage: ping", self.run_command("ping"))
        self.assertIn("no such name", self.run_command("ping nowhere.org"))
        self.assertRegex(self.run_command("hostname"), r"^\S+\nChange it: set net.name NAME\n$")
        self.assertIn("no such name", self.run_command("find nowhere.org"))
        time.sleep(0.3)
        self.assertRegex(self.run_command("time"), r"^2026-12-23 15:02:\d\d, UTC\+3:00\. Set by: network\.\nChecked with \S+: 2026-12-23 15:02\.\n$")
        self.assertRegex(self.run_command("time zone rome"), r"^2026-12-23 13:02:\d\d, Rome, UTC\+1:00\. Set by: network\.\nChecked with \S+: 2026-12-23 13:02\.\n$")
        self.assertIn("does not take the time from the internet", self.run_command("time internet off"))
        self.assertIn("Set by: network", self.run_command("time sync"))
        self.assertNotIn("does not take", self.run_command("time internet on"))
        self.assertEqual(self.settings.text("clock.zone"), "Rome")
        shown = self.run_command("settings wifi.")
        self.assertIn("wifi.1.name = Дом\nwifi.1.password = (secret)\n", shown)
        self.assertEqual(self.run_command("wifi forget Дом"), "Done.\n")
        self.assertIn("No known networks", self.run_command("wifi"))

    def test_open_network_and_wrong_password(self) -> None:
        self.serial.type("wifi join Дом\r")
        self.serial.wait("open network): ")
        self.serial.type("secret-999\r")
        self.assertIn("Failed: wrong password.", self.serial.wait(PROMPT))
        self.serial.type("wifi join\r")
        self.serial.wait("or name: ")
        self.serial.type("2\r")                                                         # открытая: пароль не спрашивает
        self.assertIn("Connected", self.serial.wait(PROMPT))
        self.serial.type("wifi join\r")
        self.serial.wait("or name: ")
        self.serial.type("\x03")
        self.assertEqual(self.serial.wait(PROMPT), "^C\n")

    def test_editing(self) -> None:
        self.serial.type("wiй\x7f\bmemoryё\x7f\x15\x1b[C\r")                             # стёрли русскую букву и ещё одну
        self.assertIn("Did you mean: memory?", self.serial.wait(PROMPT))              # wmemory
        self.serial.type("time\r\nfind localhost\r\n")
        self.serial.wait("127.0.0.1\n")
        self.serial.wait(PROMPT)
        self.serial.type("\x1b[A\x1b[A\x1b[B\r")                                        # вверх, вверх, вниз — последняя
        self.assertIn("127.0.0.1", self.serial.wait(PROMPT))
        # Курсор ходит по строке: влево четыре раза — и буква встаёт в середину; End — в конец.
        self.serial.type("mmory\x1b[D\x1b[D\x1b[D\x1b[De\x1b[F\r")
        self.assertIn("Programs", self.serial.wait(PROMPT))
        # Home, Delete стирает букву под курсором, End, Backspace — букву слева; и то же с русскими буквами (в них по два байта).
        self.serial.type("ыmemoryя\x1b[H\x1b[3~\x1b[F\x7f\r")
        self.assertIn("Programs", self.serial.wait(PROMPT))
        self.serial.type("emory\x01m\x05\x1b[D\x1b[C\r")                              # Ctrl+A — в начало, Ctrl+E — в конец
        self.assertIn("Programs", self.serial.wait(PROMPT))
        self.serial.type("mem".encode() + "ж".encode()[:1] + b"ory\r")                    # половина буквы: байт потерялся в пути
        self.assertIn("Programs", self.serial.wait(PROMPT))
        self.serial.type("x" * 400 + "\r")
        self.assertEqual(self.serial.wait("\n"), "x" * 255)
        self.assertIn("There is no command", self.serial.wait(PROMPT))

    def test_settings(self) -> None:
        self.assertEqual(self.run_command("set net.name моя плата"), "Saved: net.name = моя плата\n")
        self.assertEqual(self.settings.text("net.name"), "моя плата")
        self.assertIn("net.name = моя плата\n", self.run_command("settings net."))
        self.assertEqual(self.run_command("unset net.name"), "Forgotten.\n")
        self.assertIn("not found", self.run_command("unset net.name"))
        self.assertIn("No such settings", self.run_command("settings zzz"))
        self.assertIn("Usage: set", self.run_command("set net.name"))
        self.assertIn("wifi join", self.run_command("help wifi"))

    def test_reboot(self) -> None:
        self.addCleanup(Files().stop)
        self.serial.type("reboot\r")
        self.serial.wait("Restarting the OS...")
        self.serial.wait(PROMPT)
        self.assertEqual(self.restarts, [ABI["SLOTS_RESTART"]])
        self.run_command("restart")                                                     # то же под другим именем
        self.assertEqual(len(self.restarts), 2)
        self.assertIn("Close its window with Alt+F4", self.run_command("exit"))

    def test_off(self) -> None:
        self.assertEqual(self.run_command("wifi off"), "Done.\n")
        self.assertIn("Wi-Fi is off", self.run_command("wifi"))
        self.serial.type("ping 10.0.0.1\r")                                             # команде нужна сеть, а она выключена: предложить включить
        self.serial.wait("The network is off. Turn Wi-Fi on? (yes/no): ")
        self.serial.type("no\r")
        self.assertNotIn("Pinging", self.serial.wait(PROMPT))
        self.assertIn("Wi-Fi is off", self.run_command("wifi"))                         # ответили «нет» — всё как было
        self.assertIn("stopped or turned off", self.run_command("wifi scan"))
        self.assertEqual(self.run_command("wifi on"), "Done.\n")
        self.assertIn("Usage", self.run_command("wifi dance"))


class LonelyConsoleTest(ConsoleTest):
    """В этой ОС нет ни сети, ни часов: консоль работает, но честно говорит об этом."""
    modules = ("console",)
    test_join_from_list = test_open_network_and_wrong_password = test_editing = test_settings = test_off = None

    def test_load(self) -> None:
        """Кто сколько занимал процессор, пока смотрели: первым — самый занятый, а кто не работал, того нет."""
        told = self.run_command("modules load 1").splitlines()
        rows = [line.split() for line in told if "%  " in line]
        self.assertEqual([row[2] for row in rows], ["idle", "music", "kernel"])
        self.assertTrue(130 < float(rows[0][0]) <= 150 and 20 < float(rows[1][0]) <= 26, rows)
        for wrong in ("load 0", "load 31", "load fast"):
            self.assertIn("Usage: modules load", self.run_command(wrong))

    def test_nothing(self) -> None:
        for command in ("wifi", "wifi scan", "net", "find x.org", "time", "ping x.org", "arp", "ipconfig"):
            self.assertIn("this OS has no such service", self.run_command(command), command)


if __name__ == "__main__":
    unittest.main()
