"""Экран ОС: настоящие службы screen, terminal и console, а Tang, Evo и клавиатура — заменители."""
import random
import re
import struct
import sys
import time
import unittest
from unittest.mock import patch
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host"), str(HERE.parent / "terminal"), str(HERE)]

import host                                                                             # noqa: E402
from fakes import Clock, Files, Serial, Settings                                               # noqa: E402
from host import ABI, Module                                                            # noqa: E402
from tang import OS_CORE, TS, Surface, Tang                                             # noqa: E402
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
        self.assertTrue(lines[-1].startswith("EN  F1: help"), lines[-1])                           # внизу всегда подсказка
        self.assertTrue(lines[-1].endswith("PgUp, PgDn: scroll"))               # уехавшего нет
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

    def test_monitor_is_not_given_at_once(self) -> None:
        """Evo не отдала монитор с первого раза, а сеанс тот же: пробуем снова, а не остаёмся без экрана."""
        self.start(evo={"refuses": 1})
        self.wait(PROMPT, timeout=20)
        self.assertEqual((self.evo.refuses, self.tang.core, self.tang.monitor), (0, OS_CORE, True))

    def test_session_with_the_same_number(self) -> None:
        """Служба evo перезапустилась и считает сеансы заново: это всё равно новый сеанс."""
        self.start()
        self.wait(PROMPT)
        self.evo.reset(0)
        time.sleep(0.5)
        self.evo.reset(1)
        self.wait(lambda lines: PROMPT in lines and self.tang.booted == 2)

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
        self.no_screen("the OS screen is not started: no OS core in slot 4; to write it: update core", slot4=b"")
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
        self.wait(lambda lines: lines[-2:-1] == [PROMPT] and any(r.startswith("memory ") for r in lines), timeout=30)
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
        if self._testMethodName == "test_video_legacy":
            self.tang.revision = 0x01000A
        elif self._testMethodName == "test_video_upload4":
            self.tang.revision = 0x01000C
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

    def test_video_legacy(self) -> None:
        window = self.open(800, 554, "Старое ядро")
        self.see("Старое ядро")
        reason = self.refused(ABI["SCREEN_VIDEO"], window, 0, 800 | 450 << 16, 640 | 360 << 16, data=bytes(640 * 360 * 2))
        self.assertIn("NO_OPERATION", reason)
        self.assertFalse(self.tang.movies)
        self.draw(window, self.text(20, 10, "Обычный вывод"))
        self.see("Обычный вывод")

    def test_video_full(self) -> None:
        window = self.client.call(self.desk, ABI["SCREEN_OPEN"], 0, 0, ABI["SCREEN_FULL"], data=b"full")[0][0]
        for w, h, out_h in ((640, 360, 720), (428, 240, 720), (256, 126, 630)):
            args = (window, (720 - out_h) // 2 << 16, 1280 | out_h << 16, w | h << 16)
            self.client.call(self.desk, ABI["SCREEN_VIDEO"], *args, data=bytes(w * h * 2))
            end = time.monotonic() + 5
            while not self.tang.video or self.tang.video[1] != (w, h):
                self.assertLess(time.monotonic(), end, self.tang.failure)
                time.sleep(0.01)
            self.assertEqual(self.tang.video[2:], ((0, (720 - out_h) // 2), (1280, out_h)))
        self.client.call(self.desk, ABI["SCREEN_CLOSE"], window)
        self.assertIsNone(self.tang.video)

    def test_video_plane(self) -> None:
        window = self.open(800, 554, "Видео")
        self.see("Видео")
        args = (ABI["SCREEN_VIDEO"], window, 0, 800 | 450 << 16, 640 | 360 << 16)
        self.assertIn("BAD_VALUE", self.refused(*args, data=b"short"))
        frames = []
        for n in range(1, 4):
            self.client.call(self.desk, *args, data=struct.pack("<H", n) * (640 * 360))
            end = time.monotonic() + 5
            while self.client.call(self.desk, ABI["SCREEN_DRAW"], window)[0][0] != n:
                self.assertLess(time.monotonic(), end, self.tang.failure)
                time.sleep(0.01)
            base, src, _, dst = self.tang.video
            self.assertEqual((src, dst), ((640, 360), (800, 450)))
            self.assertEqual(self.tang.surfaces[10].points[620, 340], n)
            frames.append(base)
        self.assertEqual(abs(frames[0] - frames[1]), 320 * 360)
        self.assertEqual(frames[0], frames[2])
        # Возвращаемся ко второй половине. В ней остался цвет 2. Заменяем лишь одну точку.
        before = len(self.tang.words)
        patch = bytearray(struct.pack("<H", 2) * (640 * 360))
        struct.pack_into("<H", patch, (340 * 640 + 620) * 2, 0x4321)
        self.client.call(self.desk, *args, data=patch)
        end = time.monotonic() + 5
        while self.client.call(self.desk, ABI["SCREEN_DRAW"], window)[0][0] != 4:
            self.assertLess(time.monotonic(), end, self.tang.failure)
            time.sleep(0.01)
        self.assertEqual(self.tang.video[0], frames[1])
        self.assertEqual(self.tang.surfaces[10].points[620, 340], 0x4321)
        self.assertEqual(self.tang.surfaces[10].points[20, 20], 2)
        self.assertLess(len(self.tang.words) - before, 256)
        top = self.open(400, 200, "Поверх")
        self.see("Поверх")
        self.assertIsNone(self.tang.video)
        self.assertIn("BUSY", self.refused(*args, data=bytes(640 * 360 * 2)))
        self.client.call(self.desk, ABI["SCREEN_CLOSE"], top)
        self.see("Видео", hidden=["Поверх"])
        self.assertIsNotNone(self.tang.video)
        self.client.call(self.desk, ABI["SCREEN_VIDEO"], window)
        self.assertIsNone(self.tang.video)

    def test_video_no_coalescing(self) -> None:
        window = self.open(400, 200, "Поток")
        self.see("Поток")
        args = (ABI["SCREEN_VIDEO"], window, 0, 320 | 180 << 16, 32 | 24 << 16)
        for n in range(24):
            self.client.call(self.desk, *args, data=struct.pack("<H", n) * (32 * 24))
        end = time.monotonic() + 5
        while self.client.call(self.desk, ABI["SCREEN_DRAW"], window)[0][0] != 24:
            self.assertLess(time.monotonic(), end, self.tang.failure)
            time.sleep(0.01)
        self.assertEqual(self.tang.surfaces[10].points[20, 20], 23)

    def test_video_without_upload4(self) -> None:
        # 000B поддерживает видеоплоскость, но команду 0x13 ещё не знает.
        window = self.open(400, 200, "Видео")
        self.see("Видео")
        self.assertEqual(self.client.call(self.desk, ABI["SCREEN_VIDEO"], window)[0][0], 0)
        args = (ABI["SCREEN_VIDEO"], window, 0, 400 | 200 << 16, 1 << 30 | 7 << 16 | 8)
        self.assertIn("NO_OPERATION", self.refused(*args, data=bytes(32)))
        self.assertFalse(self.tang.movies)
        self.assertFalse(self.tang.error, self.tang.failure)

    def test_video_upload4(self) -> None:
        window = self.open(400, 200, "Блоки")
        self.see("Блоки")
        self.assertEqual(self.client.call(self.desk, ABI["SCREEN_VIDEO"], window)[0][0], 1)
        # В четырёх блоках разные палитры. У третьего градации каналов 0 и 4:
        # промежуточные 1,5 и 2,5 округляются вверх до 2 и 3.
        palettes = [(0x0000, 0x630C, 0x9CF3, 0xFFFF), (0xF800, 0x9B0C, 0x64F3, 0x07FF),
                    (0x0000, 0x1042, 0x1863, 0x2084), (0xD92D, 0x934F, 0x6CD0, 0x26F1)]
        stream = b"".join(struct.pack("<HHI", a, b, 0x934E39E4) for a, _, _, b in palettes)
        args = (ABI["SCREEN_VIDEO"], window, 0, 400 | 200 << 16, 1 << 30 | 7 << 16 | 8)
        for bad in (stream[:-4], stream + bytes(4)):
            self.assertIn("BAD_VALUE", self.refused(*args, data=bad))
        grid = Surface.grid

        def all_pixels(x0, y0, x1, y1):
            if x1 <= 8 and y1 <= 8:
                return ((x, y) for y in range(y0, y1) for x in range(x0, x1))
            return grid(x0, y0, x1, y1)

        with patch.object(Surface, "grid", staticmethod(all_pixels)):
            self.tang.batch = 5
            start = len(self.tang.words)
            self.client.call(self.desk, *args, data=stream)
            end = time.monotonic() + 5
            while self.client.call(self.desk, ABI["SCREEN_DRAW"], window)[0][0] != 1:
                self.assertLess(time.monotonic(), end, self.tang.failure)
                time.sleep(0.01)
            # В очередь отправлены все 8 строк без распаковки. TARGET отсекает последнюю.
            i = self.tang.words.index(0x13000000, start)
            self.assertEqual(self.tang.words[i + 1:i + 11], [0, 8 << 16 | 8, *struct.unpack("<8I", stream)])
            base, src, _, _ = self.tang.video
            self.assertEqual(src, (8, 7))
            points = {(x, y): palettes[y // 4 * 2 + x // 4][(x + y) % 4] for y in range(7) for x in range(8)}
            self.assertEqual(self.tang.buffers[base].points, points)
        self.assertFalse(self.tang.error or self.tang.overflow, self.tang.failure)

    def test_video_tile_stream(self) -> None:
        # Чередуем длины команд в обеих половинах буфера. Две последние
        # строки закрыты панелью. Лишнее слово и оборванный блок недопустимы.
        window = self.open(400, 200, "Пакеты")
        self.see("Пакеты")
        w, h = 64, 14
        args = (ABI["SCREEN_VIDEO"], window, 0, 400 | 200 << 16, 0x80000000 | w | 2 << 10 | h << 16)
        grid = Surface.grid

        def all_pixels(x0, y0, x1, y1):
            if x1 <= w and y1 <= h:
                return ((x, y) for y in range(y0, y1) for x in range(x0, x1))
            return grid(x0, y0, x1, y1)

        with patch.object(Surface, "grid", staticmethod(all_pixels)):
            for n in range(8):
                stream, points = bytearray(), {}
                for i in range(8):
                    op = 1 if n == 4 else (i + (0 if n >= 5 else n)) % 3
                    length = (1, 16, 128)[op]
                    # Одинаковые соседние полосы в кадре 4 копируются самой Tang.
                    seed = i % 4 if n == 4 else i
                    colors = [(j * 517 + seed * 7) & 65535 for j in range(length)]
                    if op:
                        stream.extend(struct.pack("<I", op << 16))
                        stream.extend(struct.pack(f"<{length}H", *colors))
                    else:
                        stream.extend(struct.pack("<I", colors[0]))
                    for k in range(128):
                        x, y = i % 4 * 16 + k % 16, i // 4 * 8 + k // 16
                        if y < h:
                            points[x, y] = colors[k % length]
                for bad in (stream[:-4], stream + bytes(4), b"\xff" * 4 + stream[4:]):
                    self.assertIn("BAD_VALUE", self.refused(*args, data=bad))
                self.client.call(self.desk, *args, data=stream)
                end = time.monotonic() + 5
                while self.client.call(self.desk, ABI["SCREEN_DRAW"], window)[0][0] != n + 1:
                    self.assertLess(time.monotonic(), end, self.tang.failure)
                    time.sleep(0.01)
                self.assertEqual(self.tang.buffers[self.tang.video[0]].points, points)
                if n == 0:
                    self.assertEqual(self.tang.surfaces[12].points, points)

    def test_video_partial_queue(self) -> None:
        # Очередь может принять часть команды, временно ничего или работать
        # через старый драйвер, который знает только TANG_WRITE.
        window = self.open(400, 200, "Очередь")
        self.see("Очередь")
        args = (ABI["SCREEN_VIDEO"], window, 0, 320 | 180 << 16, 128 | 72 << 16)
        for n, limit in enumerate([257, 0, 2048, None, None], 1):
            self.tang.batch = limit
            start = self.tang.batches
            pixels = [i + n for i in range(128 * 72)]
            self.client.call(self.desk, *args, data=struct.pack(f"<{len(pixels)}H", *pixels))
            end = time.monotonic() + 5
            while self.client.call(self.desk, ABI["SCREEN_DRAW"], window)[0][0] != n:
                self.assertLess(time.monotonic(), end, self.tang.failure)
                time.sleep(0.01)
            self.assertEqual(self.tang.buffers[self.tang.video[0]].points[100, 60], pixels[60 * 128 + 100])
            if limit is not None:
                self.assertGreater(self.tang.batches, start)
        self.assertFalse(self.tang.error or self.tang.overflow, self.tang.failure)

    def test_video_odd_tiles(self) -> None:
        # Неполные плитки и нечётное число точек в строке. Здесь проверяем все
        # точки обеих половин, включая границы соседних FILL и UPLOAD.
        window = self.open(400, 200, "Плитки")
        self.see("Плитки")
        w, h = 49, 31
        args = (ABI["SCREEN_VIDEO"], window, 0, 400 | 200 << 16, w | h << 16)
        grid = Surface.grid

        def all_pixels(x0, y0, x1, y1):
            if x1 <= w and y1 <= h:
                return ((x, y) for y in range(y0, y1) for x in range(x0, x1))
            return grid(x0, y0, x1, y1)

        expected = [{}, {}]
        with patch.object(Surface, "grid", staticmethod(all_pixels)):
            for n in range(10):
                points = expected[n % 2]
                stream = bytearray()
                for y in range(h):
                    for x in range(w):
                        tile = (x // 16 + y // 8 + n) % 4
                        if n < 2 or (n < 8 and tile):
                            points[x, y] = n * 300 + (tile if tile == 2 else x * 101 + y)
                        stream.extend(struct.pack("<H", points[x, y]))
                    stream.extend(b"\xde\xad")
                self.client.call(self.desk, *args, data=stream)
                end = time.monotonic() + 5
                while self.client.call(self.desk, ABI["SCREEN_DRAW"], window)[0][0] != n + 1:
                    self.assertLess(time.monotonic(), end, self.tang.failure)
                    time.sleep(0.01)
                self.assertEqual(self.tang.buffers[self.tang.video[0]].points, points)

    def test_video_frames_ignore_controls_and_partial_draws(self) -> None:
        window = self.open(400, 200, "Видео")

        def shown():
            return self.client.call(self.desk, ABI["SCREEN_DRAW"], window)[0][0]

        self.draw(window, self.text(20, 10, "полоса"))
        self.see("полоса")
        self.assertEqual(shown(), 0)
        for number in range(1, 4):
            self.draw(window, self.fill(0, 40, 350, 60, 0x203040))
            label = f"кадр {number}"
            self.client.call(self.desk, ABI["SCREEN_DRAW"], window, 1, data=self.text(20, 50, label))
            self.see(label)
            self.assertEqual(shown(), number)
            self.draw(window, self.text(20, 120, "громкость"))
            self.see("громкость")
            self.assertEqual(shown(), number)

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
        while True:                                                                     # кончаются места в списке окон, а не память Tang
            try:
                windows.append(self.open(1200, 600, f"Окно {len(windows)}"))
                self.client.call(self.desk, ABI["SCREEN_DRAW"], windows[-1], data=self.fill(0, 0, 1200, 600, 0x202020) + self.text(20, 20, f"в окне {len(windows) - 1}"))
            except host.OsError as error:
                self.assertEqual(error.status, ABI["OS_E_FULL"])
                break
        # Картинки всех восьми больших окон в памяти Tang не помещаются — нижние окна отдали свои и рисуются по записи шагов.
        self.assertEqual(len(windows), ABI["SCREEN_WINDOWS"])
        self.see("Окно 7", "в окне 7")
        for number in reversed(range(ABI["SCREEN_WINDOWS"] - 1)):                         # любое выходит вперёд со своим рисунком
            self.client.call(self.desk, ABI["SCREEN_RAISE"], windows[number])
            self.see(f"в окне {number}")
        for window in windows[1:]:                                                      # места в списке освободились — и пригодились
            self.client.call(self.desk, ABI["SCREEN_CLOSE"], window)
        self.see("в окне 0", hidden=["в окне 7"])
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

    def test_dragged_window_is_a_plane(self) -> None:
        """Окно, которое тащат, монитор берёт прямо из памяти Tang: перерисовывать его на каждый сдвиг не надо."""
        self.shell()
        self.sheet(2000, 0, 600, 1280, 120, self.box(0, 0, 1280, 120, 0xFF101010) + self.text(600, 40, "панель"))
        low = self.open(500, 300, "Нижнее")
        self.draw(low, self.fill(0, 0, 500, 300, 0x203040) + self.text(200, 150, "под ним"))
        window = self.open(800, 400, "Большое")
        self.draw(window, self.fill(0, 0, 800, 400, 0x404040) + self.text(20, 20, "внутри") + self.text(20, 360, "внизу"))
        x, y = self.place("Большое")
        self.see("внутри", hidden=["под ним"])
        self.hand.to(x + 4, y - 4)
        self.hand.press()
        self.tang.settle()
        self.assertIsNone(self.tang.plane)                                              # только нажали — окно ещё стоит
        painted, planes = self.tang.painted, self.tang.planes
        for turn in range(12):
            self.hand.to(x + 4 - 15 * turn, y - 4 + 6 * turn)
            self.tang.settle()
        moves = self.tang.planes - planes
        self.assertGreaterEqual(moves, 11)
        self.assertLess((self.tang.painted - painted) / moves, 900 * 530 / 2)           # рамка с тенью и полоска, которую окно открыло
        place = self.tang.plane
        self.assertIsNotNone(place)
        self.assertLessEqual(place[2][1] + place[3][1], 600)                            # панель выше окна: плоскость её не закрыла
        self.assertEqual(self.place("Большое"), (x - 165, y + 66))
        self.see("внутри", "панель")
        self.draw(window, self.text(20, 60, "на ходу"))                                 # программа рисует и в окне, которое тащат
        self.see("на ходу")
        self.hand.release()
        self.see("Большое", "внутри", "на ходу", "панель")
        self.tang.settle()
        self.assertIsNone(self.tang.plane)
        self.agrees()

    def agrees(self) -> None:
        """На мониторе то же, что если нарисовать всё заново."""
        self.tang.settle()
        before = self.tang.seen("letters")
        for theme in ("light", "dark"):                                                 # другая тема — всё рисуется заново
            self.settings.put("screen.theme", theme)
            time.sleep(0.4)
        self.assertEqual({at: c for at, (c, _) in before.items()}, {at: c for at, (c, _) in self.tang.seen("letters").items()})
        self.assertFalse(self.tang.error, self.tang.failure)

    def test_record_does_not_grow(self) -> None:
        """Столбики спектра: тысячи полосок в одном и том же месте. Окно без своей картинки рисуется по записи, и в ней только то, что видно."""
        window = self.open(1000, 500, "Музыка")
        rand, tall = random.Random(5), [0] * 24
        self.draw(window, self.fill(0, 0, 1000, 500, 0x102030) + self.text(20, 20, "спектр"))
        for _ in range(150):
            steps = b""
            for i in range(24):
                high = rand.randrange(200)
                if high > tall[i]: steps += self.fill(40 + 20 * i, 400 - high, 14, high - tall[i], 0x4080FF)
                elif high < tall[i]:                                                    # фон под столбиком — готовые точки
                    lines = tall[i] - high
                    steps += struct.pack("<HHhhHH", 12 + 28 * lines, ABI["SCREEN_PIXELS"], 40 + 20 * i, 400 - tall[i], 14, lines) + struct.pack("<I", 0x11111111) * (7 * lines)
                tall[i] = high
            self.draw(window, steps)
        self.tang.settle()
        whole = [self.open(1200, 600, f"Большое {i}") for i in range(3)]                # память Tang кончилась: первое окно — без картинки
        self.see("Большое 2")
        self.tang.settle()
        sent = len(self.tang.words)
        self.client.call(self.desk, ABI["SCREEN_RAISE"], window)                        # рисуется заново: всё, что в записи, — ускорителю
        self.see("спектр")
        self.tang.settle()
        self.assertLess(len(self.tang.words) - sent, 24 * (200 * 7 + 60) + 3000)        # столбик и фон над ним, а не сотня обрывков
        x, y = self.tang.where("спектр")
        for i in range(24):
            for up in range(10, 200, 7):
                at = x - 20 + 47 + 20 * i, y - 20 + 400 - up
                if at[0] // 40 * 40 + 20 == at[0] and at[1] // 40 * 40 + 20 == at[1]:
                    self.assertEqual(self.tang.color(*at), (66, 130, 255) if up <= tall[i] else (16, 32, 139), (i, up, tall[i]))
        for number in whole:
            self.client.call(self.desk, ABI["SCREEN_CLOSE"], number)
        self.agrees()

    def test_record_forgets_what_strips_cover(self) -> None:
        """Полоска времени: надпись на новом фоне, а фон приходит полосами в несколько строк. Ни одна полоса прежнюю надпись целиком не закрывает,
        все вместе — закрывают, и в записи окна её больше быть не должно. Иначе за десять минут песни их там набирались тысячи."""
        window = self.open(1000, 500, "Музыка")
        strip = lambda y, lines: struct.pack("<HHhhHH", 12 + 400 * lines, ABI["SCREEN_PIXELS"], 0, y, 200, lines) + struct.pack("<I", 0x11111111) * (100 * lines)
        self.draw(window, self.fill(0, 0, 1000, 500, 0x102030))
        for second in range(300):
            self.draw(window, b"".join(strip(100 + 8 * i, 8) for i in range(5)) + self.text(20, 108, f"время {second}"))
        self.tang.settle()
        whole = [self.open(1200, 600, f"Большое {i}") for i in range(3)]                # память Tang кончилась: первое окно — без картинки
        self.see("Большое 2")
        self.tang.settle()
        sent = len(self.tang.words)
        self.client.call(self.desk, ABI["SCREEN_RAISE"], window)
        self.see("время 299")
        self.tang.settle()
        self.assertLess(len(self.tang.words) - sent, 40 * 100 + 4000)
        for number in whole:
            self.client.call(self.desk, ABI["SCREEN_CLOSE"], number)
        self.agrees()

    def test_record_forgets_the_last_number(self) -> None:
        """Время песни: раз в секунду фон и новые цифры. Фон кончается ровно там, где кончались буквы, а не там, где кончается строка, и от прежних
        цифр в записи окна не должно остаться ничего. 31.12.2026 оставалась полоска в две точки, и за двадцать минут их набралась тысяча."""
        window = self.open(1000, 500, "Музыка")
        ground = struct.pack("<HHhhHH", 12 + 88 * 20, ABI["SCREEN_PIXELS"], 20, 21, 44, 20) + struct.pack("<I", 0x11111111) * 440
        self.draw(window, self.fill(0, 0, 1000, 500, 0x102030))
        for second in range(300):
            self.draw(window, ground + self.text(20, 20, f"{second // 60}:{second % 60:02}"))
        self.tang.settle()
        whole = [self.open(1200, 600, f"Большое {i}") for i in range(3)]                # память Tang кончилась: первое окно — без картинки
        self.see("Большое 2")
        self.tang.settle()
        sent = len(self.tang.words)
        self.client.call(self.desk, ABI["SCREEN_RAISE"], window)
        self.see("4:59", hidden=["4:58"])
        self.tang.settle()
        self.assertLess(len(self.tang.words) - sent, 440 + 4000)
        for number in whole:
            self.client.call(self.desk, ABI["SCREEN_CLOSE"], number)
        self.agrees()

    def test_scroll_in_tang(self) -> None:
        """Перекрывающиеся строки в обе стороны. Полоса над ними остаётся на месте."""
        command = ABI["SCREEN_SCROLL"]
        other = self.open(400, 200, "Оконное")
        self.assertEqual(self.refused(command, other, 0, 40, 100), "OS_E_BAD_VALUE")
        window = self.client.call(self.desk, ABI["SCREEN_OPEN"], 1280, 720, ABI["SCREEN_FULL"], data=b"Page")[0][0]
        self.draw(window, self.fill(0, 0, 1280, 720, 0) + self.fill(0, 120, 1280, 40, 0xFF0000)
                  + self.text(20, 5, "bar") + self.text(20, 190, "middle"))
        self.see("bar", "middle")
        self.tang.settle()
        bar = self.tang.where("bar")
        x, y = self.tang.where("middle")
        self.assertEqual(self.tang.color(20, 140), (255, 0, 0))
        for args in [(0, 0, 0), (0, 1, 720), (1, 0, 720), (0xFFFFFFFF, 0, 2), (0, 1, 0xFFFFFFFF)]:
            self.assertEqual(self.refused(command, window, *args), "OS_E_BAD_VALUE")
        for start, end in [(40, 80), (80, 40)]:
            self.client.call(self.desk, command, window, start, end, 640)
            # Смотрим выведенный кадр: у Tang ещё есть поверхности переднего и заднего буфера того же размера.
            until = time.monotonic() + 5
            while self.tang.where("middle") != (x, y + end - 40):
                self.assertLess(time.monotonic(), until, self.tang.failure)
                time.sleep(0.01)
            self.assertEqual(self.tang.color(20, end + 100), (255, 0, 0))
            self.assertEqual(self.tang.color(20, start + 100), (0, 0, 0))
            self.assertEqual(self.tang.where("bar"), bar)
            self.assertEqual(self.tang.where("middle"), (x, y + end - 40))
        self.assertFalse(self.tang.error or self.tang.overflow, self.tang.failure)

    def test_pan_prepared_rows(self) -> None:
        """Для четырёх кадров меняется адрес сканирования. Читать пустые строки нельзя."""
        self.shell()
        clock = self.sheet(-1, 200, 320, 180, 40, self.text(5, 5, "12:00"))
        cmd = ABI["SCREEN_PAN"]
        win = self.client.call(self.desk, ABI["SCREEN_OPEN"], 1280, 720, ABI["SCREEN_FULL"], data=b"Paper")[0][0]
        self.draw(win, self.fill(0, 0, 1280, 720, 0) + self.text(50, 160, "paper"))
        self.see("paper")
        self.tang.settle()
        x, y = self.tang.where("paper")
        def pan(key, row, steps=0, data=b""):
            return self.client.call(self.desk, cmd, win, key, row, steps, data=data)[0][0]
        key = pan(0, 0)
        self.assertNotEqual(key, 0)
        pin = ABI["SCREEN_PIN"]
        rect = (16 | 630 << 16, 48 | 48 << 16)
        square = struct.pack("<I", 0xff012345) * (48*48)
        self.assertEqual(self.refused(pin, win, key+1, *rect, data=square), "OS_E_BUSY")
        self.assertEqual(self.refused(pin, win, key, *rect, data=square[:-4]), "OS_E_BAD_VALUE")
        self.assertEqual(self.refused(pin, win, key, 1279, rect[1], data=square), "OS_E_BAD_VALUE")
        self.client.call(self.desk, pin, win, key, *rect, data=square)
        self.tang.settle()
        self.assertIsNone(self.tang.plane)
        self.assertEqual(self.refused(cmd, win, key, 689, 0), "OS_E_BAD_VALUE")
        red = struct.pack("<H", 0xf800) * (1280 * 20)
        self.assertEqual(self.refused(cmd, win, key, 721, 0, data=red), "OS_E_BAD_VALUE")
        self.assertEqual(self.refused(cmd, win, key + 1, 0, 4), "OS_E_BUSY")
        for row in (720, 740):
            self.assertEqual(pan(key, row, data=red), key)
        self.assertEqual(self.refused(cmd, win, key, 41, 4), "OS_E_BAD_VALUE")
        self.assertEqual(self.refused(cmd, win, key, 40, 11), "OS_E_BAD_VALUE")
        sent = len(self.tang.words)
        pan(key, 40, 4)
        self.tang.settle()
        words = self.tang.words[sent:]
        self.assertEqual([words[i+1] for i,v in enumerate(words) if v == 0x03000008], [640*d for d in (10, 20, 30, 40)])
        self.assertEqual(words.count(0x20000008), 4)
        self.assertEqual(self.tang.plane[2:], ((16,630),(48,48)))
        self.assertEqual(self.tang.memory[self.tang.plane[0].base], 0xff012345)
        # Меняется время под окном. Фон не должен отзывать ленту или гасить слой.
        self.show(clock, 200, 320, 180, 40, self.text(5, 5, "12:01"))
        self.tang.settle()
        self.assertIsNotNone(self.tang.plane)
        self.assertEqual(self.tang.where("paper"), (x, y-40))
        self.assertEqual(self.tang.color(20, 700), (255, 0, 0))
        pan(key, 80)
        pan(key, 40, 2)
        self.tang.settle()
        self.assertEqual(self.tang.where("paper"), (x, y))
        self.draw(win, self.text(20, 25, "edit"))
        self.see("edit")
        self.tang.settle()
        self.assertIsNone(self.tang.plane)
        self.assertEqual(self.refused(cmd, win, key, 40, 1), "OS_E_BUSY")
        self.assertFalse(self.tang.error or self.tang.overflow, self.tang.failure)

    def test_pan_under_notice(self) -> None:
        """Появление, изменение, снятие листов и повторный вход с видимой плашкой."""
        self.shell()
        cmd = ABI["SCREEN_PAN"]
        win = self.client.call(self.desk, ABI["SCREEN_OPEN"], 1280, 720, ABI["SCREEN_FULL"], data=b"Band")[0][0]
        self.draw(win, self.fill(0, 0, 1280, 720, 0) + self.text(32, 20, "header") + self.text(32, 280, "moving"))
        self.see("header", "moving")
        self.tang.settle()
        x, y = self.tang.where("moving")
        def pan(key, row, steps):
            return self.client.call(self.desk, cmd, win, key, row, steps)[0][0]
        key = pan(0, 120, 120 << 16 | 720)
        shadow = self.sheet(1500, 848, 556, 432, 164, self.box(60, 60, 360, 92, 0x90000000))
        plate = self.sheet(1501, 908, 616, 360, 92, self.fill(0, 0, 360, 92, 0xff0000))
        pan(key, 80, 2)
        self.tang.settle()
        self.assertEqual(self.tang.where("moving"), (x,y+40))
        self.assertEqual(self.tang.plane[2:], ((848,556),(432,164)))
        self.show(plate, 908, 616, 360, 92, self.fill(0, 0, 360, 92, 0x00ff00))
        pan(key, 120, 2)
        self.tang.settle()
        self.assertEqual(self.tang.where("moving"), (x,y))
        self.assertEqual(self.tang.plane[2:], ((848,556),(432,164)))
        key = pan(0, 120, 120 << 16 | 720)
        for sheet in (plate, shadow):
            self.shell_client.call(self.shell_desk, ABI["SCREEN_CLOSE"], sheet)
        pan(key, 80, 2)
        self.tang.settle()
        self.assertIsNone(self.tang.plane)
        self.assertEqual(self.tang.where("moving"), (x,y+40))
        self.sheet(1500, 908, 616, 360, 92, self.fill(0, 0, 360, 92, 0xff0000))
        self.sheet(2000, 20, 10, 200, 200, self.text(5, 5, "menu"))
        self.see("menu")
        self.tang.settle()
        self.assertIsNone(self.tang.plane)
        self.assertEqual(self.refused(cmd, win, key, 120, 1), "OS_E_BUSY")
        self.assertEqual(self.refused(cmd, win, 0, 120, 0), "OS_E_BUSY")
        self.assertFalse(self.tang.error or self.tang.overflow, self.tang.failure)

    def test_pan_rail(self) -> None:
        """Два FILL перед каждым шагом. COPY не затирает дорожку ни на одной строке."""
        self.shell()
        cmd = ABI["SCREEN_PAN"]
        win = self.client.call(self.desk, ABI["SCREEN_OPEN"], 1280,720,ABI["SCREEN_FULL"],data=b"Rail")[0][0]
        self.draw(win,self.fill(0,0,1280,720,0) + self.text(120,260,"moving") + self.text(32,40,"still"))
        self.see("moving","still")
        self.tang.settle()
        x,y = self.tang.where("moving")
        header=self.tang.where("still")
        def pan(key,row,steps=0,data=b""):
            return self.client.call(self.desk,cmd,win,key,row,steps,data=data)[0][0]
        key=pan(0,0,120<<16 | 720)
        for t in (720,740,760):
            pan(key,t,0,bytes(1280*20*2))
        rail=lambda a,b,c:struct.pack("<5H",a,b,c,0xdead,0xbeef)
        for bad in [rail(0,0,0),rail(680,689,32),rail(720,5,32),bytes(8)]:
            self.assertEqual(self.refused(cmd,win,key,40,4,data=bad),"OS_E_BAD_VALUE")
        self.assertEqual(self.refused(cmd,win,key,20,0,data=rail(20,40,32)),"OS_E_BAD_VALUE")
        self.tang.settle()
        for row,a,b in [(40,8,24),(0,24,8)]:
            sent=len(self.tang.words)
            pan(key,row,4,rail(a,b,32))
            self.tang.settle()
            words=self.tang.words[sent:]
            copies=[i for i,v in enumerate(words) if v==0x11000000]
            self.assertEqual(len(copies),8)
            for k,(i,j) in enumerate(zip(copies[::2],copies[1::2]),1):
                t=a+(b-a)*k//4
                self.assertEqual(words[i-9:i-1],[0x10000000,0xdeaddead,1266,720<<16|6,
                                               0x10000000,0xbeefbeef,t<<16|1266,32<<16|6])
                self.assertEqual(words[i+2:i+4],[120<<16,600<<16|1266])
                self.assertEqual(words[j+2:j+4],[120<<16|1272,600<<16|8])
                self.assertEqual(words[j+1],words[i+1]+1272)
            self.assertEqual(self.tang.where("moving"),(x,y-row))
            self.assertEqual(self.tang.where("still"),header)

    def test_pan_patch(self) -> None:
        """Изменение картинки сохраняет обратный ход. Верх не попадает под шапку."""
        self.shell()
        cmd = ABI["SCREEN_PAN"]
        win = self.client.call(self.desk, ABI["SCREEN_OPEN"],1280,720,ABI["SCREEN_FULL"],data=b"Patch")[0][0]
        self.draw(win,self.fill(0,0,1280,720,0) + self.text(120,260,"moving") + self.text(32,40,"still"))
        self.see("moving","still")
        self.tang.settle()
        def pan(key,row,steps=0,data=b""):
            return self.client.call(self.desk,cmd,win,key,row,steps,data=data)[0][0]
        key=pan(0,80,120<<16 | 720)
        patch=0x80000000 | 100<<16 | 4
        pixels=struct.pack("<8H",*range(1,9))
        for top,mode,data in [(719,patch,pixels),(0,patch,b""),(0,patch,pixels[2:]),
                              (0,patch+1,pixels),(0,patch-4,pixels),
                              (0,patch+(1<<16),pixels),(0,patch+(1178<<16),pixels)]:
            self.assertEqual(self.refused(cmd,win,key,(80<<16)|top,mode,data=data),"OS_E_BAD_VALUE")
        self.tang.settle()
        at=len(self.tang.words)
        self.assertEqual(pan(key,80<<16 | 119,patch,pixels),key)
        self.tang.settle()
        words=self.tang.words[at:]
        i=words.index(0x12000000)
        self.assertEqual(words[i+1:i+3],[119<<16 | 100,2<<16 | 4])
        self.assertEqual(words[i+3:i+7],list(struct.unpack("<4I",pixels)))
        j=words.index(0x11000000)
        self.assertEqual(words[j+1:j+4],[120<<16 | 100,200<<16 | 100,1<<16 | 4])
        pan(key,40,2)
        self.assertEqual(self.refused(cmd,win,key,80<<16 | 119,patch,data=pixels),"OS_E_BUSY")
        pan(key,80,2)
        self.draw(win,self.fill(24,16,24,24,0))
        pin=0x40000000
        for box in [(8,0,20,40),(8,660,1270,680),(100,400,0,100)]:
            self.assertEqual(self.refused(cmd,win,key,0,pin,data=struct.pack("<4H",*box)),"OS_E_BAD_VALUE")
        self.assertEqual(pan(key,0,pin,struct.pack("<4H",8,660,576,704)),key)
        self.draw(win,self.fill(8,660,568,44,0x220033))
        pan(key,40,2)
        self.tang.settle()
        sent=len(self.tang.words)
        pan(key,40<<16 | 670,patch,pixels)
        self.tang.settle()
        self.assertNotIn(0x11000000,self.tang.words[sent:])
        sent=len(self.tang.words)
        pan(key,0,pin)
        self.tang.settle()
        words=self.tang.words[sent:]
        j=words.index(0x11000000)
        self.assertEqual(words[j+1:j+4],[700<<16 | 8,660<<16 | 8,44<<16 | 568])
        pan(key,80,2)
        self.tang.settle()
        self.assertFalse(self.tang.error or self.tang.overflow,self.tang.failure)

    def test_pan_regions(self) -> None:
        """Две области с одним началом кадра. Зазор и боковая колонка стоят."""
        self.shell()
        cmd = ABI["SCREEN_PAN"]
        win = self.client.call(self.desk, ABI["SCREEN_OPEN"], 1280, 720, ABI["SCREEN_FULL"], data=b"Regions")[0][0]
        self.draw(win, self.fill(0,0,1280,720,0) + self.text(120,260,"moving") +
                  self.text(1020,260,"side") + self.text(32,640,"pin"))
        self.see("moving","side","pin")
        self.tang.settle()
        x,y = self.tang.where("moving")
        side, pin = self.tang.where("side"), self.tang.where("pin")
        def pan(key,row,steps=0,data=b""):
            return self.client.call(self.desk, cmd, win, key, row, steps, data=data)[0][0]
        a = struct.pack("<4H",0,0,940,600)
        b = struct.pack("<4H",100,600,940,720)
        for data in [b"",a[:4],a*7,a+a,struct.pack("<4H",10,0,1281,720),struct.pack("<4H",80,0,80,40)]:
            self.assertEqual(self.refused(cmd,win,0,0,0xffffffff,data=data),"OS_E_BAD_VALUE")
        key = pan(0,0,0xffffffff,a+b)
        self.assertEqual(self.refused(cmd,win,key,40,4),"OS_E_BAD_VALUE")
        for r in [720,740]:
            pan(key,r,0,bytes(1280*20*2))
        self.tang.settle()
        sent = len(self.tang.words)
        pan(key,40,4)
        self.tang.settle()
        words = self.tang.words[sent:]
        copies = [i for i, word in enumerate(words) if word == 0x11000000]
        self.assertEqual(len(copies),8)
        for i,step in zip(copies[1::2],(10,20,30,40)):
            self.assertEqual(words[i+1:i+4],[(600+step)<<16|100,600<<16|100,120<<16|840])
        self.assertEqual(self.tang.where("side"),side)
        self.assertEqual(self.tang.where("pin"),pin)
        self.assertEqual(self.tang.where("moving"),(x,y-40))

    def test_pan_partial_height(self) -> None:
        """Шапка и подвал остаются на холсте. Движение и обратный ход читают одну и ту же ленту."""
        self.shell()
        cmd = ABI["SCREEN_PAN"]
        win = self.client.call(self.desk, ABI["SCREEN_OPEN"], 1280, 720, ABI["SCREEN_FULL"], data=b"Band")[0][0]
        self.draw(win, self.fill(0, 0, 1280, 720, 0) + self.text(32, 20, "header") +
                  self.text(32, 280, "moving") + self.text(32, 650, "footer"))
        self.see("header", "moving", "footer")
        self.tang.settle()
        header, footer = self.tang.where("header"), self.tang.where("footer")
        x, y = self.tang.where("moving")

        def pan(key, row, steps=0, data=b""):
            return self.client.call(self.desk, cmd, win, key, row, steps, data=data)[0][0]

        for top, bottom in [(80, 80), (80, 79), (0, 721), (65535, 720)]:
            self.assertEqual(self.refused(cmd, win, 0, 0, top << 16 | bottom), "OS_E_BAD_VALUE")
        key = pan(0, 0, 80 << 16 | 640)
        self.assertNotEqual(key, 0)
        self.assertEqual(self.refused(ABI["SCREEN_PIN"], win, key, 0, 1 << 16 | 1, data=bytes(4)), "OS_E_BUSY")
        self.assertEqual(self.refused(cmd, win, key, 40, 4), "OS_E_BAD_VALUE")
        self.assertEqual(self.refused(cmd, win, key, 0, 11), "OS_E_BAD_VALUE")
        # Под подвалом в ленте другой рисунок. Холст должен сохранить сам подвал.
        red = struct.pack("<H", 0xf800) * (1280 * 20)
        for row in (640, 660, 720, 740):
            pan(key, row, data=red)
        self.tang.settle()
        sent = len(self.tang.words)
        pan(key, 40, 4)
        self.tang.settle()
        words = self.tang.words[sent:]
        self.assertNotIn(0x20000008, words)
        copies = [i for i, word in enumerate(words) if word == 0x11000000]
        self.assertEqual(len(copies), 4)
        for i, step in zip(copies, (10, 20, 30, 40)):
            self.assertEqual(words[i-2] >> 24, 0x20)
            self.assertEqual(words[i-1:i+4], [0x02000007, 0x11000000, (80+step) << 16, 80 << 16, 560 << 16 | 1280])
        self.assertEqual(self.tang.where("header"), header)
        self.assertEqual(self.tang.where("footer"), footer)
        self.assertEqual(self.tang.where("moving"), (x, y-40))
        self.assertEqual(self.tang.color(20, 620), (255, 0, 0))
        pan(key, 80)
        pan(key, 40, 2)
        self.tang.settle()
        self.assertEqual(self.tang.where("header"), header)
        self.assertEqual(self.tang.where("footer"), footer)
        self.assertEqual(self.tang.where("moving"), (x, y))
        self.assertEqual(self.tang.color(20, 620), (0, 0, 0))
        # Начало кадра за пределами подготовленного участка. В экран
        # попадают только строки с 80-й, их необходимо проверить точно.
        key = pan(0, 120, 80 << 16 | 640)
        self.assertEqual(self.refused(cmd, win, key, 39, 2), "OS_E_BAD_VALUE")
        pan(key, 40, 2)
        self.tang.settle()
        self.assertEqual(self.tang.where("header"), header)
        self.assertEqual(self.tang.where("moving"), (x, y+80))
        self.assertEqual(self.tang.where("footer"), footer)
        pan(key, 120, 2)
        self.draw(win, self.text(65, 160, "edit"))
        self.see("edit", "header", "footer")
        self.assertEqual(self.refused(cmd, win, key, 40, 1), "OS_E_BUSY")
        self.assertFalse(self.tang.error or self.tang.overflow, self.tang.failure)

    def test_place_to_draw_in(self) -> None:
        """SCREEN_CLIP: перерисовать кусочек, а рисовать так, будто рисуешь всё. За краями кусочка ничего не меняется."""
        window = self.open(1000, 500, "Музыка")
        clip = lambda x, y, w, h: struct.pack("<HHhhHH", 12, ABI["SCREEN_CLIP"], x, y, w, h)  # noqa: E731
        self.draw(window, self.fill(0, 0, 1000, 500, 0x102030) + self.text(20, 20, "слева") + self.text(500, 20, "справа"))
        self.draw(window, clip(400, 0, 300, 200) + self.fill(0, 0, 1000, 500, 0x4080FF) + clip(0, 0, 0, 0) + self.fill(800, 300, 100, 100, 0xFFFFFF))

        def check() -> None:
            self.see("слева", hidden=["справа"])
            self.tang.settle()
            points = next(s.points for s in self.tang.surfaces.values() if (s.width, s.height) == (1000, 500))  # картинка окна в памяти Tang
            for x, y in ((x, y) for y in range(20, 500, 40) for x in range(20, 1000, 40)):
                inside = lambda x0, y0, x1, y1: x0 <= x < x1 and y0 <= y < y1            # noqa: E731
                wanted = 0x441F if inside(400, 0, 700, 200) else 0xFFFF if inside(800, 300, 900, 400) else 0x1106
                self.assertEqual(points.get((x, y)), wanted, (x, y))

        check()
        whole = [self.open(1200, 600, f"Большое {i}") for i in range(3)]                # память Tang кончилась: картинку окно отдало
        self.see("Большое 2")
        for number in whole:
            self.client.call(self.desk, ABI["SCREEN_CLOSE"], number)
        check()                                                                         # и нарисовало новую — по записи
        self.agrees()

    def test_pointer_does_not_wait_for_the_frame(self) -> None:
        """Указатель — отдельная плоскость, и двигает его свой поток: пока Tang дорисовывает кадр, он успевает за рукой."""
        window = self.open(1000, 500, "Музыка")
        self.hand.to(100, 100)
        self.wait_arrow(96, 98, near=1)
        self.tang.busy = True
        late = []
        for i in range(20):
            self.draw(window, self.fill(0, 0, 1000, 500, i))
            begun, was = time.monotonic(), self.tang.arrow
            self.hand.to(100 + 5 * (i + 1), 100)
            while self.tang.arrow == was:
                self.assertLess(time.monotonic(), begun + 3)
                time.sleep(0.001)
            late.append(time.monotonic() - begun)
            time.sleep(0.01)
        self.tang.busy = False
        self.assertLess(sorted(late)[10], 0.03, late)                                   # кадра он ждал бы десятую долю секунды
        self.wait_arrow(196, 98, near=1)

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

    def test_lost_events_let_everything_go(self) -> None:
        """События мыши потерялись, пока кнопка была нажата: окно за указателем больше не едет, крестик не срабатывает, окно знает, что кнопка отпущена."""
        lost = lambda: self.keyboard.tell(ABI["INPUT_EV_LOST"], 0, 0, 0, 0)              # noqa: E731
        window = self.listen(300, 200, "Письмо")
        x, y = self.place("Письмо")
        for grip in ((x + 4, y - 4), (x + 285, y - 5)):                                 # заголовок и крестик
            self.hand.to(*grip)
            self.hand.press()
            lost()
            self.keyboard.buttons = 0
            self.hand.to(grip[0], grip[1] + 40)
            self.hand.to(*grip)
            self.hand.release()
            self.assertEqual(self.place("Письмо"), (x, y))
        self.assertEqual(self.events(ABI["SCREEN_EV_CLOSE"]), [])
        self.hand.to(x + 40, y + 60)
        self.hand.press()
        self.events(ABI["SCREEN_EV_MOUSE"])
        lost()
        self.assertEqual([a[2] for a in self.events(ABI["SCREEN_EV_MOUSE"])], [0])      # ничего не нажато, и это не щелчок
        self.keyboard.buttons = 0
        self.hand.click(x + 285, y - 5)                                                 # и дальше всё как обычно
        self.assertEqual(self.events(ABI["SCREEN_EV_CLOSE"]), [[window, 0, 0, 0]])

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

    def test_busy_window_loses_nothing(self) -> None:
        """Программа занята — сохраняет файл, — а человек печатает дальше. Очередь порта — 32 события, но ни одна буква не пропадает и не
        меняется местами с соседней."""
        self.listen(300, 200, "Письмо")
        self.see("Письмо")
        for _ in range(4):
            for sign in "abcdefghijklmnopqrstuvwxyz":
                self.keyboard.press(sign)
        time.sleep(0.3)                                                                 # всё это время окно ни разу не заглянуло в порт
        pressed = [arg[1] & 255 for arg in self.events(ABI["SCREEN_EV_KEY"], timeout=3) if arg[1] & ABI["INPUT_PRESSED"]]
        self.assertEqual(pressed, list(range(4, 30)) * 4)
        self.keyboard.press("b")                                                        # и дальше всё идёт как обычно
        self.assertEqual([arg[1] & 255 for arg in self.events(ABI["SCREEN_EV_KEY"])], [5, 5])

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

    def test_place(self) -> None:
        """Мышь, которая знает место: указатель встаёт в эту точку, где бы ни был, а нажатие приходит окну под ним."""
        self.listen(300, 200, "Письмо")
        self.keyboard.place(640, 380)
        inside = self.events(ABI["SCREEN_EV_MOUSE"])[-1]
        self.hand.to(640, 380)                                                          # туда же — обычной мышью
        self.keyboard.move(dx=8)
        self.keyboard.place(640, 380)
        self.assertEqual(self.events(ABI["SCREEN_EV_MOUSE"])[-1][1], inside[1])
        self.keyboard.place(640, 380, buttons=1)
        self.keyboard.place(641, 380, buttons=1)
        self.keyboard.place(641, 380)
        self.assertEqual([a[2] & 0x101 for a in self.events(ABI["SCREEN_EV_MOUSE"])], [0x101, 1, 0x100])
        self.keyboard.place(1279, 719)
        self.keyboard.place(0, 0)
        self.wait_arrow(*self.corner())

    def corner(self) -> tuple[int, int]:
        """Где стрелка, если мышью увести её в левый верхний угол."""
        self.hand.to(0, 0)
        self.tang.settle()
        return self.tang.arrow[:2]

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

    def test_typing_language_is_told(self) -> None:
        """Каким языком печатают, узнаёт тот, кому идут клавиши: окно, а потом лист, который их попросил."""
        code = ABI["SCREEN_EV_LANGUAGE"]
        mark = lambda text: [int.from_bytes(text.encode().ljust(8, b"\0")[i:i + 4], "little") for i in (0, 4)]

        def told(window: int, text: str) -> None:
            got, end = [], time.monotonic() + 5
            while [window, *mark(text), 2] not in got:
                self.assertLess(time.monotonic(), end, got)
                got += self.events(code)

        first = self.listen(300, 200, "Первое")
        told(first, "en")
        self.keyboard.speak(1)
        told(first, "ru")
        told(self.listen(300, 200, "Второе"), "ru")
        self.keyboard.speak(0)                                                          # клавиши теперь у второго: первому об этом знать незачем
        self.assertEqual([arg[0] for arg in self.events(code) if arg[0] == first], [])
        self.shell()                                                                    # лист попросил клавиши — и узнал язык
        sheet = self.sheet(2000, 100, 100, 300, 50, self.box(0, 0, 300, 50, 0xFF000000))
        self.shell_client.call(self.shell_desk, ABI["SCREEN_KEYS"], sheet)
        self.assertEqual(self.told(code), [sheet, *mark("en"), 2])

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
        """Обои отдают память последними: раньше них её отдают окна — они умеют нарисовать себя и без картинки в памяти Tang."""
        self.shell()
        call = lambda code, *args, **more: self.shell_client.call(self.shell_desk, ABI[code], *args, **more)  # noqa: E731
        wall = lambda how="SCREEN_SPARE": call("SCREEN_SHEET", 0xFFFFFF00, 0, 1280 | 720 << 16, ABI[how])[0][0]  # noqa: E731
        number = wall()
        call("SCREEN_DRAW", number, data=self.text(20, 20, "обои"))
        self.see("обои")
        self.hand.click(100, 600, button=2)                                             # мышь обоев не замечает: меню — пустого места
        self.assertEqual(self.told(ABI["SCREEN_EV_MENU"])[:2], [100 | 600 << 16, 0])
        first = self.open(900, 500, "Первое")
        self.client.call(self.desk, ABI["SCREEN_DRAW"], first, data=self.fill(0, 0, 900, 500, 0x202020) + self.text(30, 30, "в первом"))
        call("SCREEN_PLACE", number, 0, 0, 0xFFFFFF00)
        self.see("обои", "в первом")
        second = self.open(1200, 600, "Второе")                                         # обоям, двум окнам сразу памяти Tang не хватает
        self.see("Второе", "обои")                                                      # память отдало первое окно, а не обои
        call("SCREEN_PLACE", number, 0, 0, 0xFFFFFF00)                                  # обои живы: номер их прежний
        self.client.call(self.desk, ABI["SCREEN_RAISE"], first)                         # первое выходит вперёд — и нарисовано по записи
        self.see("в первом", "обои")
        self.client.call(self.desk, ABI["SCREEN_DRAW"], first, data=self.text(30, 60, "дописали"))
        self.client.call(self.desk, ABI["SCREEN_RAISE"], second)                        # и обратно: теперь без картинки первое
        with self.assertRaises(host.OsError) as caught:
            wall()                                                                      # сами обои никого не вытесняют
        self.assertEqual(host.ERRORS[caught.exception.status], "OS_E_NO_MEMORY")
        self.client.call(self.desk, ABI["SCREEN_CLOSE"], second)
        self.see("в первом", "дописали", "обои", hidden=["Второе"])
        call("SCREEN_CLOSE", number)
        wall("SCREEN_PICTURE")                                                          # обычная картинка места не отдаст — его отдаст окно
        third = self.open(1200, 600, "Третье")
        self.see("Третье")
        self.client.call(self.desk, ABI["SCREEN_CLOSE"], third)
        self.see("в первом", "дописали")
        self.client.call(self.desk, ABI["SCREEN_CLOSE"], first)

    def test_wall_comes_after_windows(self) -> None:
        """Экран подняли заново: окна открылись раньше обоев и заняли всю память Tang. Обои всё равно появляются: место им отдают окна, кроме переднего."""
        self.shell()
        call = lambda code, *args, **more: self.shell_client.call(self.shell_desk, ABI[code], *args, **more)  # noqa: E731
        windows = []
        for number in range(3):
            windows.append(self.open(1120, 600, f"Окно {number}"))
            self.draw(windows[-1], self.fill(0, 0, 1120, 600, 0x202020) + self.text(30, 30 + 40 * number, f"строка {number}"))
        wall = call("SCREEN_SHEET", 0xFFFFFF00, 0, 1280 | 720 << 16, ABI["SCREEN_SPARE"])[0][0]
        call("SCREEN_DRAW", wall, data=self.text(4, 4, "обои"))
        self.see("обои", "строка 2")
        self.tang.settle()
        sizes = [(surface.width, surface.height) for number, surface in self.tang.surfaces.items() if number >= 16]
        self.assertIn((1120, 600), sizes)                                               # у переднего окна картинка осталась
        for window, line in zip(windows, ("строка 0", "строка 1")):
            self.client.call(self.desk, ABI["SCREEN_RAISE"], window)
            self.see("обои", line)
        call("SCREEN_PLACE", wall, 0, 0, 0xFFFFFF00)                                    # обои те же

    def test_wall_lies_at_the_end_of_memory(self) -> None:
        """Обои пришли, когда окно уже открыто, окно закрыли и открыли другое, во весь экран: обои остаются те же, их не сгоняют и не рисуют заново."""
        self.shell()
        call = lambda code, *args, **more: self.shell_client.call(self.shell_desk, ABI[code], *args, **more)  # noqa: E731
        first = self.open(800, 500, "Первое")
        wall = call("SCREEN_SHEET", 0xFFFFFF00, 0, 1280 | 720 << 16, ABI["SCREEN_SPARE"])[0][0]
        call("SCREEN_DRAW", wall, data=self.text(4, 4, "обои"))
        self.see("обои", "Первое")
        self.client.call(self.desk, ABI["SCREEN_CLOSE"], first)
        whole = self.client.call(self.desk, ABI["SCREEN_OPEN"], 1280, 720, ABI["SCREEN_FULL"], data="Картина".encode())[0][0]
        self.draw(whole, self.text(600, 300, "картина"))
        self.see("картина")
        call("SCREEN_PLACE", wall, 0, 0, 0xFFFFFF00)                                    # лист жив
        self.client.call(self.desk, ABI["SCREEN_CLOSE"], whole)
        self.see("обои")

    def test_pieces_of_free_memory(self) -> None:
        """Свободной памяти Tang хватает, но она двумя кусками, до окна и после него: окно подвигается, и обои помещаются (31.12.2026 они пропадали)."""
        self.shell()
        call = lambda code, *args, **more: self.shell_client.call(self.shell_desk, ABI[code], *args, **more)  # noqa: E731
        first = self.open(1000, 600, "Первое")
        second = self.open(1000, 600, "Второе")
        self.client.call(self.desk, ABI["SCREEN_DRAW"], second, data=self.fill(0, 0, 1000, 600, 0x202020) + self.text(30, 30, "во втором"))
        self.see("во втором")
        self.client.call(self.desk, ABI["SCREEN_CLOSE"], first)
        number = call("SCREEN_SHEET", 0xFFFFFF00, 0, 1280 | 720 << 16, ABI["SCREEN_SPARE"])[0][0]
        call("SCREEN_DRAW", number, data=self.text(20, 20, "обои"))
        self.see("обои", "во втором", hidden=["Первое"])
        self.client.call(self.desk, ABI["SCREEN_DRAW"], second, data=self.text(30, 60, "дописали"))
        self.see("обои", "во втором", "дописали")

    def test_alt_tab(self) -> None:
        """Alt + Tab ходит по кругу: окна, а за ними рабочий стол. Он в круге всегда — и когда Alt держат, и когда отпускают."""
        self.shell()
        tab = lambda flags=0: self.keyboard.press("\t", ABI["INPUT_ALT"] | flags)
        release = lambda: self.keyboard.tell(ABI["INPUT_EV_KEY"], 1, ABI["INPUT_KEY_LEFT_ALT"], 0, 0)
        names = {}

        def seen() -> tuple[str, str]:
            """Кто впереди и какие окна видны, снизу вверх."""
            front, shown = "стол", ""
            for index in range(len(names)):
                (number, marks, *_), _ = self.shell_client.call(self.shell_desk, ABI["SCREEN_LIST"], index, room=64)
                shown += "" if marks & ABI["SCREEN_HIDDEN"] else names[number]
                front = names[number] if marks & ABI["SCREEN_FRONT"] else front
            return front, shown

        def becomes(*state: str) -> None:
            end = time.monotonic() + 3
            while seen() != state:
                self.assertLess(time.monotonic(), end, (seen(), state))
                time.sleep(0.01)

        tab()                                                                           # окон нет — и переключать нечего
        release()
        self.keyboard.press("win")
        self.assertTrue(self.told(ABI["SCREEN_EV_START"]))                              # клавиши до службы дошли: дальше откроем окно
        names[self.listen(300, 200, "Письмо")] = "А"
        for state in (("стол", ""), ("А", "А"), ("стол", "")):                          # одно окно и стол — по очереди
            tab()
            release()
            becomes(*state)
        names[self.open(300, 200, "Рисунок")] = "Б"                                     # открыли окно — остальные остались свёрнутыми
        becomes("Б", "Б")
        tab()
        becomes("А", "БА")
        release()
        names[self.open(300, 200, "Игра")] = "В"
        becomes("В", "БАВ")
        tab()
        release()
        becomes("А", "БВА")
        for state in (("Б", "ВАБ"), ("стол", ""), ("В", "АБВ"), ("А", "БВА")):          # Alt каждый раз отпускают — круг тот же, стол в нём есть
            tab()
            release()
            becomes(*state)
        for state in (("Б", "ВАБ"), ("стол", ""), ("В", "БАВ"), ("А", "БВА")):          # Alt не отпускают: промелькнувшие окна — на прежние места
            tab()
            becomes(*state)
        release()
        for state in (("В", "БАВ"), ("стол", "")):                                      # с Shift — обратно
            tab(ABI["INPUT_SHIFT"])
            release()
            becomes(*state)
        self.see(hidden=["Письмо", "Рисунок", "Игра"])
        tab()                                                                           # со стола — дальше по кругу; остальные тоже вернулись
        release()
        becomes("В", "БАВ")
        self.see("Игра")
        self.shell_client.call(self.shell_desk, ABI["SCREEN_RAISE"], next(number for number, name in names.items() if name == "Б"))
        becomes("Б", "АВБ")                                                             # вперёд вышло другое окно — круг начинается с него
        for state in (("В", "АБВ"), ("А", "БВА"), ("стол", "")):
            tab()
            release()
            becomes(*state)

    def stands(self) -> list:
        """Окна снизу вверх: заголовок, свёрнуто ли, где стоит."""
        found = []
        try:
            while True:
                (_, marks, at, _), title = self.shell_client.call(self.shell_desk, ABI["SCREEN_LIST"], len(found), room=64)
                found.append((title.decode(), bool(marks & ABI["SCREEN_HIDDEN"]), struct.unpack("<hh", struct.pack("<I", at))))
        except host.OsError:
            pass                                                                        # больше окон нет
        return found

    def test_windows_return_as_they_stood(self) -> None:
        """Размер картинки сменили — программы открыли свои окна снова, кто раньше, кто позже. А стоят окна, как стояли: в том же порядке, сдвинутое — в
        стороне, свёрнутое — свёрнуто. И новое окно, как всегда, выше всех."""
        self.shell()
        programs = {}
        for name in "АБВГ":
            client = host.Client(name, host.PROGRAM)
            self.addCleanup(client.stop)
            programs[name] = (client, client.open("screen"))
        numbers = {name: self.open(300, 200, name, program) for name, program in programs.items()}
        shell = lambda what, name: self.shell_client.call(self.shell_desk, ABI[what], numbers[name])                # noqa: E731
        shell("SCREEN_HIDE", "Б")
        shell("SCREEN_RAISE", "А")                                                      # снизу вверх: Б (свёрнуто), В, Г, А
        x, y = self.place("А")
        self.hand.to(x + 60, y + 8)
        self.hand.press()
        self.hand.to(x - 140, y + 108)
        self.hand.release()
        self.wait_for(lambda: self.stands()[-1][2][0] < 400)
        stood = self.stands()
        self.assertEqual([(name, hidden) for name, hidden, _ in stood], [("Б", True), ("В", False), ("Г", False), ("А", False)])
        raised = lambda: self.client.call(self.desk, ABI["SCREEN_STATE"], room=96)[0][3]                             # noqa: E731

        def again(size: str | None, order: str) -> list:
            """Экран другого размера; окна открывают в таком порядке."""
            was = raised()
            self.settings.put("screen.size", size)
            self.wait_for(lambda: raised() != was)
            for name in order:
                numbers[name] = self.open(300, 200, name, programs[name])
            return self.stands()

        self.assertEqual([row[:2] for row in again("90", "АБГВ")], [row[:2] for row in stood])
        self.assertEqual(again(None, "ВГАБ"), stood)                                    # вернулись — и всё точно на прежних местах
        self.open(300, 200, "Новое")
        self.assertEqual([name for name, *_ in self.stands()], ["Б", "В", "Г", "А", "Новое"])
        again("90", "В")                                                                # остальные открыть не успели, а новое уже есть
        self.open(300, 200, "Ещё")
        for name in "ГАБ":
            numbers[name] = self.open(300, 200, name, programs[name])
        self.assertEqual([row[:2] for row in self.stands()], [("Б", True), ("В", False), ("Г", False), ("А", False), ("Ещё", False)])

        # Программа сама меняет окно на другое, пошире: оно — на том же месте среди остальных, и свёрнутое не разворачивается.
        for name in "ВБ":
            client, desk = programs[name]
            client.call(desk, ABI["SCREEN_CLOSE"], numbers[name], ABI["SCREEN_AGAIN"])
            numbers[name] = self.open(340, 200, name, programs[name])
        self.assertEqual([row[:2] for row in self.stands()], [("Б", True), ("В", False), ("Г", False), ("А", False), ("Ещё", False)])
        client, desk = programs["В"]
        client.call(desk, ABI["SCREEN_CLOSE"], numbers["В"])                            # а просто закрыла и открыла — окно новое
        self.open(300, 200, "В", programs["В"])
        self.assertEqual(self.stands()[-1][0], "В")

    def test_whole_screen_returns_among_windows(self) -> None:
        """То же с программой на весь экран: окно, которое было над ней, снова над ней, а которое под ней — под ней."""
        self.shell()
        low, high = self.open(300, 200, "Снизу"), None
        full = lambda: self.client.call(self.desk, ABI["SCREEN_OPEN"], 0, 0, ABI["SCREEN_FULL"], data="Весь экран".encode())[0][0]  # noqa: E731
        whole = full()
        other = host.Client("other", host.PROGRAM)
        self.addCleanup(other.stop)
        program = (other, other.open("screen"))
        high = self.open(300, 200, "Сверху", program)
        self.assertEqual([name for name, *_ in self.stands()], ["Снизу", "Весь экран", "Сверху"])
        self.settings.put("screen.size", "90")
        self.wait_for(lambda: not self.stands())
        self.open(300, 200, "Сверху", program)                                          # раньше той, над которой стояло
        whole = full()
        self.open(300, 200, "Снизу")
        self.assertEqual([name for name, *_ in self.stands()], ["Снизу", "Весь экран", "Сверху"])
        self.see("Сверху", hidden=["Снизу"])
        self.client.call(self.desk, ABI["SCREEN_CLOSE"], whole)
        self.see("Сверху")
        self.assertNotEqual(low, high)

    def test_win_and_wheel(self) -> None:
        """Клавиша Windows и колесо — то же, что Alt + Tab: на себя — следующая задача, от себя — предыдущая. Окну под указателем колесо при этом не
        достаётся, и «Пуск» потом не открывается. Вопрос такое колесо не бросает."""
        self.shell()
        gui, pressed = ABI["INPUT_KEY_LEFT_GUI"], ABI["INPUT_PRESSED"] | ABI["INPUT_GUI"]
        win = lambda down: self.keyboard.tell(ABI["INPUT_EV_KEY"], 1, gui | (pressed if down else 0), 0, 0)      # noqa: E731
        wheel = lambda by: self.keyboard.move(wheel=by)                                 # noqa: E731
        names = {self.open(300, 200, name): name for name in ("Письмо", "Рисунок")}
        last = self.listen(300, 200, "Игра")
        names[last] = "Игра"

        def becomes(name: str) -> None:
            def front() -> str:
                for index in range(3):
                    number, marks, *_ = self.shell_client.call(self.shell_desk, ABI["SCREEN_LIST"], index, room=64)[0]
                    if marks & ABI["SCREEN_FRONT"]: return names[number]
                return "стол"
            self.wait_for(lambda: front() == name)

        becomes("Игра")
        place = self.place("Игра")
        self.hand.to(place[0] + 20, place[1] + 20)
        self.events(ABI["SCREEN_EV_MOUSE"])
        win(True)
        for by, name in ((-1, "Рисунок"), (-1, "Письмо"), (-1, "стол"), (-1, "Игра"), (1, "стол"), (1, "Письмо"), (-2, "Игра"), (-4, "Игра")):
            wheel(by)
            becomes(name)
        self.events(ABI["SCREEN_EV_START"])
        win(False)
        self.assertFalse(self.told(ABI["SCREEN_EV_START"], 0.4))                         # клавиша была не одна: «Пуск» не открывается
        turned = [arg for arg in self.events(ABI["SCREEN_EV_MOUSE"]) if arg[2] >> 16]
        self.assertEqual(turned, [])                                                    # окну колесо не досталось
        wheel(-1)
        self.assertTrue(any(arg[2] >> 16 for arg in self.events(ABI["SCREEN_EV_MOUSE"])))  # а без клавиши — как всегда
        becomes("Игра")
        question = self.sheet(2000, 100, 100, 300, 50, self.box(0, 0, 300, 50, 0xFF000000))
        self.shell_client.call(self.shell_desk, ABI["SCREEN_KEYS"], question, 0)
        win(True)
        wheel(-1)
        win(False)
        time.sleep(0.2)
        becomes("Игра")
        self.shell_client.call(self.shell_desk, ABI["SCREEN_KEYS"], question, 1)        # а плиту — громкость, погоду — бросает, и та закроется по Alt + Tab
        win(True)
        wheel(-1)
        keys = []
        while arg := self.told(ABI["SCREEN_EV_KEY"], 0.4):
            keys += [arg[1]] * (arg[0] == question)
        self.assertTrue(any(key & 0xFF == ABI["INPUT_KEY_TAB"] and key & ABI["INPUT_ALT"] for key in keys), keys)
        win(False)
        becomes("Рисунок")
        self.keyboard.press("win")
        self.assertTrue(self.told(ABI["SCREEN_EV_START"]))

    def test_alt_tab_leaves_a_plate(self) -> None:
        """Открыта плита оболочки — громкость, погода: Alt + Tab уходит от неё к следующей задаче, а плите приходит эта клавиша, чтобы она
        закрылась. Окон нет — плита остаётся. Вопрос, на который надо ответить, Alt + Tab не бросает."""
        self.shell()
        tab = lambda: self.keyboard.press("\t", ABI["INPUT_ALT"])                       # noqa: E731
        front = lambda number: tuple(self.shell_client.call(self.shell_desk, ABI["SCREEN_LIST"], number, room=64)[0])  # noqa: E731

        def plate(light: int) -> int:
            number = self.sheet(2000, 100, 100, 300, 50, self.box(0, 0, 300, 50, 0xFF000000))
            self.shell_client.call(self.shell_desk, ABI["SCREEN_KEYS"], number, light)
            return number

        def key(number: int) -> bool:
            """Пришла ли плите клавиша Tab."""
            while arg := self.told(ABI["SCREEN_EV_KEY"], 0.4):
                if arg[0] == number and arg[1] & 0xFF == ABI["INPUT_KEY_TAB"]: return True
            return False

        volume = plate(1)
        tab()
        self.assertFalse(key(volume))                                                   # окон нет: идти некуда
        self.keyboard.press("a")
        self.assertEqual(self.told(ABI["SCREEN_EV_KEY"])[0], volume)                    # клавиши по-прежнему у плиты
        self.shell_client.call(self.shell_desk, ABI["SCREEN_CLOSE"], volume)
        first, second = self.listen(300, 200, "Письмо"), self.listen(300, 200, "Рисунок")
        self.assertEqual(front(1)[:2], (second, ABI["SCREEN_FRONT"]))
        volume = plate(1)
        tab()
        self.assertTrue(key(volume))
        self.wait_for(lambda: front(1)[:2] == (first, ABI["SCREEN_FRONT"]))
        self.events(ABI["SCREEN_EV_KEY"])
        self.keyboard.press("b")                                                        # плита ещё не закрылась, а клавиши уже у окна
        self.assertEqual([arg[0] for arg in self.events(ABI["SCREEN_EV_KEY"])][:1], [first])
        self.shell_client.call(self.shell_desk, ABI["SCREEN_CLOSE"], volume)
        question = plate(0)
        tab()
        self.assertTrue(key(question))
        time.sleep(0.2)
        self.assertEqual(front(1)[:2], (first, ABI["SCREEN_FRONT"]))                    # никуда не ушли
        self.keyboard.press("c")
        self.assertEqual(self.told(ABI["SCREEN_EV_KEY"])[0], question)

    def wait_for(self, check) -> None:
        end = time.monotonic() + 3
        while not check():
            self.assertLess(time.monotonic(), end)
            time.sleep(0.01)

    def test_shell_events(self) -> None:
        self.shell()
        self.keyboard.press("win")
        self.assertTrue(self.told(ABI["SCREEN_EV_START"]))
        self.keyboard.press("esc", ABI["INPUT_CTRL"])
        self.assertTrue(self.told(ABI["SCREEN_EV_START"]))
        self.hand.click(100, 200, button=2)
        self.assertEqual(self.told(ABI["SCREEN_EV_MENU"])[:2], [100 | 200 << 16, 0])
        window = self.listen(300, 200, "Окно")
        self.assertTrue(self.told(ABI["SCREEN_EV_WINDOWS"]))
        x, y = self.place("Окно")
        self.hand.click(x + 50, y + 50, button=2)
        self.assertEqual(self.told(ABI["SCREEN_EV_MENU"])[:2], [x + 50 | y + 50 << 16, window])
        (number, marks, *_), title = self.shell_client.call(self.shell_desk, ABI["SCREEN_LIST"], 0, room=64)
        self.assertEqual((number, marks, title), (window, ABI["SCREEN_FRONT"], "Окно".encode()))
        self.shell_client.call(self.shell_desk, ABI["SCREEN_HIDE"], window)
        self.see(hidden=["Окно"])
        self.assertEqual(self.shell_client.call(self.shell_desk, ABI["SCREEN_LIST"], 0, room=64)[0][1], ABI["SCREEN_HIDDEN"])
        self.assertEqual([a[:2] for a in self.events(ABI["SCREEN_EV_SHOWN"])], [[window, 0]])               # окну сказали: тебя не видно
        self.shell_client.call(self.shell_desk, ABI["SCREEN_RAISE"], window)
        self.see("Окно")
        self.assertEqual([a[:2] for a in self.events(ABI["SCREEN_EV_SHOWN"])], [[window, 1]])
        named = self.open(200, 100, "folder\tПапка")                                    # перед заголовком окно назвало свой значок
        self.see("Папка", hidden=["folder"])
        ret, title = self.shell_client.call(self.shell_desk, ABI["SCREEN_LIST"], 1, room=64)
        self.assertEqual((ret[:2], title), ([named, ABI["SCREEN_FRONT"]], "folder\tПапка".encode()))
        self.assertGreater(min(ret[2] & 0xFFFF, ret[2] >> 16), 0)                        # где на экране внутренность окна
        self.told(ABI["SCREEN_EV_WINDOWS"])
        self.client.call(self.desk, ABI["SCREEN_TITLE"], named, data="Другая страница".encode())
        self.see("Другая страница", hidden=["Папка"])
        self.assertTrue(self.told(ABI["SCREEN_EV_WINDOWS"]))                             # панель задач тоже узнала
        title = self.shell_client.call(self.shell_desk, ABI["SCREEN_LIST"], 1, room=64)[1]
        self.assertEqual(title, "folder\tДругая страница".encode())                      # значок остался прежним
        with self.assertRaises(host.OsError):                                          # чужое окно не переименовать
            self.shell_client.call(self.shell_desk, ABI["SCREEN_TITLE"], named, data="Чужая".encode())
        self.client.call(self.desk, ABI["SCREEN_CLOSE"], named)
        self.see(hidden=["Другая страница"])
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

    def test_full_picture_survives_low_memory(self) -> None:
        """Память понадобилась во время паузы. Запись ушла, картинка в Tang остаётся и после сворачивания."""
        screen = self.parts[-1]
        self.shell()
        whole = self.client.call(self.desk, ABI["SCREEN_OPEN"], 1280, 720, ABI["SCREEN_FULL"], data=b"Photo")[0][0]
        self.tang.settle()
        start = screen.memory()[0]
        band = struct.pack("<I", 0xF800F800) * (640 * 24)
        for y in range(0, 720, 24):
            self.draw(whole, struct.pack("<HHhhHH", 12 + len(band), ABI["SCREEN_PIXELS"], 0, y, 1280, 24) + band)
        self.tang.settle()
        self.assertGreater(screen.memory()[0] - start, 1500 * 1024)
        screen.room(screen.memory()[0] + (4 << 20))
        end = time.monotonic() + 6
        while screen.memory()[0] - start > 512 * 1024:
            self.assertLess(time.monotonic(), end, screen.memory())
            time.sleep(0.05)
        screen.room(0)
        self.shell_client.call(self.shell_desk, ABI["SCREEN_HIDE"], whole)
        for number in range(3):
            self.open(1200, 640, f"Окно {number}")
        self.draw(whole, self.text(600, 300, "подпись"))
        self.shell_client.call(self.shell_desk, ABI["SCREEN_RAISE"], whole)
        self.see("подпись")
        self.assertEqual([self.tang.color(20, y) for y in (100, 400, 715)], [(255, 0, 0)] * 3)

    def test_hidden_window_keeps_a_large_picture(self) -> None:
        """Свёрнутое окно лишилось места в памяти Tang и рисует себя дальше: полный экран готовых точек — это 1,8 МБ, и они не теряются."""
        self.shell()
        whole = self.client.call(self.desk, ABI["SCREEN_OPEN"], 1280, 720, ABI["SCREEN_FULL"], data="Картина".encode())[0][0]
        self.shell_client.call(self.shell_desk, ABI["SCREEN_HIDE"], whole)
        for number in range(3):
            self.open(1200, 640, f"Окно {number}")                                      # эти заняли его место
        band = struct.pack("<I", 0xF800F800) * (640 * 24)
        for y in range(0, 720, 24):
            self.draw(whole, struct.pack("<HHhhHH", 12 + len(band), ABI["SCREEN_PIXELS"], 0, y, 1280, 24) + band)
        self.draw(whole, self.text(600, 300, "подпись"))
        self.shell_client.call(self.shell_desk, ABI["SCREEN_RAISE"], whole)
        self.see("подпись")
        self.assertEqual([self.tang.color(20, y) for y in (100, 400, 715)], [(255, 0, 0)] * 3)

    def test_room_for_windows(self) -> None:
        self.shell()
        self.shell_client.call(self.shell_desk, ABI["SCREEN_EDGES"], 0, 0, 0, 60)
        self.assertEqual(self.client.call(self.desk, ABI["SCREEN_ROOM"])[0][:2], [0, 1280 | 660 << 16])
        self.open(1000, 610, "Высокое")
        self.assertEqual(self.place("Высокое")[1] < 40, True)
        self.open(1000, 680, "Выше панели")                                             # на свободном месте не помещается — лишь бы на экране
        self.see("Выше панели")

    def test_windows_step_aside_for_a_panel(self) -> None:
        """Панель появилась или встала с другой стороны — окна из-под неё выходят, а уведённое за край рукой остаётся, где оставили."""
        self.shell()
        edges = lambda *by: self.shell_client.call(self.shell_desk, ABI["SCREEN_EDGES"], *by)     # noqa: E731
        low = self.open(600, 400, "Внизу")
        x, y = self.place("Внизу")
        self.hand.drag(x + 4, y - 4, x + 4, y + 300)                                    # половина окна — за краем экрана
        left = self.place("Внизу")
        self.assertGreater(left[1], y + 200)
        edges(0, 0, 0, 50)
        self.assertEqual(self.place("Внизу"), left)
        self.client.call(self.desk, ABI["SCREEN_CLOSE"], low)
        edges(0, 0, 0, 0)
        self.open(600, 640, "Высокое")
        x, y = self.place("Высокое")
        self.hand.drag(x + 4, y - 4, x + 4, y + 16)                                     # низ окна — у самого края экрана
        before = self.place("Высокое")
        edges(0, 0, 0, 50)
        after = self.place("Высокое")
        self.assertEqual(after[0], before[0])
        self.assertLess(after[1], before[1])
        edges(0, 40, 0, 0)                                                              # панель теперь сверху — заголовок не под ней
        self.assertGreater(self.place("Высокое")[1], 40)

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
        self.agrees()
        self.assertGreater(len(self.tang.seen("letters")), 20)


if __name__ == "__main__":
    unittest.main()
