"""Журнал на случай, когда прочитать его некому: служба lastlog первые минуты кладёт его конец в файл на плате — вскоре после
каждой новой строки и раз в полминуты, — а консоль показывает. Хранятся записи нескольких последних включений."""
import struct
import sys
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host")]

import host                                                                             # noqa: E402
from fakes import Files, Serial, Settings                                               # noqa: E402
from host import ABI, Module, Service                                                   # noqa: E402

PROMPT = "os31> "
PATHS = [f"/sys/journal{number}.txt" for number in range(1, 9)]
PATH = PATHS[0]
QUIET, BEAT, LIMIT = 3000, 30000, 20                                                             # когда служба сохраняет, мс после её запуска
LINES = [b"I (%d) boot: line %d\n" % (i, i) for i in range(1500)]                       # журнал длиннее, чем сохраняется


class Journal(Service):
    """Драйвер journal: отдаёт готовый текст."""

    def __init__(self, text: bytes) -> None:
        self.text, self.reads = text, []
        super().__init__("journal", "journal", self.answer)

    def answer(self, request, data):
        at = min(request.arg[0], len(self.text))
        part = self.text[at:at + request.out_size]
        self.reads.append((at, request.out_size))
        return 0, (at + len(part), 7, len(self.text)), part


class Evo(Service):
    """Служба evo: только номер сеанса. Ноль — Evo не соединялась."""

    def __init__(self, session: int) -> None:
        self.session = session
        super().__init__("evo", "evo", lambda request, data: (0, (self.session, 0, 1, 0), b""))


class Net(Service):
    """Служба net: один адаптер, с адресом или без."""

    def __init__(self, online: bool) -> None:
        self.online = online
        super().__init__("net", "net", self.answer)

    def answer(self, request, data):
        if request.code != ABI["NET_INFO"] or request.arg[0]:
            return ABI["OS_E_NOT_FOUND"], (), b""
        flags = ABI["NET_LINK"] | (ABI["NET_ONLINE"] if self.online else 0)
        return 0, (), struct.pack("<24s33s7sI20s3I", b"link.wifi", b"os31", b"", flags, b"", 0, 0, 0)


class Disk(Files):
    """Том в памяти, который умеет ещё стирать и переименовывать файлы."""

    def answer(self, request, data):
        if request.code == ABI["FILES_REMOVE"]:
            return (0, (), b"") if self.files.pop(data.decode(), None) is not None else (ABI["OS_E_NOT_FOUND"], (), b"")
        if request.code == ABI["FILES_RENAME"] and data.decode().split("\0")[0] not in self.files:
            return ABI["OS_E_NOT_FOUND"], (), b""
        if request.code == ABI["FILES_SYNC"]:
            return 0, (), b""
        return super().answer(request, data)


class ConsoleJournalTest(unittest.TestCase):
    def start(self, session: int = 0, online: bool = False, **files: bytes) -> None:
        self.disk, self.net, self.serial = Disk(**files), Net(online), Serial()
        self.parts = [self.disk, self.net, Journal(b"".join(LINES)), Evo(session), Settings(), self.serial]
        self.parts += [Module("lastlog"), Module("console")]
        self.serial.wait(PROMPT)

    def tearDown(self) -> None:
        for part in reversed(self.parts):
            part.stop()

    def run_command(self, line: str) -> str:
        self.serial.type(line + "\r")
        self.serial.wait(line + "\n")
        return self.serial.wait(PROMPT)

    def next_beat(self) -> None:
        """Служба сперва выжидает QUIET, потом до срока смотрит, нет ли новых строк: время двигаем в два шага."""
        host.advance(QUIET)
        time.sleep(0.1)
        host.advance(BEAT)

    def saved(self, wait: float = 3) -> bytes | None:
        """Дождаться записи и забрать её: появится ли следующая, видно сразу."""
        end = time.monotonic() + wait
        while time.monotonic() < end and (not self.disk.files.get(PATH) or self.disk.open_files):
            time.sleep(0.02)
        return None if self.disk.open_files else self.disk.files.pop(PATH, None)

    def test_saved_after_new_lines_and_by_time(self) -> None:
        self.start()
        self.assertEqual(self.run_command("journal"), "Nothing is saved.\n")
        host.advance(QUIET)
        text = self.saved()
        self.assertIsNotNone(text)
        head, _, body = text.partition(b"\n")
        self.assertRegex(head.decode(), r"^Saved \d+ ms after the OS start, Evo absent, network off, journal 7, bytes \d+ to %d\.$" % len(b"".join(LINES)))
        kept = body.splitlines(keepends=True)
        self.assertEqual(kept, LINES[-len(kept):])                                      # конец журнала, и первая строка — целая
        self.assertTrue(16 * 1024 - 40 < len(body) <= 16 * 1024)
        host.advance(QUIET)
        self.assertIsNone(self.saved(1.2))                                              # ничего нового — и писать нечего
        self.parts[2].text += b"I (9) evo: something new\n"
        self.assertTrue(self.saved().endswith(b"something new\n"))
        self.next_beat()                                                                # новых строк нет, но срок вышел
        self.assertIsNotNone(self.saved())

    def test_not_forever(self) -> None:
        self.start()
        count = 0
        for _ in range(LIMIT + 5):
            self.next_beat()
            count += self.saved(1) is not None
        self.assertEqual(count, LIMIT)

    def test_state_is_told(self) -> None:
        self.start(session=3, online=True)
        host.advance(QUIET)
        self.assertIn(b"Evo connected, network on", self.saved())

    def test_last_ones_are_kept(self) -> None:
        old = {path: b"old %d\nmore\n" % number for number, path in enumerate(PATHS, 1)}
        self.start(**old)
        host.advance(QUIET)
        self.serial.type("\r")
        end = time.monotonic() + 3
        while time.monotonic() < end and (self.disk.files.get(PATH, b"old").startswith(b"old") or self.disk.open_files):
            time.sleep(0.02)
        self.assertEqual([self.disk.files[path] for path in PATHS[1:]], [b"old %d\nmore\n" % number for number in range(1, 8)])
        host.advance(BEAT + QUIET)                                                      # то же включение — прежние больше не сдвигаются
        time.sleep(0.5)
        self.assertEqual(self.disk.files[PATHS[1]], b"old 1\nmore\n")
        self.serial.wait(PROMPT)
        self.assertRegex(self.run_command("journal"), r"^  1  Saved .*\n  2  old 1\n(  \d  old \d\n){5}  8  old 7\nThe newest is 1\. Read one: journal NUMBER\n$")
        self.assertEqual(self.run_command("journal 3"), "old 2\nmore\n")
        self.assertEqual(self.run_command("journal forget"), "Done.\n")
        self.assertEqual((self.disk.files, self.run_command("journal"), self.run_command("journal forget")), ({}, "Nothing is saved.\n", "Done.\n"))
        self.assertEqual(self.run_command("journal 1"), "No such record. The list: journal\n")
        self.assertTrue(self.run_command("journal x").startswith("journal: what is saved;"))
        self.assertEqual(self.run_command("journal save"), "Saved.\n")                 # по команде, не дожидаясь срока
        self.assertEqual(list(self.disk.files), [PATH])
        self.assertIn("line 1499\n", self.run_command("journal 1"))


if __name__ == "__main__":
    unittest.main()
