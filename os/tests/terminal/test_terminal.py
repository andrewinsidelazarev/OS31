"""Консоль на текстовом экране Evo — когда экрана ОС нет: настоящие службы terminal и console, а Evo и клавиатура — заменители.

Окно на экране ОС проверяет tests/screen."""
import re
import struct
import sys
import threading
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host")]

import host                                                                             # noqa: E402
from fakes import Files, Serial, Settings                                               # noqa: E402
from host import ABI, Module, Service                                                   # noqa: E402

PROMPT = "os31>"
KEYS = {"F1": 58, "\t": 43, "\r": 40, "\b": 42, "up": 82, "down": 81, "left": 80, "right": 79, "pgup": 75, "pgdn": 78, " ": 44, "esc": 41, "win": 227, "menu": 101,
        "home": 74, "delete": 76, "end": 77, "insert": 73, "shift": 225} | {f"f{n}": 57 + n for n in range(1, 13)}
WHITE, CYAN, GREEN, RED, YELLOW, BRIGHT = 7, 5, 4, 2, 6, 8


class Evo(Service):
    """Служба evo и экран Evo за ней: исполняет шаги приказа TEXT так же, как OS.SPG (evo/z80/os_text.asm)."""

    def __init__(self, session: int = 1, version: int = 2, tang=None, boot: int = 0, refuses: int = 0) -> None:
        self.refuses = refuses                                                          # столько раз не отдаст монитор
        self.tang, self.silent = tang, False                                            # tang — у кого монитор; silent — не отвечает
        self.session, self.version, self.boot, self.watchers = session, version, boot, []    # boot — с чего загрузилась: EVO_SD…
        self.open, self.top, self.orders, self.fail = False, 0, [], 0
        self.letters = [bytearray(128) for _ in range(64)]
        self.colours = [bytearray(128) for _ in range(64)]
        self.changed = threading.Condition()
        super().__init__("evo", "evo", self.answer)

    def reset(self, session: int, version: int = 2) -> None:
        """Evo сбросили (session = 0 — выключили): текстового экрана на ней больше нет."""
        with self.changed:
            self.session, self.version, self.open = session, version, False
        if self.tang and self.tang.monitor:                                             # M_SEL упал: ПЛИС уходит в TS-Config
            self.tang.monitor = False
            self.tang.reload(1)
        for port in self.watchers:
            self.post(port, ABI["EVO_CHANGED"], session, self.boot)

    def answer(self, request, data):
        if request.code == ABI["EVO_WATCH"]:
            self.watchers.append(request.passed)
            return 0, (), b""
        if request.code == ABI["EVO_STATE"]:
            return 0, (self.session, self.boot, self.version, 0), b""
        assert request.code == ABI["EVO_ORDER"], (request.code, request.arg)
        if self.silent:
            return ABI["OS_E_IO"], (ABI["EVO_E_TIMEOUT"],), b""
        if request.arg[0] == ABI["EVO_ORDER_SCREEN"]:
            if request.arg[1] != self.session:
                return ABI["OS_E_IO"], (ABI["EVO_E_SESSION"],), b""
            if self.refuses and data[0]:
                self.refuses -= 1
                return ABI["OS_E_IO"], (ABI["EVO_E_TIMEOUT"],), b""
            if self.tang.monitor and not data[0]:
                self.tang.reload(1)
            self.tang.monitor, self.handed = bool(data[0]), time.monotonic()
            return 0, (), b""
        assert request.arg[0] == ABI["EVO_ORDER_TEXT"], request.arg
        if self.tang and self.tang.monitor:                                             # агент монитор у Tang не отбирает: тот приказ, что был в пути, безвреден
            assert time.monotonic() - self.handed < 1, "экран уже давно у Tang, а текст всё идёт на Evo"
            return 0, (), b""
        assert self.version >= 2, "старая OS.SPG этого приказа не знает"
        with self.changed:
            if self.fail:
                self.fail -= 1
                return ABI["OS_E_IO"], (ABI["EVO_E_TIMEOUT"],), b""
            if request.arg[1] != self.session:
                return ABI["OS_E_IO"], (ABI["EVO_E_SESSION"],), b""
            assert 0 < len(data) <= 1000
            self.orders.append(data)
            self.steps(data)
            self.changed.notify_all()
        return 0, (), b""

    def steps(self, data: bytes) -> None:
        at = 0
        while at < len(data):
            if data[at] == 0:
                self.open, self.top = True, 0
                self.letters = [bytearray(b" " * 128) for _ in range(64)]
                self.colours = [bytearray([data[at + 1]] * 128) for _ in range(64)]
                at += 2
                continue
            assert self.open, "экран не включён"
            if data[at] == 2:
                assert data[at + 1] < 64
                self.top = data[at + 1]
                at += 2
                continue
            assert data[at] == 1
            row, column, colour, count = data[at + 1:at + 5]
            text = data[at + 5:at + 5 + count]
            assert row < 64 and count and column + count <= 80 and len(text) == count
            self.letters[row][column:column + count] = text
            self.colours[row][column:column + count] = bytes([colour]) * count
            at += 5 + count

    def rows(self) -> list[str]:
        """Что видит человек: 30 строк без пробелов в конце."""
        with self.changed:
            return [self.letters[(self.top + i) % 64][:80].decode("cp866").rstrip() for i in range(30)]

    def colour(self, row: int, column: int) -> int:
        return self.colours[(self.top + row) % 64][column]

    def wait(self, condition, timeout: float = 5) -> list[str]:
        """Дождаться экрана, для которого condition(строки) верно; строка — «есть такая строка»."""
        test = (lambda rows: condition in rows) if isinstance(condition, str) else condition
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            rows = self.rows()
            if self.open and test(rows):
                return rows
            time.sleep(0.02)
        raise AssertionError("не дождались; на экране:\n" + "\n".join(self.rows()))


class Keyboard(Service):
    """Служба input: только раздаёт нажатия."""

    def __init__(self) -> None:
        self.ports, self.watchers, self.buttons, self.language, self.asked = [], [], 0, 0, []
        self.locks = ABI["INPUT_LIGHT_NUM"]                                              # что включено у клавиатуры: Num Lock
        super().__init__("input", "input", self.answer)

    def answer(self, request, data):
        if request.code == ABI["INPUT_DEVICES"]:                                        # 1 — клавиатура, 2 — мышь
            kinds = [(1, ABI["INPUT_KEYBOARD"], 0), (2, ABI["INPUT_MOUSE"], 0)]
            return (0, kinds[request.arg[0]], b"device") if request.arg[0] < 2 else (ABI["OS_E_NOT_FOUND"], (), b"")
        if request.code == ABI["INPUT_LANGUAGE"]:
            if request.arg[0] == 1:
                self.asked.append(request.arg[1])
                self.speak(request.arg[1])
            if request.arg[0] == 2:
                self.speak(1 - self.language)
            return 0, (self.language,), [b"en", b"ru", b"it", b"de", b"uk"][self.language]
        if request.code == ABI["INPUT_LAYOUTS"]:                                        # первый по порядку — русский
            names = [(2, b"en\0English"), (1, b"ru\0Russian")]
            i = request.arg[0]
            return (0, (i, names[i][0]), names[i][1]) if i < 2 else (ABI["OS_E_NOT_FOUND"], (), b"")
        if request.code == ABI["INPUT_LOCKS"]:                                          # клавиатура номер 1 и что у неё включено
            return 0, (1, self.locks), b""
        if request.code == ABI["INPUT_WATCH"]:                                          # только о языке и устройствах; права не нужны
            self.watchers.append(request.passed)
            return 0, (), b""
        assert request.code == ABI["INPUT_LISTEN"]
        if host.host().host_has_right(self.pointer, request.token, b"input") != 1:                                     # как у настоящей службы
            return ABI["OS_E_DENIED"], (), b""
        self.ports.append(request.passed)
        return 0, (), b""

    def lock(self, locks: int) -> None:
        """Переключили Caps Lock или Num Lock."""
        self.locks = locks
        self.tell(ABI["INPUT_EV_LOCKS"], 1, locks)

    def speak(self, language: int) -> None:
        """Сменить язык ввода."""
        self.language = language
        self.tell(ABI["INPUT_EV_LANGUAGE"], 0, language)

    def tell(self, code: int, *arg) -> None:
        news = (ABI["INPUT_EV_LANGUAGE"], ABI["INPUT_EV_ATTACHED"], ABI["INPUT_EV_DETACHED"], ABI["INPUT_EV_LOCKS"])
        for port in [*self.ports, *(self.watchers if code in news else ())]:
            while self.post(port, code, *arg) == ABI["OS_E_FULL"]:
                time.sleep(0.002)                                                       # очередь порта полна: настоящая служба тоже ждёт

    def move(self, dx: int = 0, dy: int = 0, buttons: int | None = None, wheel: int = 0) -> None:
        self.buttons = self.buttons if buttons is None else buttons
        self.tell(ABI["INPUT_EV_MOUSE"], 2, dx & 0xFFFF | (dy & 0xFFFF) << 16, wheel & 0xFFFF | self.buttons << 16, 0)

    def place(self, x: int, y: int, buttons: int = 0, size: tuple = (1280, 720)) -> None:
        """Мышь, которая называет место сама: сенсорный экран или компьютер из сети."""
        self.buttons = buttons
        x, y = (-(-value * 65536 // whole) for value, whole in zip((x, y), size))
        self.tell(ABI["INPUT_EV_PLACE"], 3, x | y << 16, buttons << 16, 0)

    def press(self, key: str, flags: int = 0) -> None:
        code = KEYS.get(key) or (4 + ord(key.lower()) - 97 if key.isascii() and key.isalpha() else 30)
        sign = ord(key) if len(key) == 1 and key >= " " else 0
        for down in (ABI["INPUT_PRESSED"], 0):
            self.tell(ABI["INPUT_EV_KEY"], 1, code | flags | down, sign, 0)

    def type(self, text: str) -> None:
        for key in text:
            self.press(key)


class TerminalTest(unittest.TestCase):
    line = None                                                                         # связь, по которой печатает say()

    def start(self, **evo) -> None:
        self.evo, self.keyboard = Evo(**evo), Keyboard()
        self.files = Files()
        self.parts = [self.evo, self.keyboard, Settings(), self.files, Serial(), Module("clipboard"), Module("terminal"), Module("console")]

    def tearDown(self) -> None:
        if self.line:
            self.line[0].stop()
        for part in reversed(self.parts):
            part.stop()

    def to_console(self) -> list[str]:
        return self.evo.wait(PROMPT)

    def say(self, text: str) -> None:
        """Напечатать текст, как если бы его печатала консоль."""
        self.line = self.line or self.other()
        self.line[0].call(self.line[1], ABI["SERIAL_WRITE"], data=text.encode())

    def other(self) -> tuple:
        client = host.Client("console", host.SERVICE)
        return client, client.open("serial.screen")

    def test_first_lines(self) -> None:
        self.start()
        rows = self.to_console()
        self.assertEqual(rows[:2], ["OS31", "ESP32-S31 found"])
        self.assertEqual(self.evo.colour(0, 0), WHITE | BRIGHT)

    def test_commands_from_the_keyboard(self) -> None:
        self.start()
        self.to_console()
        self.keyboard.type("journal x")
        self.evo.wait(PROMPT + " journal x")
        self.keyboard.press("\r")
        rows = self.evo.wait(lambda rows: rows[-1:] == [""] and [r for r in rows if r][-1] == PROMPT and any("journal NUMBER: read it" in r for r in rows))
        self.assertTrue(any(r.startswith("journal: what is saved; journal NUMBER: read it") for r in rows))
        self.keyboard.press("up")                                                       # прошлая команда
        self.evo.wait(lambda rows: rows.count(PROMPT + " journal x") == 2)
        for _ in range(2):
            self.keyboard.press("\b")
        self.evo.wait(PROMPT + " journal")
        other = host.Client("program", host.PROGRAM)
        link = other.open("clipboard")
        copied = lambda: other.call(link, ABI["CLIPBOARD_GET"], ABI["CLIPBOARD_TEXT"], room=8192)[1].decode()      # noqa: E731
        other.call(link, ABI["CLIPBOARD_PUT"], ABI["CLIPBOARD_TEXT"], data=b"before")
        self.keyboard.press("c", ABI["INPUT_CTRL"])
        end = time.monotonic() + 5
        while PROMPT + " journal" not in copied():
            self.assertLess(time.monotonic(), end, copied())
            time.sleep(.02)
        self.keyboard.type("X")
        self.evo.wait(PROMPT + " journalX")
        self.keyboard.press("esc")
        self.evo.wait(lambda rows: [r for r in rows if r][-1] == PROMPT)
        # Буфер обмена — общий для программ.
        other.call(link, ABI["CLIPBOARD_PUT"], ABI["CLIPBOARD_TEXT"], data="memory\n".encode())
        self.keyboard.press("v", ABI["INPUT_CTRL"])
        self.evo.wait(PROMPT + " memory")                                               # перевод строки не вставился: команда ждёт Enter
        for _ in "memory":
            self.keyboard.press("\b")
        self.evo.wait(lambda rows: [r for r in rows if r][-1] == PROMPT)
        self.keyboard.tell(ABI["INPUT_EV_KEY"], 1, ABI["INPUT_KEY_INSERT"] | ABI["INPUT_CTRL"] | ABI["INPUT_PRESSED"], 0, 0)   # Ctrl+Insert — экран в буфер
        end = time.monotonic() + 5
        while "journalX" not in copied():
            self.assertLess(time.monotonic(), end, copied())
            time.sleep(0.05)
        other.stop()
        self.keyboard.type("jurnal")                                                   # пропустили букву: стрелками назад и вставить
        self.evo.wait(PROMPT + " jurnal")
        for _ in range(5):
            self.keyboard.press("left")
        self.keyboard.type("o")
        self.evo.wait(PROMPT + " journal")
        self.keyboard.press("right")
        self.keyboard.type("X")
        self.evo.wait(PROMPT + " jouXrnal")

    def test_copy_during_pending_restart(self) -> None:
        self.start()
        self.to_console()
        calls = []

        def guard(request, data):
            if request.code != ABI["FILES_GUARD"]:
                return self.files.answer(request, data)
            calls.append(request.arg[0])
            return 0, (), struct.pack("<6I24s32s", 14, ABI["FILES_BUSY_SURFACE"], 530, 37, 1, 1, b"checkdisk", b"evo-nemo1")

        self.files.handle = guard
        self.keyboard.type("reboot\r")
        self.evo.wait(">")
        self.keyboard.type("wait\r")
        waiting = "Waiting. Esc cancels the pending command."
        self.evo.wait(waiting)
        other = host.Client("program", host.PROGRAM)
        self.addCleanup(other.stop)
        link = other.open("clipboard")
        other.call(link, ABI["CLIPBOARD_PUT"], ABI["CLIPBOARD_TEXT"], data=b"before")
        self.keyboard.press("c", ABI["INPUT_CTRL"])
        end = time.monotonic() + 4
        while waiting not in other.call(link, ABI["CLIPBOARD_GET"], ABI["CLIPBOARD_TEXT"], room=8192)[1].decode():
            self.assertLess(time.monotonic(), end)
            time.sleep(.02)
        time.sleep(.4)
        self.assertNotIn("Cancelled.", self.evo.rows())
        self.keyboard.press("esc")
        self.evo.wait("Cancelled.")
        self.assertEqual(set(calls), {ABI["FILES_GUARD_LOOK"]})

    def test_cursor(self) -> None:
        self.start()
        self.to_console()
        self.keyboard.type("ab")
        rows = self.evo.wait(PROMPT + " ab")
        row = rows.index(PROMPT + " ab")
        at = len(PROMPT + " ab")
        self.evo.wait(lambda _: self.evo.colour(row, at) == WHITE << 4)                 # курсор — клетка с переставленными цветами
        self.assertEqual([self.evo.colour(row, column) for column in (at - 3, at - 2, at - 1, at + 1)], [WHITE] * 4)
        self.keyboard.press("\b")
        self.evo.wait(lambda _: self.evo.colour(row, at - 1) == WHITE << 4 and self.evo.colour(row, at) == WHITE)

    def test_long_line_wraps_and_comes_back(self) -> None:
        self.start()
        self.to_console()
        text = "".join(chr(97 + i % 26) for i in range(100))
        self.keyboard.type(text)
        first = 80 - len(PROMPT + " ")                                                  # столько знаков входит в первую строку
        rows = self.evo.wait(lambda rows: text[first:] in rows)
        self.assertIn(PROMPT + " " + text[:first], rows)
        for _ in range(30):
            self.keyboard.press("\b")
        rows = self.evo.wait(PROMPT + " " + text[:70])
        self.assertEqual([r for r in rows if r][-1], PROMPT + " " + text[:70])

    def alone(self) -> None:
        """Без службы console: печатает сама проверка."""
        self.evo, self.keyboard = Evo(), Keyboard()
        self.parts = [self.evo, self.keyboard, Module("terminal")]
        self.evo.wait(lambda rows: any(r.startswith("Press F1") for r in rows))

    def test_words_are_not_torn(self) -> None:
        self.alone()
        time_ = "    3.1  "                                                             # 9 знаков времени, дальше — текст
        self.say(time_ + "word " * 20 + "end\n" + time_ + "x" * 75 + "\n" + time_ + "y" * 71 + " z\n" + time_ + "q" * 70 + " \n" + time_ + "last\n")
        rows = self.evo.wait(time_ + "last")
        indent = " " * 9
        at = rows.index(time_ + "last") - 7
        self.assertEqual(rows[at:at + 8], [time_ + ("word " * 14).rstrip(), indent + "word " * 6 + "end", time_ + "x" * 71, indent + "xxxx",
                                           time_ + "y" * 71, indent + "z", time_ + "q" * 70, time_ + "last"])

    def test_scroll(self) -> None:
        self.alone()
        name = lambda i: f"line {i}"                                                    # noqa: E731
        self.say("".join(name(i) + "\n" for i in range(1, 121)))
        rows = self.evo.wait(lambda rows: rows[-2] == name(120))
        self.assertEqual(rows, [name(i) for i in range(92, 121)] + [""])
        self.keyboard.press("pgup")
        self.evo.wait(lambda rows: rows == [name(i) for i in range(77, 107)])
        for _ in range(5):
            self.keyboard.press("pgup")
        self.evo.wait(lambda rows: rows == [name(i) for i in range(59, 89)])            # дальше строк уже нет
        for _ in range(5):
            self.keyboard.press("pgdn")
        self.evo.wait(lambda rows: rows[-2] == name(120))
        self.keyboard.press("pgup")
        self.evo.wait(lambda rows: rows[0] == name(77))
        self.say("news\n")                                                              # пришло новое — экран снова внизу
        self.evo.wait(lambda rows: "news" in rows)

    def test_evo_reset(self) -> None:
        self.start()
        self.to_console()
        self.keyboard.type("half a comm")
        self.evo.wait(PROMPT + " half a comm")
        self.evo.reset(0)
        self.keyboard.type("nobody sees")
        time.sleep(0.2)
        self.evo.reset(2)
        rows = self.to_console()
        self.assertEqual(rows[0], "OS31")
        self.assertFalse(any("half" in row or "nobody" in row for row in self.evo.rows()))

    def test_old_agent_is_left_alone(self) -> None:
        self.start(version=1)                                                           # assert в Evo.answer: приказа TEXT быть не должно
        time.sleep(0.6)
        self.assertEqual(self.evo.orders, [])
        self.evo.reset(5, version=3)
        self.to_console()

    def test_lost_order_is_drawn_again(self) -> None:
        self.start()
        self.to_console()
        with self.evo.changed:
            self.evo.fail = 1
        self.keyboard.type("ab")
        self.evo.wait(PROMPT + " ab")
        self.assertEqual(self.evo.rows()[0], "OS31")

    def test_much_text(self) -> None:
        self.start()
        self.to_console()
        self.keyboard.press("F1")
        rows = self.evo.wait(lambda rows: PROMPT in rows and any(r.startswith("memory ") for r in rows))
        self.assertTrue(any(r.startswith("run PATH") for r in rows))                   # вся справка видна сразу
        self.assertTrue(any(re.match(r"memory +free memory$", r) for r in rows))
        self.assertLess(sum(len(o) for o in self.evo.orders), 40000)


if __name__ == "__main__":
    unittest.main()
