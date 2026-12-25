"""Команды run, programs, stop, rights, files и link: консоль и настоящие службы programs и files."""
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "programs")]

from fakes import Serial                                                                # noqa: E402
from test_programs import E, File, Module, ProgramsTest, host, images, program_file      # noqa: E402

PROMPT = "os31> "


class ConsoleApplicationsTest(ProgramsTest):
    def setUp(self) -> None:
        super().setUp()
        self.insert(images.make("fat32", {"GAMES": {"Hello.app": {"program.elf": File(program_file(version="1.2.3"))}, "My tool.app": {"program.elf": File(program_file("tool", rights=("files.write", "net"), more="about Handy thing\n"))}},
                                          "Spy.app": {"program.elf": File(program_file("spy", rights=("tls.trust",)))}, "Net.app": {"program.elf": File(program_file("n", needs=("net",)))},
                                          "New.app": {"program.elf": File(program_file(abi=99))}, "note.txt": File(b"note"), "Empty": {}}))
        self.serial = Serial()
        self.console = Module("console")
        self.serial.wait(PROMPT)

    def tearDown(self) -> None:
        for part in (self.console, self.serial):
            part.stop()
        super().tearDown()

    def run_command(self, line: str, until: str = PROMPT) -> str:
        self.serial.type(line + "\r")
        self.serial.wait(line + "\n")
        return self.serial.wait(until)

    def test_run(self) -> None:
        self.assertEqual(self.run_command("programs"), "No applications are running. Start one: run PATH\n")
        shown = self.run_command("run /evo/GAMES/Hello.app level 5  fast")
        app = self.last()
        self.assertEqual(shown, f"Started, number {app.number}. Stop it: stop {app.number}\n")
        self.assertEqual((app.name, app.arguments), ("hello", "level 5  fast"))
        self.assertRegex(self.run_command("programs"), rf"^ +{app.number}  hello +1\.2\.3  memory \d+ KB, threads \d+, running for 0:00:0\d\n +/evo/GAMES/Hello\.app\n$")
        self.assertEqual(self.run_command(f"stop {app.number}"), "Stopped.\n")
        self.assertEqual((host.programs(), self.run_command("stop 9999")), ([], "No application has this number. The numbers: programs\n"))
        for line, shown in (("run", "Usage: run PATH, run \"PATH WITH SPACES\" ARGUMENTS\n"), ("stop", "Usage: stop NUMBER. The numbers: programs\n"), ("stop 5x", "Usage: stop NUMBER. The numbers: programs\n"),
                            ("run /evo/note.txt", "Failed: this is not an application of this OS, or it is damaged.\n"), ("run /evo/None.app", "Failed: not found.\n"),
                            ("run /evo/New.app", "Failed: it is made for a newer version of this OS.\n"), ("run /evo/Net.app", "Failed: it needs net 1.0, and this OS does not have it.\n"),
                            ("run /evo/Spy.app", "Failed: it asks for the right \"tls.trust\". The OS never gives it to applications.\n")):
            self.assertEqual(self.run_command(line), shown)

    def test_rights(self) -> None:
        self.assertEqual(self.run_command("rights"), "No application has asked for rights yet.\n")
        question = '"tool" 1.2.3 wants to:\n  - change and delete any file on your disks\n  - use the network and the Internet\nIt says about itself: Handy thing\nAllow this? '
        self.assertEqual(self.run_command('run "/evo/GAMES/My tool.app" x', "yes or no: "), question)
        self.assertEqual(self.run_command("no"), "Not started.\n")
        self.run_command('run "/evo/GAMES/My tool.app" x', "yes or no: ")
        self.assertRegex(self.run_command("yes"), r"^Started, number \d+\.")
        self.assertEqual((self.last().rights, self.last().arguments), ("files.write net", "x"))
        self.assertRegex(self.run_command('run "/evo/GAMES/My tool.app"'), r"^Started")   # второй раз не спрашивает
        self.assertEqual(self.run_command("rights"), "  1  tool             files.write net\n")
        for line, shown in (("rights forget 2", "No such number. The list: rights\n"), ("rights forget", "Usage: rights, rights forget NUMBER\n"), ("rights 1", "Usage: rights, rights forget NUMBER\n"),
                            ("rights forget 1", '"tool" will ask again.\n')):
            self.assertEqual(self.run_command(line), shown)
        self.assertEqual(self.run_command('run "/evo/GAMES/My tool.app"', "yes or no: "), question)
        self.run_command("no")

    def test_files_and_links(self) -> None:
        self.assertEqual(self.run_command("link /evo/play GAMES"), "Done.\n")
        self.assertEqual(self.run_command('link "/evo/My link" none'), "Done, but there is nothing at its target now.\n")
        shown = self.run_command("files /evo").splitlines()
        self.assertEqual(sorted((line.split()[0], line.split(None, 2)[2]) for line in shown), sorted([("folder", "GAMES"), ("folder", "Spy.app"), ("folder", "Net.app"), ("folder", "New.app"), ("4", "note.txt"), ("folder", "Empty"),
                                                                                                     ("link", "play -> GAMES"), ("link", "My link -> none")]))
        self.assertRegex(self.run_command("run /evo/play/Hello.app"), "^Started")
        self.assertEqual(self.last().bundle, "/evo/GAMES/Hello.app")
        self.assertRegex(self.run_command("files"), r"^ +folder +sys\n +folder +evo\n$")
        for line, shown in (("files /evo/Empty", "The folder is empty.\n"), ("files /evo/none", "Failed: not found.\n"), ("link /evo/play", "GAMES\n"), ("link /evo/note.txt", "This is not a link.\n"),
                            ("link /evo/none", "Failed: not found.\n"), ("link", "Usage: link NEW-PATH TARGET, link PATH: where it leads\n"), ("link /evo/play x", "Failed: this name is already in use.\n"),
                            ("link /sys/x /evo", "Failed: not allowed.\n"), ("unlink /evo/note.txt", "This is not a link, so it stays.\n"), ("unlink", "Usage: unlink PATH\n"),
                            ("unlink /evo/play", "The link is removed. What it led to stays.\n"), ('unlink "/evo/My link"', "The link is removed. What it led to stays.\n"), ("unlink /evo/play", "Failed: not found.\n")):
            self.assertEqual(self.run_command(line), shown, line)
        self.assertEqual(sorted(self.app.list("/evo/GAMES")), ["Hello.app", "My tool.app"])
        self.assertIn("link PATH TARGET", self.run_command("help"))

    def test_changed_while_asking(self) -> None:
        self.run_command('run "/evo/GAMES/My tool.app"', "yes or no: ")
        self.app.put("/evo/GAMES/My tool.app/program.elf", program_file("tool", rights=("files.write", "net", "input")))
        self.assertEqual(self.run_command("yes"), "The application has just changed. Nothing is allowed; try again.\n")
        self.assertEqual((host.programs(), E["CHANGED"]), ([], -19))


if __name__ == "__main__":
    unittest.main()
