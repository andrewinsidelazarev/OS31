"""Экран ОС: настоящие службы screen, terminal и console, а Tang, Evo и клавиатура — заменители."""
import random
import re
import struct
import sys
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "terminal"), str(HERE)]

import host                                                                             # noqa: E402
from fakes import Clock, Files, Serial, Settings                                               # noqa: E402
from host import ABI, Module                                                            # noqa: E402
from tang import OS_CORE, TS, Tang                                                      # noqa: E402
from test_terminal import PROMPT, Evo, Keyboard                                         # noqa: E402


class ScreenTest(unittest.TestCase):
    parts: list = []

    def start(self, console: bool = True, evo: dict | None = None, settings: dict | None = None, **tang) -> None:
        self.tang = Tang(**tang)
        self.evo, self.keyboard, self.settings = Evo(tang=self.tang, **(evo or {})), Keyboard(), Settings(**(settings or {}))
        self.parts = [self.tang, self.evo, self.keyboard, self.settings, Files(), Serial(), Module("screen")]
        if console:
            self.parts += [Module("terminal"), Module("console")]

    def tearDown(self) -> None:
        for part in reversed(self.parts):
            part.stop()

    def wait(self, condition, timeout: float = 8) -> list[str]:
        test = (lambda lines: condition in lines) if isinstance(condition, str) else condition
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            lines = self.tang.lines()
            if test(lines):
                return lines
            time.sleep(0.02)
        self.fail("не дождались; на экране:\n" + "\n".join(self.tang.lines()) + "\nна Evo:\n" + "\n".join(self.evo.rows()))

    def test_boot_to_the_console(self) -> None:
        found = "Tang found, 20.0 MHz; loading the OS core"
        self.start(loads=600)                                                           # ядро грузится, пока строки загрузки не дойдут до Evo
        self.evo.wait(lambda rows: found in rows and self.tang.dark_until > time.monotonic())
        self.tang.dark_until = 0
        lines = self.wait(PROMPT)
        self.assertEqual(lines[:2], ["Console", "OS31"])
        self.assertEqual((self.tang.core, self.tang.booted, self.tang.monitor), (OS_CORE, 1, True))
        self.assertFalse(self.tang.error)
        # На экране Evo — только строки загрузки; консоли там нет.
        # «Ищу Tang» здесь живёт миллисекунды: нашлась раньше, чем строку успели написать, — её и не будет.
        rows = [r for r in self.evo.rows() if r]
        self.assertEqual([r for r in rows if r != "looking for Tang"], ["OS31", "ESP32-S31 found", found])
        self.assertIn(rows.index("looking for Tang") if "looking for Tang" in rows else 2, (2,))

    def test_typing_goes_to_the_window(self) -> None:
        self.start()
        self.wait(PROMPT)
        self.keyboard.type("hеlp")                                                      # «е» — русская
        self.wait(PROMPT + " hеlp")
        for _ in range(3):
            self.keyboard.press("\b")
        self.wait(PROMPT + " h")
        self.keyboard.type("elp\r")
        lines = self.wait(lambda lines: any(r.startswith("memory ") for r in lines) and lines[-2:-1] == [PROMPT])
        self.assertEqual(lines[1], "OS31")                                          # вся справка видна вместе с началом
        self.assertTrue(lines[-1].startswith("F1: commands"))                           # внизу всегда подсказка
        self.assertTrue(lines[-1].endswith("Page Up, Page Down: scroll"))               # уехавшего нет
        self.keyboard.type("help\r")
        lines = self.wait(lambda lines: "more lines above" in lines[-1] and lines[-2] == PROMPT)
        self.assertEqual(len(lines), 32)                                                # заголовок, тридцать строк и подсказка
        hidden = int(re.search(r"Page Up: (\d+) more", lines[-1])[1])
        self.keyboard.press("pgup")
        lines = self.wait(lambda lines: lines[-2] != PROMPT and "below" in lines[-1])
        above, below = map(int, re.search(r"Page Up: (\d+) above   Page Down: (\d+) below", lines[-1]).groups())
        self.assertEqual(above + below, hidden)
        for _ in range(3):
            self.keyboard.press("pgup")
        self.wait(lambda lines: lines[1] == "OS31")                                 # до самого начала
        for _ in range(4):
            self.keyboard.press("pgdn")
        self.wait(lambda lines: lines[-2] == PROMPT)
        self.assertFalse(self.tang.error)

    def test_evo_reset_gives_tang_back(self) -> None:
        self.start()
        self.wait(PROMPT)
        self.keyboard.type("half")
        self.wait(PROMPT + " half")
        self.evo.reset(0)                                                               # M_SEL упал — ПЛИС сама ушла в TS-Config
        time.sleep(1.5)
        self.assertEqual((self.tang.core, self.tang.booted), (TS, 1))                   # на Evo может быть WC: Tang не трогаем
        self.keyboard.type("nobody")
        time.sleep(0.7)                                                                 # пусть буквы дойдут: после перезапуска это был бы уже новый ввод
        self.evo.reset(2)
        lines = self.wait(PROMPT)
        self.assertEqual(self.tang.booted, 2)
        self.assertFalse(any("half" in r or "nobody" in r for r in lines))

    def test_reset_noticed_before_the_session_ends(self) -> None:
        self.start()
        self.wait(PROMPT)
        self.evo.silent = True                                                          # Evo сбросили, а сеанс ещё числится
        self.tang.monitor = False
        self.tang.reload(TS)
        time.sleep(2.5)
        self.assertEqual((self.tang.core, self.tang.booted), (TS, 1))
        self.evo.silent = False
        self.evo.reset(3)
        self.wait(PROMPT)

    def no_screen(self, text: str, **tang) -> None:
        """Экрана ОС нет: сказано почему, а консоль открылась на экране Evo."""
        self.start(**tang)
        rows = self.evo.wait(PROMPT, timeout=25)
        self.assertIn(text, rows)
        self.keyboard.type("journal x\r")
        self.evo.wait(PROMPT + " journal x")

    def test_no_power(self) -> None:
        self.no_screen("Tang is not found: no power", powered=False)

    def torn(self, wire: str, why: str) -> None:
        """Без этого провода служба говорит, какой вывод проверить."""
        self.start(console=False, torn=wire)
        line = "Tang is not found: " + why
        self.assertLessEqual(len(line), 79)                                             # помещается в строку экрана Evo
        self.state(line)

    def test_no_contact_power(self) -> None: self.torn("irq", "no contact on module pins: 47")
    def test_no_contact_cs(self) -> None: self.torn("cs", "no contact on module pins: 2")
    def test_no_contact_clock(self) -> None: self.torn("sck", "no contact on module pins: 4")
    def test_no_contact_io0(self) -> None: self.torn("io0", "no contact on module pins: 3")
    def test_no_contact_io1(self) -> None: self.torn("io1", "no contact on module pins: 6")
    def test_no_contact_io2(self) -> None: self.torn("io2", "no contact on module pins: 5")
    def test_no_contact_io3(self) -> None: self.torn("io3", "no contact on module pins: 59")
    def test_no_core(self) -> None: self.torn("core", "the wires have contact, but its core does not answer")

    def state(self, line: str, timeout: float = 8) -> None:
        """Дождаться, что служба экрана скажет эту строку."""
        client = host.Client("program", host.PROGRAM)
        desk, end, said = client.open("screen"), time.monotonic() + timeout, ""
        while said != line and time.monotonic() < end:
            time.sleep(0.05)
            said = client.call(desk, ABI["SCREEN_STATE"], room=96)[1].decode()
        client.stop()
        self.assertEqual(said, line)

    def test_tang_answers_late(self) -> None:
        self.start(torn="sck")
        self.evo.wait(PROMPT, timeout=25)                                               # консоль уже на экране Evo
        time.sleep(1.5)
        self.assertEqual(self.tang.booted, 0)
        self.tang.torn = ""                                                             # ПЛИС загрузилась
        self.wait(PROMPT)                                                               # Evo никто не сбрасывал, а экран поднялся
        self.assertEqual((self.tang.core, self.tang.booted, self.tang.monitor), (OS_CORE, 1, True))

    def test_another_core_leaves(self) -> None:
        self.start(core=2)
        self.evo.wait(PROMPT, timeout=25)
        self.tang.reload(TS)
        self.wait(PROMPT)
        self.assertEqual((self.tang.core, self.tang.booted), (OS_CORE, 1))

    def test_tang_leaves_by_itself(self) -> None:
        self.start()
        self.wait(PROMPT)
        time.sleep(10.5)                                                                # проработал долго
        self.tang.reload(TS)                                                            # а Evo на месте, сеанс тот же
        self.wait(lambda lines: PROMPT in lines and self.tang.booted == 2, timeout=15)
        self.assertEqual(self.tang.core, OS_CORE)

    def test_empty_slot(self) -> None:
        self.no_screen("the OS screen is not started: no OS core in slot 4", slot4=b"")
        self.assertEqual((self.tang.core, self.tang.booted), (TS, 0))

    def test_another_core(self) -> None:
        self.no_screen("Tang found, but another core is running (02010146)", core=2)

    def test_bl616_refuses(self) -> None:
        self.no_screen("the OS screen is not started: BL616 refused to load the OS core", bl616=1)

    def test_core_does_not_start(self) -> None:
        self.no_screen("the OS screen is not started: the OS core did not start", boots=False)

    def test_core_is_already_running(self) -> None:                                     # перезапустилась только ESP
        self.start(core=OS_CORE)
        self.wait(PROMPT)
        self.assertEqual(self.tang.booted, 0)

    def test_noise_on_the_line(self) -> None:
        self.start(console=True)
        self.wait(PROMPT)
        self.tang.noise = 0.01                                                          # в сто раз хуже, чем на плате
        self.keyboard.type("help\r" * 10)
        self.wait(lambda lines: lines[-2:-1] == [PROMPT] and any(r.startswith("memory ") for r in lines), timeout=12)
        self.assertFalse(self.tang.error or self.tang.overflow)

    def test_accelerator_stops(self) -> None:
        self.start()
        self.wait(PROMPT)
        self.keyboard.type("typed")
        self.wait(PROMPT + " typed")
        self.tang.error = True
        time.sleep(0.1)
        lines = self.wait(lambda lines: not self.tang.error and PROMPT + " typed" in lines)  # набранное не пропало
        self.assertEqual(lines[:2], ["Console", "OS31"])
        self.keyboard.type("x")
        self.wait(PROMPT + " typedx")
        self.assertEqual(self.tang.booted, 1)

    def test_size_and_rate(self) -> None:
        self.start(settings={"screen_size": "95"})
        self.wait(PROMPT)
        self.assertEqual(self.tang.mode, 0b011)
        self.fits(1216, 684)
        self.settings.put("screen.size", "90")
        self.settings.put("screen.hz", "50")
        end = time.monotonic() + 3
        while self.tang.mode != 0b100 and time.monotonic() < end:
            time.sleep(0.02)
        self.assertEqual(self.tang.mode, 0b100)
        self.wait(lambda _: self.tang.flipped and self.tang.flipped.width == 1152)
        self.wait(PROMPT)
        self.fits(1152, 648)
        self.keyboard.press("F1")                                                       # и в самом маленьком окне справка видна вся
        lines = self.wait(lambda lines: any(r.startswith("memory ") for r in lines) and lines[-2:-1] == [PROMPT])
        self.assertTrue(any(r.startswith("run PATH") for r in lines))
        self.fits(1152, 648)
        self.settings.put("screen.size", None)
        self.wait(lambda _: self.tang.flipped and self.tang.flipped.width == 1280)
        self.wait(lambda lines: lines[-2:-1] == [PROMPT] and "OS31" in lines)      # на большом экране видно и начало
        self.fits(1280, 720)

    def fits(self, width: int, height: int) -> None:
        """Кадр — ровно с рабочую область ядра, и ни одна буква за неё не выходит."""
        with self.tang.lock:
            frame = self.tang.flipped
            self.assertEqual((frame.width, frame.height), (width, height))
            self.assertLessEqual(max(x for x, _ in frame.letters) + 11, width)
            self.assertLessEqual(max(y for _, y in frame.letters) + 21, height)
            self.assertGreater(min(x for x, _ in frame.letters), 0)


class Hand:
    """Рука с мышью: знает, как служба пересчитывает сдвиги, и поэтому попадает точно, куда велят."""

    def __init__(self, keyboard: Keyboard, width: int = 1280, height: int = 720) -> None:
        self.keyboard, self.limit = keyboard, (width, height)
        self.at, self.rest = [width // 2, height // 2], [0, 0]

    def to(self, x: int, y: int) -> None:
        while self.at != [x, y]:
            counts = []
            for i, goal in enumerate((x, y)):
                left = goal - self.at[i]
                n = 0 if not left else int(left / 2) if abs(left) >= 18 else (1 if left > 0 else -1)
                size = abs(n)
                whole = n * (3 if size <= 3 else 5 if size <= 8 else 8) * 5 + self.rest[i]
                self.rest[i] = whole - int(whole / 20) * 20
                self.at[i] = min(max(self.at[i] + int(whole / 20), 0), self.limit[i] - 1)
                counts.append(n)
            self.keyboard.move(*counts)

    def press(self, button: int = 1) -> None:
        self.keyboard.move(buttons=self.keyboard.buttons | button)

    def release(self) -> None:
        self.keyboard.move(buttons=0)

    def click(self, x: int, y: int, button: int = 1) -> None:
        self.to(x, y)
        self.press(button)
        self.release()

    def drag(self, x: int, y: int, to_x: int, to_y: int) -> None:
        self.to(x, y)
        self.press()
        self.to(to_x, to_y)
        self.release()


class WindowTest(unittest.TestCase):
    """Окна без терминала: клиент — сама проверка."""

    def setUp(self) -> None:
        self.tang = Tang(core=OS_CORE)
        self.settings, self.keyboard = Settings(), Keyboard()
        self.hand = Hand(self.keyboard)
        self.parts = [self.tang, Evo(tang=self.tang), self.settings, self.keyboard, Module("screen")]
        self.client = host.Client("program", host.PROGRAM)
        self.desk = self.client.open("screen")
        end = time.monotonic() + 8
        while self.client.call(self.desk, ABI["SCREEN_STATE"], room=96)[0][0] != ABI["SCREEN_READY"]:
            self.assertLess(time.monotonic(), end)
            time.sleep(0.02)

    def tearDown(self) -> None:
        self.client.stop()
        for part in reversed(self.parts):
            part.stop()

    def open(self, width: int, height: int, title: str, client=None) -> int:
        client, desk = client or (self.client, self.desk)
        return client.call(desk, ABI["SCREEN_OPEN"], width, height, data=title.encode())[0][0]

    @staticmethod
    def text(x: int, y: int, text: str, font: int = 0, color: int = 0xFFFFFF) -> bytes:
        raw = text.encode()
        raw += b" " * (-len(raw) % 4)
        return struct.pack("<HHhhHHI", 16 + len(raw), ABI["SCREEN_TEXT"], x, y, font, len(raw), color) + raw

    @staticmethod
    def fill(x: int, y: int, w: int, h: int, color: int) -> bytes:
        return struct.pack("<HHhhHHI", 16, ABI["SCREEN_FILL"], x, y, w, h, color)

    def draw(self, window: int, steps: bytes) -> None:
        self.client.call(self.desk, ABI["SCREEN_DRAW"], window, data=steps)

    def refused(self, *args, **more) -> str:
        with self.assertRaises(host.OsError) as caught:
            self.client.call(self.desk, *args, **more)
        return host.ERRORS[caught.exception.status]

    def see(self, *shown: str, hidden=(), timeout: float = 4) -> list[str]:
        """Дождаться, пока на мониторе будет всё из shown и ничего из hidden."""
        end = time.monotonic() + timeout
        while True:
            lines = self.tang.lines()
            if all(any(s in r for r in lines) for s in shown) and not any(s in r for r in lines for s in hidden):
                break
            self.assertLess(time.monotonic(), end, lines)
            time.sleep(0.01)
        self.assertFalse(self.tang.error or self.tang.overflow, self.tang.failure)
        return lines

    def test_windows_cover_each_other(self) -> None:
        low, high = self.open(400, 200, "Нижнее"), self.open(300, 100, "Верхнее")
        self.draw(low, self.text(0, 0, "левый край") + self.text(180, 100, "под верхним"))
        self.draw(high, self.text(0, 40, "сверху"))
        self.see("Нижнее", "Верхнее", "левый край", "сверху", hidden=["под верхним"])
        self.client.call(self.desk, ABI["SCREEN_CLOSE"], high)                          # закрыли — открылось то, что под ним
        self.see("Нижнее", "левый край", "под верхним", hidden=["Верхнее", "сверху"])

    def test_client_leaves(self) -> None:
        other = host.Client("other", host.PROGRAM)
        self.open(300, 100, "Чужое", (other, other.open("screen")))
        self.see("Чужое")
        self.assertEqual(self.refused(ABI["SCREEN_CLOSE"], 1), "OS_E_BAD_VALUE")         # чужого окна не закрыть
        self.assertEqual(self.refused(ABI["SCREEN_DRAW"], 1, data=self.fill(0, 0, 9, 9, 0)), "OS_E_BAD_VALUE")
        other.stop()
        self.see(hidden=["Чужое"])

    def test_wrong_calls(self) -> None:
        window = self.open(200, 100, "Окно")
        good = self.fill(-50, -50, 60000, 60000, 0x123456) + self.text(-300, -300, "мимо") + self.text(190, 90, "край" * 200)
        self.draw(window, good)                                                         # за край окна — можно, там просто не видно
        whole = self.text(0, 0, "текст")
        for steps in (whole[:-4], whole[:3], b"\0" * 16, struct.pack("<HHI", 8, 1, 0), whole[:2] + b"\x09\0" + whole[4:], self.text(0, 0, "а", font=5),
                      whole[:10] + b"\xff\xff" + whole[12:]):
            self.assertEqual(self.refused(ABI["SCREEN_DRAW"], window, data=steps), "OS_E_BAD_VALUE", steps)
        self.assertEqual(self.refused(ABI["SCREEN_DRAW"], window, data=b"\0" * (ABI["SCREEN_STEPS"] + 4)), "OS_E_TOO_BIG")
        for size in ((0, 10), (10, 0), (1280, 100), (100, 720), (0xFFFFFFFF, 0xFFFFFFFF)):
            self.assertEqual(self.refused(ABI["SCREEN_OPEN"], *size, data=b"x"), "OS_E_BAD_VALUE")
        self.assertEqual(self.refused(ABI["SCREEN_FONT"], 5), "OS_E_BAD_VALUE")
        self.assertFalse(self.tang.error, self.tang.failure)

    def test_limits(self) -> None:
        windows = []
        while True:                                                                     # память Tang кончается раньше, чем места в списке
            try:
                windows.append(self.open(1200, 600, f"Окно {len(windows)}"))
            except host.OsError as error:
                self.assertEqual(error.status, ABI["OS_E_NO_MEMORY"])
                break
        self.assertEqual(len(windows), 2)
        self.see()
        self.client.call(self.desk, ABI["SCREEN_CLOSE"], windows[1])                    # место освободилось — и пригодилось
        self.open(1200, 600, "Снова")
        for _ in range(6):
            self.open(8, 8, "мало")
        self.assertEqual(self.refused(ABI["SCREEN_OPEN"], 8, 8, data=b"x"), "OS_E_FULL")
        self.assertFalse(self.tang.error, self.tang.failure)
        places = sorted((s.base, s.base + s.stride * s.height) for n, s in self.tang.surfaces.items() if n != 3)  # 3 — рабочая, для выгрузки таблиц
        self.assertTrue(all(a[1] <= b[0] or a[0] == b[0] for a, b in zip(places, places[1:])), places)


    # ---- Мышь и клавиши ----

    def events(self, code: int, timeout: float = 0.3) -> list:
        """События с этим кодом, которые уже пришли; остальные остаются в self.got."""
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if got := self.client.receive(self.port, timeout=20):
                self.got.append((got[0].code, list(got[0].arg)))
                end = min(end, time.monotonic() + 0.08)
        found = [arg for c, arg in self.got if c == code]
        self.got = [(c, arg) for c, arg in self.got if c != code]
        return found

    def listen(self, width: int, height: int, title: str, flag: int = 0) -> int:
        """Окно, события которого приходят проверке."""
        if not hasattr(self, "port"):
            self.port, self.got = self.client.port(), []
        return self.client.call(self.desk, ABI["SCREEN_OPEN"], width, height, flag, data=title.encode(), give=self.port)[0][0]

    def place(self, title: str) -> tuple[int, int]:
        """Где на экране начинается этот текст, когда всё уже нарисовано."""
        self.see(title)
        self.tang.settle()
        return self.tang.where(title)

    def test_pointer(self) -> None:
        self.assertIsNone(self.tang.arrow)                                              # мышь не трогали — указателя нет
        shown = lambda: self.tang.arrow                                                 # noqa: E731
        for x, y in ((100, 100), (0, 0), (1279, 719), (3, 700), (640, 360)):
            self.hand.to(x, y)
            end = time.monotonic() + 3
            while shown() != (x - 4, y - 2, 0):                                         # показывает он острием, а не углом картинки
                self.assertLess(time.monotonic(), end, (shown(), x, y))
                time.sleep(0.005)
        self.assertFalse(self.tang.error, self.tang.failure)

    def test_moving_and_closing_with_the_mouse(self) -> None:
        window = self.listen(300, 200, "Письмо")
        self.draw(window, self.text(10, 10, "текст"))
        self.open(300, 200, "Другое")
        x, y = self.place("Письмо")
        self.hand.drag(x + 4, y - 4, x + 4 - 300, y - 4 + 150)                          # взяли за заголовок: окно поднялось и поехало
        end = time.monotonic() + 3
        while self.place("Письмо") != (x - 300, y + 150):
            self.assertLess(time.monotonic(), end, self.place("Письмо"))
            time.sleep(0.01)
        self.see("Другое", "Письмо", "текст")
        self.assertEqual([a[1] for a in self.events(ABI["SCREEN_EV_FOCUS"])], [1, 0, 1])
        self.hand.drag(x - 296, y + 146, 1279, 719)                                     # за край уводится, но заголовок остаётся на виду
        x, y = self.place("Письмо")
        self.assertTrue(x < 1240 and y < 720, (x, y))
        self.hand.drag(x + 4, y - 4, 700, 300)
        x, y = self.place("Письмо")
        self.assertEqual(self.events(ABI["SCREEN_EV_CLOSE"]), [])
        self.hand.to(x + 285, y - 5)                                                    # крестик: нажали, увели, отпустили — передумали
        self.hand.press()
        self.hand.to(x + 200, y + 60)
        self.hand.release()
        self.assertEqual(self.events(ABI["SCREEN_EV_CLOSE"]), [])
        self.hand.click(x + 285, y - 5)
        self.assertEqual(self.events(ABI["SCREEN_EV_CLOSE"]), [[window, 0, 0, 0]])
        self.see("Письмо")                                                              # закрывает программа, а не служба
        x, y = self.place("Другое")
        self.hand.click(x + 285, y - 5)                                                 # а у кого нет порта, того закрываем сами
        self.see("Письмо", hidden=["Другое"])

    def test_mouse_and_keys_go_to_the_window(self) -> None:
        window = self.listen(300, 200, "Письмо")
        x, y = self.place("Письмо")
        left, top = x - 14 + 8, y - 15 - (32 - 2 - 20) // 2 + 32                        # угол картинки
        self.hand.to(left + 50, top + 60)
        self.events(ABI["SCREEN_EV_MOUSE"])
        self.hand.press()
        self.hand.to(left - 40, top + 60)                                               # с нажатой кнопкой события идут и из-за края
        self.hand.release()
        events = self.events(ABI["SCREEN_EV_MOUSE"])
        first, last = events[0], events[-1]
        self.assertEqual((first[1], first[2]), (50 | 60 << 16, 1 | 1 << 8))
        self.assertEqual((last[1], last[2]), (-40 & 0xFFFF | 60 << 16, 1 << 8))
        self.assertEqual(len(self.events(ABI["SCREEN_EV_LEFT"])), 1)
        self.hand.to(left + 5, top + 5)
        self.events(ABI["SCREEN_EV_MOUSE"])
        self.keyboard.move(wheel=-2)
        self.assertEqual([a[2] for a in self.events(ABI["SCREEN_EV_MOUSE"])], [0xFAFE0000])   # два щелчка к себе — шесть строк вниз
        self.hand.click(left + 5, top + 5, button=2)                                    # правая кнопка — оболочке
        self.assertEqual(self.events(ABI["SCREEN_EV_MOUSE"]), [])
        self.keyboard.press("a")
        self.assertEqual([a[1] for a in self.events(ABI["SCREEN_EV_KEY"])], [4 | ABI["INPUT_PRESSED"], 4])
        self.open(200, 100, "Впереди")
        self.events(ABI["SCREEN_EV_FOCUS"])
        self.keyboard.press("a")
        self.assertEqual(self.events(ABI["SCREEN_EV_KEY"]), [])
        self.keyboard.press("\t", ABI["INPUT_ALT"])                                     # Alt + Tab
        self.keyboard.press("a")
        self.assertEqual([a[1] & 255 for a in self.events(ABI["SCREEN_EV_KEY"])], [4, 4])

    # ---- Привычки человека ----

    def wheel(self) -> tuple[int, int]:
        """Щелчки и строки из последнего события."""
        self.keyboard.move(wheel=1)
        word = self.events(ABI["SCREEN_EV_MOUSE"])[-1][2]
        return tuple(b - 256 if b > 127 else b for b in (word >> 16 & 255, word >> 24))

    def test_wheel(self) -> None:
        self.listen(300, 200, "Письмо")
        self.hand.to(640, 380)
        self.assertEqual(self.wheel(), (1, 3))
        self.settings.put("screen.wheel", "reverse")
        self.settings.put("screen.wheel.lines", "10")
        time.sleep(0.1)
        self.assertEqual(self.wheel(), (-1, -10))
        self.settings.put("screen.wheel.lines", "1000")                                 # такого не бывает — обычное
        time.sleep(0.1)
        self.assertEqual(self.wheel(), (-1, -3))

    def test_left_hand(self) -> None:
        self.listen(300, 200, "Письмо")
        self.hand.to(640, 380)
        self.settings.put("screen.buttons", "left")
        time.sleep(0.1)
        self.events(ABI["SCREEN_EV_MOUSE"])
        self.keyboard.move(buttons=2)                                                   # у левши главная — правая
        self.keyboard.move(buttons=0)
        self.assertEqual([a[2] for a in self.events(ABI["SCREEN_EV_MOUSE"])], [0x101, 0x100])

    def clicks(self, *times: int, step: int = 0) -> list[bool]:
        """Щёлкнуть в эти мгновения: какие нажатия оказались вторыми из двойного щелчка."""
        for i, at in enumerate(times):
            if step and i: self.keyboard.move(dx=step)
            for buttons in (1, 0):
                self.keyboard.tell(ABI["INPUT_EV_MOUSE"], 2, 0, buttons << 16, at)
        return [bool(a[2] & ABI["SCREEN_DOUBLE"]) for a in self.events(ABI["SCREEN_EV_MOUSE"]) if a[2] & 0x101 == 0x101]

    def test_double_click(self) -> None:
        self.listen(300, 200, "Письмо")
        self.hand.to(640, 380)
        self.events(ABI["SCREEN_EV_MOUSE"])
        self.assertEqual(self.clicks(1000, 1400, 1600, 1900, 5000, 5600), [False, True, False, True, False, False])
        self.assertEqual(self.clicks(9000, 9100, step=20), [False, False])              # второй щелчок — в другом месте
        self.settings.put("screen.doubleclick", "900")
        time.sleep(0.1)
        self.assertEqual(self.clicks(20000, 20800, 30000, 31000), [False, True, False, False])

    def test_no_acceleration(self) -> None:
        self.hand.to(100, 100)
        self.settings.put("screen.mouse.accel", "no")
        where = None
        while where is None or where != self.tang.arrow:                                # прежние движения доехали до конца
            where = self.tang.arrow
            time.sleep(0.2)
            self.tang.settle()
        left, top, _ = where
        self.keyboard.move(dx=100, dy=4)                                                # обычная скорость: на 5/4 точки за шаг мыши
        self.wait_arrow(left + 125, top + 5, near=1)                                    # точка — на долю, оставшуюся от прежних движений

    def wait_arrow(self, *place, near: int = 0) -> None:
        end = time.monotonic() + 3
        while self.tang.arrow is None or any(abs(a - b) > near for a, b in zip(self.tang.arrow, place)):
            self.assertLess(time.monotonic(), end, (self.tang.arrow, place))
            time.sleep(0.005)
        self.assertFalse(self.tang.error, self.tang.failure)

    def test_pointer_size_and_color(self) -> None:
        self.hand.to(100, 100)
        self.wait_arrow(96, 98)
        self.settings.put("screen.pointer.size", "3")
        self.wait_arrow(92, 96)                                                         # остриё — на том же месте
        self.assertEqual(self.tang.arrow_size, (48, 48))
        self.settings.put("screen.pointer", "color")
        self.settings.put("screen.pointer.size", "2")
        self.wait_arrow(94, 97)
        self.assertEqual(self.tang.arrow_size, (36, 36))
        self.hand.to(1279, 719)
        self.wait_arrow(1273, 716)

    def look(self) -> int:
        return self.client.call(self.desk, ABI["SCREEN_LOOK"])[0][0]

    def test_theme(self) -> None:
        port = self.client.port()
        self.client.call(self.desk, ABI["SCREEN_WATCH"], give=port)
        self.assertEqual(self.look(), 0)
        for theme, light in (("light", 1), ("dark", 0)):
            self.settings.put("screen.theme", theme)
            self.assertEqual(self.client.receive(port, timeout=2000)[0].code, ABI["SCREEN_CHANGED"])
            self.assertEqual(self.look(), light)
        noon = 1798200000 // 86400 * 86400 + 12 * 3600
        clock = Clock(noon)
        self.parts.append(clock)
        self.settings.put("screen.theme", "auto")                                       # днём светлая, ночью тёмная
        self.assertEqual(self.client.receive(port, timeout=2000)[0].code, ABI["SCREEN_CHANGED"])
        self.assertEqual(self.look(), 1)
        clock.set(noon + 9 * 3600)
        self.assertEqual(self.client.receive(port, timeout=2000)[0].code, ABI["SCREEN_CHANGED"])
        self.assertEqual(self.look(), 0)

    def test_nobody_is_here(self) -> None:
        window = self.listen(300, 200, "Письмо")
        self.draw(window, self.text(10, 10, "текст"))
        self.hand.to(640, 380)
        self.see("Письмо", "текст")
        self.settings.put("screen.idle", "1")
        self.see(hidden=["Письмо", "текст"])                                            # картинка погасла
        self.assertIsNone(self.tang.arrow)
        self.events(ABI["SCREEN_EV_KEY"])
        self.settings.put("screen.idle", "0")
        self.keyboard.tell(ABI["INPUT_EV_KEY"], 1, 4 | ABI["INPUT_PRESSED"], ord("a"), 0)  # это нажатие только зажигает её
        self.see("Письмо", "текст")
        self.assertIsNotNone(self.tang.arrow)
        self.assertEqual(self.events(ABI["SCREEN_EV_KEY"]), [])

    def test_language_of_each_window(self) -> None:
        self.settings.put("screen.language", "window")
        time.sleep(0.1)
        first = self.open(300, 200, "Первое")
        time.sleep(0.1)
        self.keyboard.speak(0)
        time.sleep(0.1)
        self.keyboard.asked.clear()
        second = self.open(300, 200, "Второе")                                          # в новом — первый по порядку
        self.shell()
        for window in (first, second, first):
            time.sleep(0.1)
            self.shell_client.call(self.shell_desk, ABI["SCREEN_RAISE"], window)
        time.sleep(0.1)
        self.assertEqual(self.keyboard.asked, [1, 0, 1, 0])

    # ---- Листы и этажи ----

    def shell(self) -> None:
        """Проверка становится оболочкой."""
        self.shell_client = host.Client("shell", host.SERVICE, "screen.shell")
        self.addCleanup(self.shell_client.stop)
        self.shell_desk = self.shell_client.open("screen")
        self.shell_port = self.shell_client.port()
        self.shell_client.call(self.shell_desk, ABI["SCREEN_SHELL"], give=self.shell_port)

    def told(self, code: int, timeout: float = 1) -> list:
        """Первое событие оболочке с этим кодом."""
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if (got := self.shell_client.receive(self.shell_port, timeout=50)) and got[0].code == code:
                return list(got[0].arg)
        return []

    def sheet(self, floor: int, x: int, y: int, w: int, h: int, steps: bytes) -> int:
        number = self.shell_client.call(self.shell_desk, ABI["SCREEN_SHEET"], floor & 0xFFFFFFFF, x | y << 16, w | h << 16, give=self.shell_port)[0][0]
        self.show(number, x, y, w, h, steps)
        return number

    def show(self, number: int, x: int, y: int, w: int, h: int, steps: bytes) -> None:
        self.shell_client.call(self.shell_desk, ABI["SCREEN_SHOW"], number, x | y << 16, w | h << 16, data=steps)

    @staticmethod
    def box(x: int, y: int, w: int, h: int, color: int, radius: int = 0) -> bytes:
        return struct.pack("<HHhhHHIHHHH", 24, ABI["SCREEN_BOX"], x, y, w, h, color, radius, 0, 0, 0)

    def test_floors(self) -> None:
        self.shell()
        window = self.open(400, 200, "Окно")
        self.draw(window, self.text(150, 80, "в окне"))
        x, y = self.place("в окне")
        under = self.sheet(-1, x - 60, y - 40, 200, 80, self.text(60, 20, "нижний"))
        self.see("в окне", hidden=["нижний"])
        over = self.sheet(1, x - 60, y - 40, 200, 80, self.box(0, 0, 200, 80, 0xFF202020) + self.text(20, 20, "верхний"))
        self.see("верхний", hidden=["в окне", "нижний"])
        self.show(over, x - 60, y + 200, 200, 30, self.text(20, 5, "уехал"))
        self.see("уехал", "в окне", hidden=["верхний", "нижний"])
        self.client.call(self.desk, ABI["SCREEN_CLOSE"], window)
        self.see("уехал", "нижний", hidden=["в окне"])
        self.assertEqual(self.refused(ABI["SCREEN_SHEET"], 1, 0, 10 | 10 << 16), "OS_E_DENIED")  # программам листов не дают
        self.shell_client.call(self.shell_desk, ABI["SCREEN_CLOSE"], under)
        self.see("уехал", hidden=["нижний"])
        self.shell_client.stop()                                                        # оболочки не стало — и листов тоже
        self.see(hidden=["уехал"])

    def test_picture_sheet(self) -> None:
        self.shell()
        call = lambda code, *args, **more: self.shell_client.call(self.shell_desk, ABI[code], *args, **more)  # noqa: E731
        number = call("SCREEN_SHEET", 0xFFFFFF00, 0, 1280 | 720 << 16, ABI["SCREEN_PICTURE"])[0][0]  # обои — на самом нижнем этаже
        pixels = struct.pack("<HHhhHH", 12 + 3 * 8, ABI["SCREEN_PIXELS"], 10, 20, 3, 3) + bytes(range(24))
        call("SCREEN_DRAW", number, data=pixels + self.text(0, 0, "обои"))
        self.see("обои")
        for bad in (pixels[:-4], pixels[:4] + struct.pack("<hh", 1278, 0) + pixels[8:]):
            with self.assertRaises(host.OsError):
                call("SCREEN_DRAW", number, data=bad)
        call("SCREEN_PLACE", number, 5 | 5 << 16, 0, 0xFFFFFF01)
        self.see("обои")

    def test_spare_picture(self) -> None:
        """Обои уступают свою память окну, когда ему не хватает, — и только тогда."""
        self.shell()
        call = lambda code, *args, **more: self.shell_client.call(self.shell_desk, ABI[code], *args, **more)  # noqa: E731
        wall = lambda how="SCREEN_SPARE": call("SCREEN_SHEET", 0xFFFFFF00, 0, 1280 | 720 << 16, ABI[how])[0][0]  # noqa: E731
        number = wall()
        call("SCREEN_DRAW", number, data=self.text(20, 20, "обои"))
        self.see("обои")
        self.hand.click(100, 600, button=2)                                             # мышь обоев не замечает: меню — пустого места
        self.assertEqual(self.told(ABI["SCREEN_EV_MENU"])[:2], [100 | 600 << 16, 0])
        first = self.open(900, 500, "Первое")
        call("SCREEN_PLACE", number, 0, 0, 0xFFFFFF00)
        self.see("обои")
        second = self.open(1200, 600, "Второе")
        self.see("Второе", hidden=["обои"])
        with self.assertRaises(host.OsError):
            call("SCREEN_PLACE", number, 0, 0, 0xFFFFFF00)                              # номер этот ничей
        with self.assertRaises(host.OsError) as caught:
            wall()                                                                      # сами обои никого не вытесняют
        self.assertEqual(host.ERRORS[caught.exception.status], "OS_E_NO_MEMORY")
        self.client.call(self.desk, ABI["SCREEN_CLOSE"], second)
        number = wall()
        call("SCREEN_DRAW", number, data=self.text(20, 20, "снова"))
        self.see("снова", "Первое")
        call("SCREEN_CLOSE", number)
        wall("SCREEN_PICTURE")                                                          # а обычная картинка места не отдаст
        self.assertEqual(self.refused(ABI["SCREEN_OPEN"], 1200, 600), "OS_E_NO_MEMORY")
        self.client.call(self.desk, ABI["SCREEN_CLOSE"], first)

    def test_shell_events(self) -> None:
        self.shell()
        self.keyboard.press("win")
        self.assertTrue(self.told(ABI["SCREEN_EV_START"]))
        self.keyboard.press("esc", ABI["INPUT_CTRL"])
        self.assertTrue(self.told(ABI["SCREEN_EV_START"]))
        self.hand.click(100, 200, button=2)
        self.assertEqual(self.told(ABI["SCREEN_EV_MENU"])[:2], [100 | 200 << 16, 0])
        window = self.open(300, 200, "Окно")
        self.assertTrue(self.told(ABI["SCREEN_EV_WINDOWS"]))
        x, y = self.place("Окно")
        self.hand.click(x + 50, y + 50, button=2)
        self.assertEqual(self.told(ABI["SCREEN_EV_MENU"])[:2], [x + 50 | y + 50 << 16, window])
        (number, marks, *_), title = self.shell_client.call(self.shell_desk, ABI["SCREEN_LIST"], 0, room=64)
        self.assertEqual((number, marks, title), (window, ABI["SCREEN_FRONT"], "Окно".encode()))
        self.shell_client.call(self.shell_desk, ABI["SCREEN_HIDE"], window)
        self.see(hidden=["Окно"])
        self.assertEqual(self.shell_client.call(self.shell_desk, ABI["SCREEN_LIST"], 0, room=64)[0][1], ABI["SCREEN_HIDDEN"])
        self.shell_client.call(self.shell_desk, ABI["SCREEN_RAISE"], window)
        self.see("Окно")
        sheet = self.sheet(2000, 100, 100, 300, 50, self.box(0, 0, 300, 50, 0xFF000000) + self.text(5, 5, "Пуск"))
        self.shell_client.call(self.shell_desk, ABI["SCREEN_KEYS"], sheet)              # клавиши — листу
        self.keyboard.press("a")
        self.assertEqual(self.told(ABI["SCREEN_EV_KEY"])[0], sheet)
        self.shell_client.call(self.shell_desk, ABI["SCREEN_POINTER"], sheet, ABI["SCREEN_HAND"])
        self.hand.to(150, 120)
        self.assertEqual(self.told(ABI["SCREEN_EV_MOUSE"])[0], sheet)
        end = time.monotonic() + 2
        while self.tang.arrow != (150 - 9, 120 - 2, 1):
            self.assertLess(time.monotonic(), end, self.tang.arrow)
            time.sleep(0.01)
        self.hand.to(150, 600)
        self.assertEqual(self.told(ABI["SCREEN_EV_LEFT"])[0], sheet)
        self.shell_client.call(self.shell_desk, ABI["SCREEN_CLOSE"], sheet)
        self.see(hidden=["Пуск"])

    def test_room_for_windows(self) -> None:
        self.shell()
        self.shell_client.call(self.shell_desk, ABI["SCREEN_EDGES"], 0, 0, 0, 60)
        self.assertEqual(self.client.call(self.desk, ABI["SCREEN_ROOM"])[0][:2], [0, 1280 | 660 << 16])
        self.open(1000, 610, "Высокое")
        self.assertEqual(self.place("Высокое")[1] < 40, True)
        self.open(1000, 680, "Выше панели")                                             # на свободном месте не помещается — лишь бы на экране
        self.see("Выше панели")

    def test_full_screen(self) -> None:
        self.shell()
        self.sheet(1, 0, 680, 1280, 40, self.box(0, 0, 1280, 40, 0xFF202020) + self.text(10, 5, "панель"))
        self.sheet(1001, 1000, 0, 200, 40, self.text(10, 5, "поверх всего"))
        old = self.open(300, 200, "Прежнее окно")
        self.see("панель", "поверх всего", "Прежнее окно")
        game = self.listen(0, 0, "Игра", ABI["SCREEN_FULL"])
        self.draw(game, self.text(300, 300, "уровень 1"))
        self.see("уровень 1", "поверх всего", hidden=["панель", "Прежнее окно", "Игра"])
        self.hand.click(500, 500, button=2)                                             # правая кнопка — самой игре
        self.assertEqual([a[2] for a in self.events(ABI["SCREEN_EV_MOUSE"])][-2:], [0x202, 0x200])
        self.keyboard.press("win")                                                      # а клавиша Windows — всегда оболочке
        self.assertTrue(self.told(ABI["SCREEN_EV_START"]))
        self.assertEqual(self.events(ABI["SCREEN_EV_KEY"]), [])
        note = self.open(300, 100, "Заметка")                                           # новое окно — поверх игры, а игра на месте
        self.see("Заметка", "уровень 1", hidden=["панель", "Прежнее окно"])
        self.shell_client.call(self.shell_desk, ABI["SCREEN_RAISE"], old)
        self.see("Прежнее окно", "уровень 1", hidden=["панель"])
        self.client.call(self.desk, ABI["SCREEN_CLOSE"], game)                          # игра кончилась — всё вернулось под панель
        self.see("панель", "Прежнее окно", hidden=["уровень 1", "Заметка"])                # заметка — под прежним окном
        self.shell_client.call(self.shell_desk, ABI["SCREEN_RAISE"], note)
        x, y = self.place("Заметка")
        self.hand.drag(x + 4, y - 4, x + 4, 690)
        self.see("панель")
        self.client.call(self.desk, ABI["SCREEN_CLOSE"], note)

    def test_both_frames_agree(self) -> None:
        """Рисуется только изменившееся, и в двух кадрах по очереди. Что бы ни делали, на мониторе — то же, что если нарисовать всё сразу."""
        self.shell()
        rand = random.Random(24)
        windows = [self.open(rand.randrange(150, 500), rand.randrange(80, 300), f"окно{i}") for i in range(4)]
        sheets = [self.sheet(floor, rand.randrange(900), rand.randrange(500), 200, 60, self.text(5, 5, f"лист{floor}")) for floor in (-2, -1, 1, 2)]
        for turn in range(60):
            what = rand.randrange(4)
            if what == 0:
                self.draw(rand.choice(windows), self.fill(0, 0, 500, 300, 0) + self.text(rand.randrange(80), rand.randrange(60), f"шаг{turn}"))
            elif what == 1:
                self.shell_client.call(self.shell_desk, ABI["SCREEN_RAISE"], rand.choice(windows))
            elif what == 2:
                self.show(rand.choice(sheets), rand.randrange(900), rand.randrange(500), 200, 60, self.box(0, 0, 200, 60, 0xFF101010) + self.text(5, 5, f"шаг{turn}"))
            else:
                x, y = rand.randrange(1280), rand.randrange(720)
                self.hand.drag(x, y, rand.randrange(1280), rand.randrange(720))
        time.sleep(0.4)
        with self.tang.lock:
            before = dict(self.tang.flipped.letters)
        self.settings.put("screen.theme", "light")                                      # другая тема — всё рисуется заново
        time.sleep(0.4)
        self.settings.put("screen.theme", "dark")
        time.sleep(0.4)
        with self.tang.lock:
            after = dict(self.tang.flipped.letters)
        self.assertEqual({at: c for at, (c, _) in before.items()}, {at: c for at, (c, _) in after.items()})
        self.assertGreater(len(after), 20)
        self.assertFalse(self.tang.error, self.tang.failure)


if __name__ == "__main__":
    unittest.main()
