"""Служба input: настоящая служба, а источники устройств, слушатели и настройки — из Python."""
import struct
import sys
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "host")]

import host                                                                             # noqa: E402
from fakes import Settings                                                              # noqa: E402
from host import ABI, Client, Module, OsError, advance                                  # noqa: E402

I = {name[6:]: value for name, value in ABI.items() if name.startswith("INPUT_")}       # noqa: E741
KEYBOARD, MOUSE, JOYSTICK, GAMEPAD = (I[k] for k in ("KEYBOARD", "MOUSE", "JOYSTICK", "GAMEPAD"))
SHIFT, CTRL, ALT, GUI = 1, 2, 4, 8
A, B, C, E, U, Y, Z, ONE, ENTER, SPACE, GRAVE, CAPS, NUM, PAD1, PAD5, PAD_SLASH = 4, 5, 6, 8, 24, 28, 29, 30, 40, 44, 53, 57, 83, 89, 93, 84
F1 = 58
L_CTRL, L_SHIFT, L_ALT, L_GUI, R_CTRL, R_SHIFT, R_ALT = 224, 225, 226, 227, 228, 229, 230
END = 77
EN, RU, IT, GB, DE, FR, ES, UK, BE = range(9)
KINDS = {I[k]: k[3:].lower() for k in I if k.startswith("EV_")}


def signed(value: int) -> int:
    return (value & 0xFFFF) - (value & 0x8000) * 2


def event(code: int, device: int, a: int, b: int, at: int) -> dict:
    e = {"kind": KINDS[code], "device": device, "time": at}
    if code == I["EV_KEY"]:
        return e | {"key": a & 0xFF, "pressed": bool(a & 0x100), "repeated": bool(a & 0x200), "mods": a >> 16, "sign": chr(b) if b else ""}
    if code == I["EV_MOUSE"]:
        return e | {"x": signed(a), "y": signed(a >> 16), "wheel": signed(b), "buttons": b >> 16 & 0xFF, "side": signed(b >> 16) >> 8}
    if code == I["EV_JOYSTICK"]:
        return e | {"buttons": a, "x": signed(b), "y": signed(b >> 16)}
    return e | {"value": a, "more": b}


def keys(events: list) -> list:
    return [(e["key"], e["pressed"]) for e in events if e["kind"] == "key"]


def signs(events: list) -> str:
    return "".join(e["sign"] for e in events if e["kind"] == "key" and e["pressed"])


class Listener(Client):
    def __init__(self, device: int = 0, name: str = "listener", kind: int = host.SERVICE, rights: str = "input", watch: bool = False) -> None:
        super().__init__(name, kind, rights)
        self.link, self.news = self.open("input"), self.port()
        self.call(self.link, I["WATCH" if watch else "LISTEN"], device, give=self.news)

    def events(self) -> list[dict]:
        """Всё, что пришло. Служба отвечает на вызов после всех своих событий: раз ответила — новых не будет."""
        out = []
        while True:
            self.call(self.link, I["LANGUAGE"])
            batch = []
            while got := self.receive(self.news, 0):
                batch.append(event(got[0].code, *got[0].arg))
            if not batch:
                return out
            out += batch
            advance(10)                                                                 # у службы могло остаться то, что не поместилось


class Source(Client):
    def __init__(self, name: str = "source", kind: int = host.SERVICE) -> None:
        super().__init__(name, kind, "input.source")
        self.link, self.lights = self.open("input"), self.port()

    def attach(self, kind: int, name: str = "x", marks: int = 0, lights: bool = False) -> int:
        return self.call(self.link, I["ATTACH"], kind, marks, data=name.encode(), give=self.lights if lights else 0)[0][0]

    def feed(self, *items: tuple) -> None:
        """items — (устройство, вид, код, x, y, колесо)."""
        self.call(self.link, I["FEED"], data=b"".join(struct.pack("<IBBHHH", d, k, c, x & 0xFFFF, y & 0xFFFF, w & 0xFFFF) for d, k, c, x, y, w in items))

    def press(self, device: int, *codes: int) -> None:
        self.feed(*((device, KEYBOARD, c, 1, 0, 0) for c in codes))

    def release(self, device: int, *codes: int) -> None:
        self.feed(*((device, KEYBOARD, c, 0, 0, 0) for c in codes))

    def lit(self) -> list[tuple]:
        out = []
        while got := self.receive(self.lights, 50):
            out.append(tuple(got[0].arg[:2]))
        return out


class InputTest(unittest.TestCase):
    settings_at_start: dict = {}

    def setUp(self) -> None:
        self.settings = Settings(**self.settings_at_start)
        self.service = Module("input")
        self.f, self.l = Source(), Listener()

    def tearDown(self) -> None:
        for part in (self.f, self.l, self.service, self.settings):
            part.stop()

    def attach(self, *args, **more) -> int:
        number = self.f.attach(*args, **more)
        self.l.events()
        return number

    def choose(self, **values) -> None:
        """Человек сменил настройки; дождаться, пока служба их возьмёт."""
        for key, value in values.items():
            last = self.settings.asked.count("input.numlock")                           # её служба читает последней
            self.settings.put("input." + key, value)
            end = time.time() + 5
            while self.settings.asked.count("input.numlock") == last and time.time() < end:
                time.sleep(0.002)
        self.language()                                                                 # ответила — значит, и применила

    def language(self) -> int:
        return self.l.call(self.l.link, I["LANGUAGE"])[0][0]

    def typed(self, keyboard: int, *codes: int) -> str:
        """Что напечатают эти клавиши. Клавиша с признаками — кортеж: (Shift, A)."""
        for one in codes:
            chord = one if isinstance(one, tuple) else (one,)
            self.f.press(keyboard, *chord)
            self.f.release(keyboard, *reversed(chord))
        return signs(self.l.events())


class DevicesTest(InputTest):
    def test_two_keyboards_do_not_mix(self) -> None:
        one, two = self.attach(KEYBOARD), self.attach(KEYBOARD)
        self.assertNotEqual(one, two)
        self.f.press(one, L_SHIFT)
        self.f.press(two, A)                                                            # Shift держат на другой клавиатуре
        self.f.press(one, A)
        self.f.press(two, CAPS)
        self.f.release(one, A, L_SHIFT)
        self.f.press(one, B)                                                            # Caps Lock включён на другой
        self.f.press(two, B)
        events = self.l.events()
        self.assertEqual([(e["device"], e["sign"]) for e in events if e["sign"] and e["pressed"]], [(two, "a"), (one, "A"), (one, "b"), (two, "B")])
        self.assertEqual([e["mods"] for e in events if e["key"] == A and e["pressed"]], [0, SHIFT])

    def test_same_key_on_two_keyboards(self) -> None:
        one, two = self.attach(KEYBOARD), self.attach(KEYBOARD)
        self.f.press(one, A), self.f.press(two, A), self.f.release(one, A), self.f.release(two, A)
        self.assertEqual([(e["device"], e["pressed"]) for e in self.l.events()], [(one, True), (two, True), (one, False), (two, False)])

    def test_two_mice_and_two_joysticks(self) -> None:
        mice, sticks = [self.attach(MOUSE) for _ in range(2)], [self.attach(JOYSTICK) for _ in range(2)]
        self.f.feed((mice[0], MOUSE, 1, 5, -3, 0), (mice[1], MOUSE, 0, -7, 0, 2), (mice[0], MOUSE, 0, 0, 0, 0),
                    (sticks[1], JOYSTICK, 16, 0, 0, 0), (sticks[0], JOYSTICK, 2, -100, 100, 0), (sticks[1], JOYSTICK, 0, 0, 0, 0))
        self.assertEqual([(e["device"], e["buttons"], e["x"], e["y"]) for e in self.l.events()],
                         [(mice[0], 1, 5, -3), (mice[1], 0, -7, 0), (mice[0], 0, 0, 0), (sticks[1], 16, 0, 0), (sticks[0], 2, -100, 100), (sticks[1], 0, 0, 0)])

    def test_side_wheel(self) -> None:
        mouse = self.attach(MOUSE)
        self.f.feed((mouse, MOUSE, 2, 0, 0, 0), (mouse, I["SIDE_WHEEL"], 0, -300, 0, 0), (mouse, I["SIDE_WHEEL"], 0, 0, 0, 0))
        self.assertEqual([(e["buttons"], e["side"]) for e in self.l.events()], [(2, 0), (2, -128)])

    def test_gamepad(self) -> None:
        pad = self.attach(GAMEPAD)
        self.f.feed((pad, GAMEPAD, 1, 1, 0, 0), (pad, GAMEPAD, 1, 1, 0, 0), (pad, GAMEPAD, I["AXIS_Y"], -32768, 0, 0), (pad, GAMEPAD, I["PAD_UP"], 1, 0, 0), (pad, 0, 0, 0, 0, 0))
        self.assertEqual([(e["kind"], e["value"], e["more"]) for e in self.l.events()],
                         [("button", 0x101, 0), ("axis", I["AXIS_Y"], 0xFFFF8000), ("button", 0x100 | I["PAD_UP"], 0), ("button", 1, 0), ("button", I["PAD_UP"], 0)])

    def test_listening_to_one_device(self) -> None:
        one, two = self.attach(KEYBOARD), self.attach(KEYBOARD)
        only = Listener(two)
        self.f.press(one, A), self.f.press(two, B)
        self.assertEqual(keys(only.events()), [(B, True)])
        self.assertEqual(keys(self.l.events()), [(A, True), (B, True)])
        only.stop()

    def test_program_from_a_disk(self) -> None:
        """Программа с диска с правом input слышит одни джойстики: чужие клавиши, а там бывают и пароли, ей ни к чему. И язык за человека не сменит."""
        k, m, j, g = (self.attach(kind) for kind in (KEYBOARD, MOUSE, JOYSTICK, GAMEPAD))
        game = Client("game", host.PROGRAM, "input").placed("/evo/APPS/Game.app")
        link, port = game.open("input"), game.port()
        game.call(link, I["LISTEN"], 0, give=port)
        self.f.press(k, A), self.f.release(k, A)
        self.f.feed((m, MOUSE, 1, 5, 5, 0), (j, JOYSTICK, 16, 0, 0, 0), (g, GAMEPAD, 1, 1, 0, 0))
        heard = []
        while got := game.receive(port, 300):
            heard.append(event(got[0].code, *got[0].arg))
        self.assertEqual([one["device"] for one in heard if one["kind"] not in ("attached", "language", "locks")], [j, g])
        self.f.call(self.f.link, I["DETACH"], m), self.f.call(self.f.link, I["DETACH"], j)
        self.assertEqual([one["device"] for one in map(lambda got: event(got[0].code, *got[0].arg), iter(lambda: game.receive(port, 300), None)) if one["kind"] == "detached"], [j])
        with self.assertRaises(OsError) as denied:
            game.call(link, I["LANGUAGE"], 1, RU)
        self.assertEqual(denied.exception.status, ABI["OS_E_DENIED"])
        self.assertIn((A, True), keys(self.l.events()))
        game.stop()

    def test_news_without_keys(self) -> None:
        """Подписка на новости права не требует: в них нет ничего, что человек печатает."""
        news = Listener(name="widget", kind=host.PROGRAM, rights="", watch=True)
        k, m = self.f.attach(KEYBOARD), self.f.attach(MOUSE)
        self.f.press(k, L_SHIFT, L_CTRL, A), self.f.release(k, A, L_CTRL, L_SHIFT)
        self.f.press(k, L_SHIFT, L_CTRL), self.f.release(k, L_CTRL, L_SHIFT)
        self.f.feed((m, MOUSE, 1, 5, 5, 0))
        self.f.call(self.f.link, I["DETACH"], m)
        # Первая клавиша: на этой клавиатуре начали печатать — о её Caps Lock и Num Lock узнают те, кто следит (без самих клавиш).
        self.assertEqual([(e["kind"], e["device"], e["value"]) for e in news.events()],
                         [("attached", k, KEYBOARD), ("attached", m, MOUSE), ("locks", k, 0), ("language", k, RU), ("detached", m, MOUSE)])
        self.assertEqual(tuple(news.call(news.link, I["LOCKS"])[0][:2]), (k, 0))
        self.f.press(k, CAPS), self.f.release(k, CAPS), self.f.press(k, NUM), self.f.release(k, NUM)
        self.assertEqual([(e["kind"], e["device"], e["value"]) for e in news.events()],
                         [("locks", k, I["LIGHT_CAPS"]), ("locks", k, I["LIGHT_CAPS"] | I["LIGHT_NUM"])])
        self.assertEqual(tuple(news.call(news.link, I["LOCKS"])[0][:2]), (k, I["LIGHT_CAPS"] | I["LIGHT_NUM"]))   # спросить может любой
        for code, args in ((I["LISTEN"], ()), (I["LANGUAGE"], (1, RU))):
            with self.assertRaises(OsError) as denied:
                news.call(news.link, code, *args, give=news.port())
            self.assertEqual(denied.exception.status, ABI["OS_E_DENIED"])
        news.stop()

    def test_device_unplugged_with_keys_down(self) -> None:
        k, m = self.attach(KEYBOARD, "Клавиатура USB"), self.attach(MOUSE)
        self.f.press(k, L_SHIFT, A)
        self.f.feed((m, MOUSE, 3, 0, 0, 0))
        self.l.events()
        stranger = Source("stranger")
        with self.assertRaises(OsError):                                                # чужое устройство
            stranger.call(stranger.link, I["DETACH"], k)
        self.f.call(self.f.link, I["DETACH"], k)
        events = self.l.events()
        self.assertEqual(sorted(keys(events)), [(A, False), (L_SHIFT, False)])
        self.assertEqual((events[-1]["kind"], events[-1]["device"], events[-1]["value"]), ("detached", k, KEYBOARD))
        advance(2000)
        self.f.press(k, B)                                                              # от него уже ничего не принимают
        stranger.press(m, A)
        stranger.feed((m, MOUSE, 0, 5, 5, 0))                                           # и за чужое говорить нельзя
        self.f.feed((m, KEYBOARD, A, 1, 0, 0))                                          # и вид устройства — тот, что объявлен
        self.assertEqual(self.l.events(), [])
        self.f.stop()                                                                   # источник упал
        time.sleep(0.05)
        self.assertEqual([(e["kind"], e.get("buttons")) for e in self.l.events()], [("mouse", 0), ("detached", None)])
        stranger.stop()

    def test_list_of_devices(self) -> None:
        names = [self.attach(KEYBOARD, "Клавиатура"), self.attach(MOUSE, "Мышь" * 20), self.attach(JOYSTICK, "", marks=2)]
        self.f.call(self.f.link, I["DETACH"], names[0])
        seen = []
        with self.assertRaises(OsError) as end:
            while True:
                ret, data = self.l.call(self.l.link, I["DEVICES"], len(seen), room=64)
                seen.append((*ret[:3], data.decode()))
        self.assertEqual(end.exception.status, ABI["OS_E_NOT_FOUND"])
        self.assertEqual(seen, [(names[1], MOUSE, 0, ("Мышь" * 20)[:23]), (names[2], JOYSTICK, 2, "")])

    def test_no_more_places(self) -> None:
        """Мест 32. Программе — 6, а когда таких программ несколько — меньше; службе — половина. Слушатель у стенда уже один."""
        def many(who: Client, code: int, *args) -> int:
            for count in range(100):
                try:
                    who.call(who.link, code, *args, give=who.port() if code == I["LISTEN"] else 0)
                except OsError as error:
                    self.assertEqual(error.status, ABI["OS_E_FULL"])
                    return count
            return 100

        def one(kind: int) -> Client:
            who = Client("one", kind, "input input.source")
            who.link = who.open("input")
            self.addCleanup(who.stop)
            return who
        for code, args, taken in ((I["ATTACH"], (MOUSE,), 0), (I["LISTEN"], (), 1)):
            crowd = [one(host.PROGRAM) for _ in range(5)]
            self.assertEqual([many(who, code, *args) for who in crowd], [6, 5, 4, 3, 2])
            self.assertEqual(many(one(host.SERVICE), code, *args), (33 - 20 - taken) // 2)
            self.assertGreater(many(one(host.SERVICE), code, *args), 0)
            crowd[0].stop()
            time.sleep(0.05)
            self.assertGreater(many(one(host.PROGRAM), code, *args), 0)

    def test_slow_listener(self) -> None:
        """Программа не забирает события: сдвиги мыши складываются, а клавиши ждут; переполнилось — сказано LOST."""
        k, m = self.attach(KEYBOARD), self.attach(MOUSE)
        for _ in range(40):                                                             # порт полон
            self.f.press(k, B), self.f.release(k, B)
        before = len(self.l.events())
        self.assertEqual(before, 80)
        for _ in range(16):
            self.f.press(k, B), self.f.release(k, B)
        self.f.press(k, A)
        self.f.feed(*[(m, MOUSE, 0, 3, -2, 1)] * 500)
        self.f.release(k, A)
        events = self.l.events()[32:]
        self.assertEqual([e["kind"] for e in events], ["key", "mouse", "key"])
        self.assertEqual((events[1]["x"], events[1]["y"], events[1]["wheel"]), (1500, -1000, 500))
        for _ in range(200):
            self.f.press(k, A), self.f.release(k, A)
        events = self.l.events()
        self.assertIn("lost", [e["kind"] for e in events])
        self.assertLess(len(events), 32 + 64 + 2)
        self.assertEqual(keys(events)[-1], (A, False))

    def test_bad_calls(self) -> None:
        for code, args, data in ((I["ATTACH"], (0,), b""), (I["ATTACH"], (5,), b""), (I["FEED"], (), b"12345")):
            with self.assertRaises(OsError) as bad:
                self.f.call(self.f.link, code, *args, data=data)
            self.assertEqual(bad.exception.status, ABI["OS_E_BAD_VALUE"])
        for args in ((1, 99), (3, 0)):
            with self.assertRaises(OsError) as bad:
                self.l.call(self.l.link, I["LANGUAGE"], *args)
            self.assertEqual(bad.exception.status, ABI["OS_E_BAD_VALUE"])
        k = self.attach(KEYBOARD)
        self.f.feed(*[(k, KEYBOARD, A + i % 26, 1 - i // 26 % 2, 0, 0) for i in range(26 * 40)])       # больше, чем за один раз
        self.assertGreater(len(self.l.events()), 30)


class RepeatTest(InputTest):
    def times(self, keyboard: int, code: int, seconds: float) -> list[int]:
        """Держать клавишу; когда приходили события, мс от первого."""
        self.f.press(keyboard, code)
        events = self.l.events()
        for _ in range(int(seconds * 100)):
            advance(10)
            events += self.l.events()
        return [e["time"] - events[0]["time"] for e in events if e["key"] == code]

    def test_repeat_is_made_here_and_apart_for_each(self) -> None:
        one, two = self.attach(KEYBOARD), self.attach(KEYBOARD)
        times = self.times(one, A, 1)
        self.assertAlmostEqual(times[1], 500, delta=25)
        self.assertAlmostEqual((times[-1] - times[1]) / (len(times) - 2), 33, delta=12)
        self.f.press(two, B)
        advance(520)
        events = self.l.events()
        self.assertEqual({(e["device"], e["key"]) for e in events if e["repeated"]}, {(one, A), (two, B)})
        self.f.release(one, A), self.f.release(two, B)
        self.l.events()
        advance(3000)
        self.assertEqual(self.l.events(), [])

    def test_chosen_delay_and_speed(self) -> None:
        self.choose(delay="200", rate="10")
        times = self.times(self.attach(KEYBOARD), A, 1)
        self.assertAlmostEqual(times[1], 200, delta=25)
        self.assertAlmostEqual((times[-1] - times[1]) / (len(times) - 2), 100, delta=20)

    def test_last_pressed_key_repeats(self) -> None:
        k = self.attach(KEYBOARD)
        self.f.press(k, A, B, L_SHIFT)
        self.l.events()
        advance(505)
        self.assertEqual({(e["key"], e["sign"]) for e in self.l.events()}, {(B, "B")})
        self.f.release(k, B)
        self.l.events()
        advance(1000)
        self.assertEqual(self.l.events(), [])

    def test_keyboard_that_repeats_itself(self) -> None:
        """Повторы PS/2 слушателю не идут: их делает служба. А замолчала клавиатура — значит, отпускание потерялось."""
        k = self.attach(KEYBOARD, marks=I["REPEATS"])
        self.f.press(k, A, A, A, L_SHIFT, L_SHIFT)
        self.assertEqual([(e["key"], e["repeated"]) for e in self.l.events()], [(A, False), (L_SHIFT, False)])
        advance(510)
        self.assertEqual({(e["key"], e["repeated"]) for e in self.l.events()}, {(A, True)})
        for _ in range(4):
            self.f.press(k, A)                                                          # клавишу держат: PS/2 говорит об этом
            advance(1000)
            self.assertTrue(self.l.events())
        advance(1600)
        self.assertEqual(keys(self.l.events())[-1], (A, False))                         # потерявшееся отпускание
        advance(1000)
        self.assertEqual(self.l.events(), [])
        self.f.press(k, A)                                                              # и следующее нажатие — новое, а не повтор
        self.assertEqual(keys(self.l.events()), [(A, True)])


class SignsTest(InputTest):
    def every(self) -> None:
        """Выбрать все языки: поставить можно только выбранный."""
        self.choose(languages=" ".join(path.stem for path in (host.MODULES / "input/layouts").glob("*.txt")))
        self.l.call(self.l.link, I["LANGUAGE"], 1, EN), self.l.events()

    def test_num_lock(self) -> None:
        one, two = self.attach(KEYBOARD), self.attach(KEYBOARD)
        self.f.press(one, PAD1)
        self.f.press(one, NUM)
        self.f.release(one, PAD1)                                                       # отпускание — тем же кодом, что и нажатие
        self.f.press(one, PAD1, PAD5, PAD_SLASH)
        self.f.press(two, PAD1, PAD5, PAD_SLASH)                                        # на другой клавиатуре Num Lock не включали
        events = [(e["device"], e["key"], e["pressed"], e["sign"]) for e in self.l.events() if e["key"] != NUM]
        self.assertEqual(events, [(one, END, True, ""), (one, END, False, ""), (one, PAD1, True, "1"), (one, PAD5, True, "5"), (one, PAD_SLASH, True, "/"),
                                  (two, END, True, ""), (two, PAD5, True, ""), (two, PAD_SLASH, True, "/")])
        self.choose(numlock="yes")
        self.assertEqual(self.typed(self.attach(KEYBOARD), PAD1), "1")

    def test_lights(self) -> None:
        k = self.attach(KEYBOARD, lights=True)
        self.f.press(k, CAPS), self.f.release(k, CAPS), self.f.press(k, NUM), self.f.press(k, A)
        self.assertEqual(self.f.lit(), [(k, 0), (k, I["LIGHT_CAPS"]), (k, I["LIGHT_CAPS"] | I["LIGHT_NUM"])])

    def last(self) -> tuple:
        return [(e["sign"], e["mods"]) for e in self.l.events() if e["kind"] == "key"][-1]

    def row(self, keyboard: int, *held: int) -> str:
        """Знаки всех клавиш по порядку кодов; нет знака — «·»."""
        out = ""
        for code in (*range(4, 40), *range(45, 57), 100):
            if held:
                self.f.press(keyboard, *held)
            self.f.press(keyboard, code), self.f.release(keyboard, code)
            if held:
                self.f.release(keyboard, *held)
            got = [e for e in self.l.events() if e["kind"] == "key" and e["pressed"] and e["key"] == code]
            out += got[-1]["sign"] or "·"
        return out

    def test_every_sign(self) -> None:
        k = self.attach(KEYBOARD)
        self.assertEqual(self.row(k), "abcdefghijklmnopqrstuvwxyz1234567890-=[]\\\\;'`,./\\")
        self.assertEqual(self.row(k, L_SHIFT), 'ABCDEFGHIJKLMNOPQRSTUVWXYZ!@#$%^&*()_+{}||:"~<>?|')
        self.l.call(self.l.link, I["LANGUAGE"], 1, RU)
        self.assertEqual(self.row(k), "фисвуапршолдьтщзйкыегмцчня1234567890-=хъ\\\\жэёбю.\\")
        self.assertEqual(self.row(k, L_SHIFT), 'ФИСВУАПРШОЛДЬТЩЗЙКЫЕГМЦЧНЯ!"№;%:?*()_+ХЪ//ЖЭЁБЮ,/')
        self.assertEqual(self.row(k, L_CTRL), "abcdefghijklmnopqrstuvwxyz1234567890-=[]\\\\;'`,./\\")    # с Ctrl — команда: знак латинский
        self.assertEqual(self.row(k, L_GUI), "·" * 49)                                  # с клавишей Windows ничего не печатают

    def test_space(self) -> None:
        """Пробела в файлах раскладок нет, но печатает он на любом языке — и с Shift, и с Caps Lock."""
        self.every()
        k = self.attach(KEYBOARD)
        for language in range(9):
            self.l.call(self.l.link, I["LANGUAGE"], 1, language)
            self.assertEqual(self.typed(k, SPACE, (L_SHIFT, SPACE), (R_SHIFT, SPACE)), "   ", language)
        self.l.call(self.l.link, I["LANGUAGE"], 1, EN)
        self.assertEqual(self.typed(k, A, SPACE, B), "a b")
        self.f.press(k, CAPS), self.f.release(k, CAPS)
        self.assertEqual(self.typed(k, A, SPACE, B), "A B")
        self.assertEqual(self.typed(k, (L_GUI, SPACE)), "")                             # с клавишей Windows ничего не печатают
        self.l.call(self.l.link, I["LANGUAGE"], 1, ES)
        self.assertEqual(self.typed(k, 52, SPACE), "´")                                 # ждущий знак — сразу, а не со следующей буквой

    def test_caps_lock(self) -> None:
        self.every()
        k = self.attach(KEYBOARD)
        self.f.press(k, CAPS), self.f.release(k, CAPS)
        self.assertEqual(self.typed(k, A, (L_SHIFT, A), ONE, 47, 56), "Aa1[/")
        self.l.call(self.l.link, I["LANGUAGE"], 1, RU)
        self.assertEqual(self.typed(k, A, (L_SHIFT, A), ONE, 47, 56), "Фф1Х.")
        self.l.call(self.l.link, I["LANGUAGE"], 1, IT)
        self.assertEqual(self.typed(k, 47, (L_SHIFT, 47), 51, 52), "ÈÉÒÀ")              # итальянские прописные с чертой иначе не набрать
        self.l.call(self.l.link, I["LANGUAGE"], 1, DE)
        self.assertEqual(self.typed(k, 45, 47), "ßÜ")

    def test_third_sign(self) -> None:
        """Правый Alt даёт третий знак, и программа видит букву, а не команду с Alt."""
        self.every()
        k = self.attach(KEYBOARD)
        self.l.call(self.l.link, I["LANGUAGE"], 1, IT)
        self.f.press(k, R_ALT, 51)
        self.assertEqual(self.last(), ("@", 0))
        self.f.release(k, 51, R_ALT)
        self.assertEqual(self.typed(k, (R_ALT, 47), (R_ALT, L_SHIFT, 47), (R_ALT, E), (R_ALT, 48)), "[{€]")
        self.f.press(k, R_ALT, A)                                                       # третьего знака нет: это Alt + A
        self.assertEqual(self.last(), ("a", ALT))
        self.f.release(k, A, R_ALT)
        self.f.press(k, L_ALT, 51)
        self.assertEqual(self.last(), ("ò", ALT))

    def test_accents(self) -> None:
        self.every()
        k = self.attach(KEYBOARD)
        self.l.call(self.l.link, I["LANGUAGE"], 1, ES)
        self.assertEqual(self.typed(k, 52, A, 52, (L_SHIFT, E), (L_SHIFT, 52), U, 52, SPACE, 47, A), "áÉü´à")
        self.assertEqual(self.typed(k, 52, B), "´b")                                    # такой буквы нет: печатаются оба
        self.assertEqual(self.typed(k, 52, 52, A), "´á")
        self.assertEqual(self.typed(k, 52, 80, A), "á")                                 # стрелка ожидания не снимает
        self.f.press(k, 52), self.f.release(k, 52)
        self.l.call(self.l.link, I["LANGUAGE"], 1, FR)
        self.assertEqual(self.typed(k, 20), "a")                                        # язык сменили — ждать нечего; а у французов A на месте Q
        self.assertEqual(self.typed(k, 47, 20, (R_ALT, 31), 17), "âñ")

    def test_command_uses_the_latin_layout(self) -> None:
        """Ctrl + Z у немцев — там, где у них Z; у русских — где Z английская."""
        self.every()
        k = self.attach(KEYBOARD)
        self.l.call(self.l.link, I["LANGUAGE"], 1, DE)
        self.assertEqual(self.typed(k, (L_CTRL, Y)), "z")
        self.l.call(self.l.link, I["LANGUAGE"], 1, UK)
        self.assertEqual(self.typed(k, (L_CTRL, Y), (R_ALT, U), GRAVE), "yґ'")


class LanguageTest(InputTest):
    def test_language_is_common(self) -> None:
        one, two = self.attach(KEYBOARD), self.attach(KEYBOARD)
        self.f.press(one, L_SHIFT, L_CTRL), self.f.release(one, L_CTRL, L_SHIFT)
        self.f.press(two, A)
        self.f.press(two, L_CTRL, B)
        events = self.l.events()
        self.assertEqual([(e["device"], e["value"]) for e in events if e["kind"] == "language"], [(one, RU)])
        self.assertEqual(signs(events), "фb")
        self.f.release(two, A, B, L_CTRL)
        self.f.press(two, R_CTRL, R_SHIFT), self.f.release(two, R_SHIFT, R_CTRL)
        self.assertEqual(self.language(), EN)

    def test_combination_does_not_change_the_language(self) -> None:
        k = self.attach(KEYBOARD)
        self.f.press(k, L_CTRL, L_SHIFT, ENTER), self.f.release(k, ENTER, L_SHIFT, L_CTRL)                                  # Ctrl + Shift + Enter
        self.assertEqual(self.language(), EN)
        self.f.press(k, L_CTRL), self.f.release(k, L_CTRL), self.f.press(k, L_SHIFT), self.f.release(k, L_SHIFT)
        self.assertEqual(self.language(), EN)
        self.f.press(k, L_ALT, L_SHIFT), self.f.release(k, L_SHIFT, L_ALT)
        self.assertEqual(self.language(), EN)

    def test_order_of_languages(self) -> None:
        self.choose(languages="it ru en-us be it")
        k, seen = self.attach(KEYBOARD), [self.language()]
        for _ in range(3):
            self.f.press(k, L_CTRL, L_SHIFT), self.f.release(k, L_SHIFT, L_CTRL)
            seen.append(self.language())
        self.assertEqual(seen, [IT, RU, BE, IT])                                        # незнакомый и повтор пропущены
        self.assertEqual(self.l.call(self.l.link, I["LANGUAGE"], 2, room=8)[1], b"ru")  # следующий — по просьбе программы
        self.assertEqual(self.l.call(self.l.link, I["LANGUAGE"], 1, EN, room=8)[1], b"it")  # язык не выбран человеком: первый из выбранных
        self.l.events()
        self.choose(languages="en")                                                     # языка, на котором печатали, больше нет
        self.assertEqual([(e["kind"], e["device"], e["value"]) for e in self.l.events()], [("language", 0, EN)])
        self.f.press(k, L_CTRL, L_SHIFT), self.f.release(k, L_SHIFT, L_CTRL)            # выбирать не из чего
        self.assertEqual(self.language(), EN)
        self.choose(languages="??")
        self.assertEqual(self.l.call(self.l.link, I["LAYOUTS"], RU, room=64)[0][:2], [RU, 2])

    def test_settings_restart(self) -> None:
        """Служба настроек запущена заново — перемены в ней по-прежнему видны."""
        self.settings.stop(restart=True)
        self.settings = Settings(input_languages="en")
        for _ in range(500):
            if self.settings.watchers:
                break
            time.sleep(0.01)
        self.settings.put("input.languages", "it de")
        for _ in range(500):
            if self.language() == IT:
                return
            time.sleep(0.01)
        self.fail("перемену не заметили")

    def test_layouts(self) -> None:
        seen = []
        with self.assertRaises(OsError) as end:
            while True:
                ret, data = self.l.call(self.l.link, I["LAYOUTS"], len(seen), room=64)
                mark, name = data.decode().split("\0")
                seen.append((ret[0], ret[1], mark, name))
        self.assertEqual(end.exception.status, ABI["OS_E_NOT_FOUND"])
        self.assertEqual([(number, mark) for number, _, mark, _ in seen], list(enumerate(("en", "ru", "it", "gb", "de", "fr", "es", "uk", "be"))))
        self.assertEqual([place for _, place, *_ in seen], [1, 2, 0, 0, 0, 0, 0, 0, 0])
        self.assertEqual([name for *_, name in seen][:3], ["English (US)", "Русский", "Italiano"])

    def test_ways_to_switch(self) -> None:
        k = self.attach(KEYBOARD)

        def after(*chord: int) -> int:
            """Нажать вместе и отпустить; язык после этого — вернуть и английский."""
            self.f.press(k, *chord), self.f.release(k, *reversed(chord))
            now = self.language()
            self.l.call(self.l.link, I["LANGUAGE"], 1, EN)
            return now
        ways = {"alt-shift": (L_ALT, L_SHIFT), "caps": (CAPS,), "gui-space": (L_GUI, SPACE), "ctrl-shift": (R_CTRL, L_SHIFT), "ctrl-space": (R_CTRL, SPACE), "rctrl": (R_CTRL,), "altgr": (R_ALT,),
                "ctrl-alt": (R_CTRL, L_ALT), "ctrl-shift-key4": (R_CTRL, L_SHIFT, A), "key58": (F1,), "altgr-shift": (R_ALT, L_SHIFT)}
        for way, right in ways.items():
            self.choose(switch=way)
            for chord in ways.values():
                self.assertEqual(after(*chord), RU if chord == right else EN, (way, chord))
        self.choose(switch="rctrl")
        self.assertEqual((after(L_CTRL), after(R_CTRL, A), after(R_CTRL)), (EN, EN, RU)) # правый Ctrl с буквой — команда, а не язык
        for bad in ("key4", "shift-key4", "gui", "space", "nothing", "ctrl-key0", "key58-ctrl", "ctrl-key224", "ctrl-key999"):
            self.choose(switch=bad)                                                     # этим печатают или вызывают «Пуск» — остаётся обычное
            self.assertEqual(after(R_CTRL, L_SHIFT), RU, bad)
        self.assertTrue(any("input.switch cannot switch the language" in line for line in host.journal()))
        self.l.events()
        self.choose(switch="caps")
        fresh = self.attach(KEYBOARD)
        self.f.press(fresh, L_SHIFT, CAPS), self.f.release(fresh, CAPS, L_SHIFT)        # сам Caps Lock — вместе с Shift
        self.assertEqual((self.language(), self.typed(fresh, A)), (EN, "A"))

    def test_own_layout(self) -> None:
        text = (host.MODULES / "input/layouts/en.txt").read_text(encoding="utf-8").replace("mark en", "mark dv").replace("English (US)", "Моя").replace("a s d f", "ы s d f")
        text = "\n".join(line for line in text.splitlines() if not line.startswith("#"))
        self.assertLess(len(text.encode()), ABI["SETTINGS_VALUE_SIZE"])
        self.l.call(self.l.link, I["CHECK"], data=text.encode())
        for bad in (b"mark x\nname y\nplain\n1 2 3", b"\xff\n", b""):
            with self.assertRaises(OsError) as refused:
                self.l.call(self.l.link, I["CHECK"], data=bad)
            self.assertEqual(refused.exception.status, ABI["OS_E_BAD_VALUE"])
        self.choose(own=text, languages="own en")
        self.assertEqual(self.l.call(self.l.link, I["LAYOUTS"], 9, room=64), ([9, 1, 0, 0], "own\0Моя".encode()))
        k = self.attach(KEYBOARD)
        self.assertEqual(self.language(), EN)                                           # печатали на английском — он и остался
        self.l.call(self.l.link, I["LANGUAGE"], 2)
        self.assertEqual((self.language(), self.typed(k, A, B)), (9, "ыb"))
        self.choose(own="mark x\nname y\nplain\n1 2 3")                                 # испорченная — как будто её нет
        self.assertEqual((self.language(), self.typed(k, A)), (EN, "a"))
        self.assertTrue(any("input.own is not a keyboard layout" in line for line in host.journal()))


if __name__ == "__main__":
    unittest.main()
