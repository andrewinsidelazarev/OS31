"""Команда update: консоль и настоящая служба update, а копии ОС, сеть и сервер — из стенда tests/update."""
import re
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "update"), str(HERE.parent / "screen")]

from bench import S, Screen, U, Pc, UpdateTest, advance, host, make_release                     # noqa: E402
from fakes import Serial                                                                # noqa: E402
from host import Module                                                                 # noqa: E402
from nor import make_core                                                               # noqa: E402
import hashlib                                                                          # noqa: E402

PROMPT = "os31> "
FOLDER = "git.andrew-lazarev.com/andrewinsidelazarev/OS31/raw/branch/main/Release/"   # обычный сервер выпусков


class ConsoleUpdateTest(UpdateTest):
    def start(self) -> None:
        super().start()
        self.serial = Serial()
        self.console = Module("console")
        self.serial.wait(PROMPT)

    def stop(self) -> None:
        self.console.stop()
        self.serial.stop()
        super().stop()

    def run_command(self, line: str, until: str = PROMPT) -> str:
        self.serial.type(line + "\r")
        self.serial.wait(line + "\n")
        return self.serial.wait(until)

    def publish(self, version: str) -> None:
        release = make_release(version)
        self.web.pages[FOLDER + "latest.txt"] = 200, f"version {version}\nfile a.bin\nsize {len(release)}\nsha256 {hashlib.sha256(release).hexdigest()}\nnote Faster network\n".encode()
        self.web.pages[FOLDER + "a.bin"] = 200, release

    def test_state_and_usage(self) -> None:
        self.assertRegex(self.run_command("update"), r"^OS31 0\.2\.0, build [0-9A-F]{8}\.\n$")
        self.assertIn("Usage: update, update check", self.run_command("update everything"))
        self.assertIn("Usage: update lan", self.run_command("update lan maybe"))
        self.assertEqual(self.run_command("update back"), "There is no other version to return to.\n")
        self.assertRegex(self.run_command("help update"), r"update install +install it")

    def test_check(self) -> None:
        self.assertIn("Failed: no release is published on the server.", self.run_command("update check"))
        self.publish("0.1.0")
        self.assertIn("On the server: 0.1.0, 156 KB. You already have this version or a newer one.\nFaster network\n", self.run_command("update check"))
        self.publish("0.3.0")
        self.assertTrue(self.run_command("update check").endswith("On the server: 0.3.0, 156 KB.\nFaster network\nInstall it: update install\n"))

    def test_install_from_server_and_back(self) -> None:
        self.publish("0.3.0")
        self.run_command("update install", "Install it? (yes/no): ")
        self.assertEqual(self.run_command("no"), "")
        self.assertFalse(self.slots.log)
        self.run_command("update install", "Install it? (yes/no): ")
        self.run_command("yes", "Restarting into the new version. If it does not work, the previous one returns by itself.\n")
        self.wait_restart()
        self.reboot()
        self.assertIn("OS31 0.3.0, build", shown := self.run_command("update"))
        self.assertIn("On trial: within two minutes it either stays or the previous version returns.\nPrevious: 0.2.0, build", shown)
        self.assertEqual(self.run_command("update install /evo/a.bin"), "Failed: busy, try again later.\n")
        self.pass_trial()
        self.assertRegex(self.run_command("update"), r"^OS31 0\.3\.0, build \w+\.\nPrevious: 0\.2\.0, build \w+\. Return to it: update back\nLast update: 0\.3\.0, successful\.\n$")
        self.assertRegex(self.run_command("update back", "(yes/no): "), r"^Return to 0\.2\.0, build \w+\? $")
        self.run_command("yes", "Restarting into")
        self.wait_restart()
        self.reboot()
        self.reboot("CRASH")
        self.assertRegex(self.run_command("update"), r"The other copy, 0\.2\.0, did not pass its trial\.\nLast update: 0\.2\.0 did not pass the trial, the previous version is back\. Reason: it crashed\.\n$")

    def test_install_from_file(self) -> None:
        self.assertEqual(self.run_command("update install /evo/a b.bin"), "Failed: no such file.\nThe OS stays as it was.\n")
        self.files.files["/evo/a b.bin"] = make_release(modules=199000)[:-1]            # пробел в имени; файл не весь
        shown = self.run_command("update install /evo/a b.bin")
        self.assertTrue(shown.endswith("Failed: the file ends too early.\nThe OS stays as it was.\n"), shown)

    def test_core(self) -> None:
        mine, other, screen = make_core(1, 300_000), make_core(2, 300_000), Screen()
        self.files.files["/sys/SYSTEM31/TANG/os_core.bin"], screen.slot = mine, other
        self.parts.append(screen)
        self.reboot()
        self.assertIn("\nTang has another OS core, not the one of this OS. Write it: update core\n", self.run_command("update"))
        self.run_command("update core", "Write the core? (yes/no): ")
        self.assertEqual((self.run_command("no"), screen.asked), ("", 0))
        self.run_command("update core", "Write the core? (yes/no): ")
        self.assertIn("Done: the new core of Tang works.\n", self.run_command("yes"))
        self.assertEqual(screen.image, mine)
        self.assertIn("\nThe OS core in Tang is the one of this OS.\n", self.run_command("update"))
        self.assertEqual(self.run_command("update core"), "The OS core in Tang is the one of this OS already.\n")

    def test_lan(self) -> None:
        self.assertEqual(self.run_command("update lan"), "Access from computers of the home network is off. Turn it on: update lan on\n")
        code = lambda: re.search(r"\n  ([A-Z2-9]{4}(?:-[A-Z2-9]{4}){3})\n", self.run_command(command))[1]      # noqa: E731
        command = "update lan on"
        first = code()
        command = "update lan"
        self.assertEqual(code(), first)
        command = "update lan new"
        self.assertNotEqual(second := code(), first)
        self.assertIn("update.code = (secret)", self.run_command("settings update"))
        pc = Pc(self.port())
        self.assertEqual(pc.order(make_release(), second.replace("-", "")), "send")
        pc.close()
        self.wait(lambda s: s["phase"] == U["IDLE"])
        self.assertIn("is off", self.run_command("update lan off"))
