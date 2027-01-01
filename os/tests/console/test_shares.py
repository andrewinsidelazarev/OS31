"""Команда share: консоль, настоящие службы ftp и smb, а сеть и настройки — из стенда tests/host."""
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "smb")]

from sharebench import ABI, Module, ShareTest, advance, host                             # noqa: E402
from smbclient import Smb, Status                                                       # noqa: E402
from fakes import Serial                                                                # noqa: E402
import ftplib                                                                           # noqa: E402

PROMPT = "os31> "


class ConsoleShareTest(ShareTest):
    module, port = "smb", 445

    def setUp(self) -> None:
        super().setUp()
        self.ftp = Module("ftp")
        self.serial = Serial()
        self.console = Module("console")
        self.serial.wait(PROMPT)

    def tearDown(self) -> None:
        for part in (self.console, self.serial, self.ftp):
            part.stop()
        super().tearDown()

    def run_command(self, line: str, until: str = PROMPT) -> str:
        self.serial.type(line + "\r")
        self.serial.wait(line + "\n")
        return self.serial.wait(until)

    def turn_on(self, line: str, user: str, password: str, again: str | None = None) -> str:
        self.run_command(line, "Name: ")
        shown = self.run_command(user, "Password: ")
        for text, until in ((password, "again: "), (password if again is None else again, PROMPT)):
            self.serial.type(text + "\r")
            shown = self.serial.wait(until)
            self.assertTrue(shown.startswith("*" * len(text) + "\n"), shown)
            self.assertNotIn(password or "\0", shown)
        return shown.partition("\n")[2]

    def test_on_and_off(self) -> None:
        self.settings.put("smb.password", None)
        self.settings.put("smb.user", None)
        self.until(lambda: self.state()[0] == ABI["SHARE_OFF"])
        self.assertEqual(self.run_command("share"), "FTP: off. Turn it on: share on ftp\nSMB: off. Turn it on: share on smb\n")
        shown = self.turn_on("share on", "Анна", "тайна 77")
        self.assertRegex(shown, r'^FTP: on, port 21, name "Анна", in Explorer: ftp://[\d.]+\nSMB: on, port 445, name "Анна", in Explorer: \\\\[\d.]+\n$')
        self.assertEqual(self.settings.values["smb.password"], ("тайна 77".encode(), ABI["SETTINGS_SECRET"]))
        guest = Smb(self.net.ports[445], "анна", "тайна 77").tree("evo")
        self.addCleanup(guest.close)
        self.assertEqual(guest.get_file("ЧИТАЙ.TXT"), b"abc\r\n")
        ftp = ftplib.FTP(encoding="utf-8")
        self.addCleanup(ftp.close)
        ftp.connect("127.0.0.1", self.net.ports[21], 20)
        self.assertRegex(self.run_command("share"), r"FTP: .*\n  127\.0\.0\.1, connected for 0:00:0\d, no password yet\nSMB: .*\n  127\.0\.0\.1, connected for 0:00:0\d\n$")
        ftp.login("Анна", "тайна 77")
        self.assertEqual(self.run_command("share off smb"), "SMB: off, everyone is disconnected. The name and password are kept.\n")
        self.assertEqual(guest.socket.recv(1), b"")
        self.assertEqual({key: self.settings.text(key) for key in self.settings.values if key.startswith("smb.")}, {"smb.user": "Анна", "smb.password": "тайна 77", "smb.open": "no"})
        self.assertEqual(ftp.pwd(), "/")                                                 # вторую не тронули
        self.assertRegex(self.run_command("share on smb"), r'^SMB: on, port 445, name "Анна"')  # с прежними именем и паролем, без вопросов
        Smb(self.net.ports[445], "анна", "тайна 77").close()
        self.assertEqual(self.run_command("share forget smb"), "SMB: off, everyone is disconnected. The name and password are erased.\n")
        self.assertEqual([key for key in self.settings.values if key.startswith("smb.")], [])
        self.run_command("share off")
        self.assertEqual(self.run_command("share").count(": off."), 2)
        self.assertFalse([line for line in host.journal() if "тайна" in line])

    def test_one_and_mistakes(self) -> None:
        before = dict(self.settings.values)
        self.assertEqual(self.turn_on("share new smb", "Анна", "один", "два"), "The passwords differ. Nothing is changed.\n")
        self.assertIn("are needed", self.turn_on("share new smb", "Анна", ""))
        self.assertIn("are needed", self.turn_on("share new smb", "", "пароль"))
        self.run_command("share new", "Name: ")
        self.serial.type("\x03")
        self.serial.wait(PROMPT)
        for line in ("share on http", "share off http", "share maybe"):
            self.assertIn("Usage: share", self.run_command(line))
        self.assertEqual(self.settings.values, before)
        self.assertRegex(self.turn_on("share new smb", "Пётр", "новый"), r'^SMB: on, port 445, name "Пётр"')
        self.assertNotIn("ftp.user", self.settings.values)
        self.assertRaises(Status, Smb, self.net.ports[445], "Анна", "новый")
        Smb(self.net.ports[445], "пётр", "новый").close()

    def test_absent(self) -> None:
        self.ftp.stop()
        self.assertRegex(self.run_command("share"), r"^FTP: Failed: .*\nSMB: on, port 445")


if __name__ == "__main__":
    unittest.main()
