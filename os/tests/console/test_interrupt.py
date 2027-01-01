"""Перезапуск и прерывание работы. Реальные console и files, вызовы slots записываем."""
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "files")]

from bench import App, E, F, FilesTest, WRITE, images                                  # noqa: E402
from audit_support import finish, poll                                                 # noqa: E402
from fakes import Serial, Settings                                                     # noqa: E402
from host import ABI, Module, Service                                                  # noqa: E402


PROMPT, PATH = "os31> ", "/evo-nemo1"


class InterruptTest(FilesTest):
    def setUp(self):
        super().setUp()
        self.disk = self.insert(images.make("exfat", {"data.bin": bytes(3000)}, blocks=16384), PATH[1:])
        self.serial, self.orders = Serial(), []
        slots = Service("slots", "slots", lambda req, data: (self.orders.append(req.code), (0, (), b""))[1])
        self.checker = App("files files.write", "checkdisk")
        settings = Settings()
        self.processes.extend([Module("console"), self.serial, settings, slots, self.checker])
        self.serial.wait(PROMPT)
        self.disk.set(delay_ms=15)

    def surface(self):
        return self.checker.path("AUDIT_START", PATH, F["AUDIT_SURFACE"])[0][0]

    def warn(self, cmd="reboot"):
        self.serial.type(cmd + "\r")
        notice = self.serial.wait("\n> ", 5)
        self.assertIn("would interrupt work", notice)
        self.assertIn("(PID ", notice)
        self.assertIn(PATH, notice)
        self.assertEqual(self.orders, [])
        return notice

    def test_wait_then_restart(self):
        handle, _ = self.app.open_file(PATH + "/data.bin", WRITE)
        notice = self.warn("restart")
        self.assertIn("File open for writing", notice)
        self.assertNotIn("stop to end", notice)
        self.serial.type("wait\r")
        self.serial.wait("Esc cancels")
        time.sleep(.28)
        self.assertEqual(self.orders, [])
        self.app.close_file(handle)
        self.assertIn("Restarting the OS", self.serial.wait(PROMPT))
        self.assertEqual(self.orders, [ABI["SLOTS_RESTART"]])

    def test_escape_while_waiting_preserves_the_scan(self):
        token = self.surface()
        self.assertIn("Surface test", self.warn())
        self.serial.type("wait\r")
        self.serial.wait("Esc cancels")
        self.serial.type("\x03\x1b[A")
        time.sleep(.4)
        self.assertNotIn("Cancelled", self.serial.screen)
        self.serial.type("\x1b")
        self.assertIn("Cancelled", self.serial.wait(PROMPT, 3))
        self.assertFalse(poll(self.checker, token, PATH).done)
        self.assertEqual(self.orders, [])
        self.checker.path("AUDIT_CANCEL", PATH, token)
        self.assertEqual(finish(self.checker, token, PATH).status, E["STOPPED"])

    def test_stop_only_the_selected_operation(self):
        token = self.surface()
        notice = self.warn()
        self.assertIn("checkdisk", notice)
        self.assertIn("stop to end", notice)
        self.checker.path("AUDIT_CANCEL", PATH, token)
        self.assertEqual(finish(self.checker, token, PATH).status, E["STOPPED"])
        current = self.surface()
        self.serial.type("stop\r")
        self.assertIn("checkdisk", self.serial.wait("\n> ", 3))
        self.assertFalse(poll(self.checker, current, PATH).done)
        self.assertEqual(self.orders, [])
        self.serial.type("stop\r")
        self.assertIn("Restarting the OS", self.serial.wait(PROMPT, 5))
        self.assertEqual(finish(self.checker, current, PATH).status, E["STOPPED"])
        self.assertEqual(self.orders, [ABI["SLOTS_RESTART"]])
        self.assertEqual(self.disk.counts()["writes"], 0)

    def test_no_stop_for_write_and_no_pasted_answer(self):
        handle, _ = self.app.open_file(PATH + "/data.bin", WRITE)
        self.warn()
        self.serial.type("stop\r")
        self.assertIn("Cancelled", self.serial.wait(PROMPT))
        self.serial.type("reboot\rwait\r")
        self.assertIn("Cancelled", self.serial.wait(PROMPT, 3))
        self.app.close_file(handle)
        self.assertEqual(self.orders, [])
