"""Команды run, programs, stop, rights, files и link: консоль и настоящие службы programs и files."""
import sys
import threading
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "programs")]

from stations import Station                                                             # noqa: E402
from winnet import Net                                                                  # noqa: E402
from fakes import Serial, Settings                                                                # noqa: E402
from test_programs import E, File, Module, ProgramsTest, host, images, program_file      # noqa: E402

PROMPT = "os31> "


class ConsoleApplicationsTest(ProgramsTest):
    def setUp(self) -> None:
        super().setUp()
        self.insert(images.make("fat32", {"GAMES": {"Hello.app": {"program.elf": File(program_file(version="1.2.3"))}, "My tool.app": {"program.elf": File(program_file("tool", rights=("files.write", "net"), more="about Handy thing\n"))}},
                                          "Spy.app": {"program.elf": File(program_file("spy", rights=("tls.trust",)))}, "Net.app": {"program.elf": File(program_file("n", needs=("net",)))},
                                          "New.app": {"program.elf": File(program_file(abi=99))}, "note.txt": File(b"note"), "Empty": {}}))
        self.serial, self.settings = Serial(), Settings()
        self.console = Module("console")
        self.serial.wait(PROMPT)

    def tearDown(self) -> None:
        for part in (self.console, self.serial, self.settings):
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
        question = '"tool" 1.2.3 wants to:\n  - change and delete any file on your disks\n  - use the network\nIt says about itself: Handy thing\n' \
                   "  1  the Internet and the home network\n  2  only the home network\n  3  no network\nHow far may it go? 1, 2 or 3 [1]: "
        start = 'run "/evo/GAMES/My tool.app" x'
        self.assertEqual(self.run_command(start, "[1]: ") + "[1]: ", question)
        self.assertEqual(self.run_command("2", "yes or no: "), "Allow this? ")
        self.assertEqual(self.run_command("no"), "Not started.\n")
        self.assertEqual(self.settings.text("net.access.tool"), None)                   # отказался — и правила нет
        self.run_command(start, "[1]: ")
        self.assertEqual(self.run_command("5", "[1]: "), "How far may it go? 1, 2 or 3 ")
        self.run_command("2", "yes or no: ")
        self.assertRegex(self.run_command("yes"), r"^Started, number \d+\.")
        self.assertEqual((self.last().rights, self.last().arguments), ("files.write net", "x"))
        self.assertRegex(self.run_command('run "/evo/GAMES/My tool.app"'), r"^Started")   # второй раз не спрашивает
        self.assertEqual(self.run_command("rights"), "  tool             files.write net\n")
        for line, shown in (("rights forget none", 'Nothing is allowed to "none". The list: rights\n'), ("rights forget", "Usage: rights, rights forget NAME\n"),
                            ("rights tool", "Usage: rights, rights forget NAME\n"), ("rights forget tool", '"tool" will ask again.\n')):
            self.assertEqual(self.run_command(line), shown)
        self.assertEqual(self.settings.text("net.access.tool"), "home")
        self.assertEqual(self.run_command(start, "[2]: "), question.replace("[1]: ", ""))   # предложено то, что выбрано раньше
        self.run_command("", "yes or no: ")
        self.run_command("no")
        self.assertEqual(self.settings.text("net.access.tool"), "home")

    def test_files_and_links(self) -> None:
        self.assertEqual(self.run_command("link /evo/play GAMES"), "Done.\n")
        self.assertEqual(self.run_command('link "/evo/My link" none'), "Done, but there is nothing at its target now.\n")
        shown = self.run_command("files /evo").splitlines()
        self.assertEqual(sorted((line.split()[0], line.split(None, 2)[2]) for line in shown), sorted([("folder", "GAMES"), ("folder", "Spy.app"), ("folder", "Net.app"), ("folder", "New.app"), ("4", "note.txt"), ("folder", "Empty"),
                                                                                                     ("link", "play -> GAMES"), ("link", "My link -> none")]))
        self.assertEqual([line.split(None, 2)[2] for line in shown],                    # папки, потом файлы, те и другие по алфавиту
                         ["Empty", "GAMES", "Net.app", "New.app", "Spy.app", "My link -> none", "note.txt", "play -> GAMES"])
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

    def test_get(self) -> None:
        site, net = Station(bytes(4000)), Net()
        self.addCleanup(site.stop)
        self.addCleanup(net.stop)

        def done(line: str) -> str:
            """Скачать и дождаться конца: `get` без слов говорит, чем кончилось."""
            self.assertEqual(self.run_command(line), "Downloading. How is it going: get. Stop it: get stop\n")
            end = time.monotonic() + 15
            while (shown := self.run_command("get")).startswith("Downloading now."):
                self.assertLess(time.monotonic(), end)
                time.sleep(0.05)
            return shown

        self.assertTrue(self.run_command("get").startswith("Usage: get LINK FOLDER."))
        song = bytes(range(256)) * 900
        link = site.file("/get?id=7", song, name="Песня.pt3")
        self.assertEqual(done(f"get {link} /evo/Empty/"), "Downloaded: /evo/Empty/Песня.pt3\n")
        self.assertEqual(self.app.get("/evo/Empty/Песня.pt3"), song)
        site.answers["/none"] = 404, {}, b""
        self.assertEqual(done(f"get {site.url('/none')} /evo/Empty"), "Failed: 127.0.0.1 has no such file.\n")
        go = threading.Event()
        self.addCleanup(go.set)
        site.answers["/slow"] = lambda _: (go.wait(20), (200, {}, song))[1]
        self.run_command(f"get {site.url('/slow')} /evo/Empty")
        self.assertIn("Another file", self.run_command(f"get {link} /evo/Empty"))
        self.assertEqual(self.run_command("get stop"), "Stopped. What has already come is removed.\n")
        end = time.monotonic() + 10
        while self.run_command("get") != "The last download was stopped.\n":
            self.assertLess(time.monotonic(), end)
        self.assertEqual(self.run_command("get stop"), "Nothing is being downloaded.\n")
        self.assertEqual(list(self.app.list("/evo/Empty")), ["Песня.pt3"])
        for line, shown in (("get song.mp3 /evo", '"song.mp3" is not a link. It begins with https:// or http://\n'), (f"get {link}", f"Into which folder? For example: get {link} /usb/Music\nThe disks: files\n"),
                            (f"get {link} /evo/none", "There is no folder /evo/none. The disks: files\n"), (f"get {link} /evo/note.txt", "/evo/note.txt is a file, not a folder.\n")):
            self.assertEqual(self.run_command(line), shown)

    def test_changed_while_asking(self) -> None:
        self.run_command('run "/evo/GAMES/My tool.app"', "[1]: ")
        self.run_command("3", "yes or no: ")
        self.app.put("/evo/GAMES/My tool.app/program.elf", program_file("tool", rights=("files.write", "net", "input")))
        self.assertEqual(self.run_command("yes"), "The application has just changed. Nothing is allowed; try again.\n")
        self.assertEqual((host.programs(), E["CHANGED"]), ([], -19))
        self.assertEqual(self.settings.text("net.access.tool"), None)                   # не разрешили — и правило прежнее


if __name__ == "__main__":
    unittest.main()
