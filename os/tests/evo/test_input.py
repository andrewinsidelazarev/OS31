"""Ввод: служба evoinput — клавиатура, мышь и джойстик Evo. Что из этого делает служба input — в ../input."""
import unittest

from bench import OK
from machine import SD1, EvoTest
from os_model import CELLS_GET

A, B, C, L_SHIFT = 4, 5, 6, 225
END, PRINT, PAUSE, F12, DELETE, RIGHT_ALT = 77, 70, 72, 69, 76, 230


def keys(events: list) -> list:
    return [(e["key"], e["pressed"]) for e in events if e["kind"] == "key"]


class EvoInputTest(EvoTest):
    """Устройства Evo: от портов компьютера до события."""

    def start(self):
        e, f = self.machine(SD1)
        f.run(0.1)
        f.events()
        return e, f

    def test_keyboard(self) -> None:
        e, f = self.start()
        e.ps2 += bytes([0x1C, 0xF0, 0x1C, 0x12, 0x1C, 0xF0, 0x1C, 0xF0, 0x12])         # A, Shift + A
        f.run(0.3)
        self.assertEqual(keys(f.events()), [(A, True), (A, False), (L_SHIFT, True), (A, True), (A, False), (L_SHIFT, False)])

    def test_special_keys(self) -> None:
        e, f = self.start()
        e.ps2 += bytes.fromhex("E07C E0F07C E11477 E1F014F077 07 F007 E071 E0F071 E011 E0F011 E012 E07C E0F07C E0F012".replace(" ", ""))
        f.run(0.4)
        self.assertEqual(keys(f.events()), [(c, down) for c in (PRINT, PAUSE, F12, DELETE, RIGHT_ALT, PRINT) for down in (True, False)])

    def test_every_key_of_ps2_has_its_own_code(self) -> None:
        e, f = self.start()
        codes = [c for c in range(1, 0x84)]
        for c in codes:
            f.deliver(0x4A, bytes([0, 0xFF, 0xFF, 0xFF, c, 0xF0, c]))
        pressed = [k for k, down in keys(f.events()) if down]
        self.assertEqual(len(pressed), len(set(pressed)))
        self.assertGreaterEqual(len(pressed), 84)
        self.assertLessEqual({*range(4, 57), *range(58, 70), 41, 57, 83}, set(pressed) | {50})

    def test_autorepeat_comes_from_the_keyboard(self) -> None:
        """Повторы PS/2 передаются: по ним служба input знает, что клавишу ещё держат."""
        e, f = self.start()
        e.ps2 += b"\x1C\x1C\x1C"
        f.run(0.2)
        self.assertEqual(keys(f.events()), [(A, True)] * 3)

    def test_overflow_in_evo_releases_everything(self) -> None:
        e, f = self.start()
        e.ps2 += b"\x12\x1C\xFF\x1C"
        f.run(0.2)
        events = f.events()
        self.assertEqual([x["kind"] for x in events], ["key", "key", "released", "key"])
        self.assertEqual(keys(events), [(L_SHIFT, True), (A, True), (A, True)])

    def test_mouse(self) -> None:
        e, f = self.start()
        e.mouse[:] = [0xFF, 100, 100]                   # мышь подключили
        f.run(0.1)
        f.events()
        e.mouse[:] = [0xFF, 110, 95]
        f.run(0.1)
        events = [x for x in f.events() if x["kind"] == "mouse"]
        self.assertEqual([(x["x"], x["y"]) for x in events], [(10, 5)])
        for x, want in ((250, 250 - 110 - 256), (10, 10 + 256 - 250)):       # через ноль
            e.mouse[1] = x
            f.run(0.1)
            self.assertEqual([x["x"] for x in f.events()], [want])
        for y in (0xFF, 3):                             # один #FF — ещё не «мыши нет»
            e.mouse[2] = y
            f.run(0.1)
        self.assertEqual(sum(x["y"] for x in f.events()), 95 - 3)
        e.mouse[0] = 0xFE                               # левая кнопка
        f.run(0.05)
        e.mouse[0] = 0xEF                               # отпустили, колесо повернули (счётчик меньше на 1)
        f.run(0.1)
        self.assertEqual([(x["buttons"], x["wheel"]) for x in f.events()], [(1, 0), (0, 1)])

    def test_joystick(self) -> None:
        e, f = self.start()
        for value in (0x11, 0x00):
            e.joystick = value
            f.run(0.1)
        events = [x for x in f.events() if x["kind"] == "joystick"]
        self.assertEqual([x["buttons"] for x in events], [0x11, 0])
        e.joystick = 0xFF                               # вынули: порт никто не отдаёт
        f.run(0.1)
        self.assertEqual(f.events(), [])

    def test_reset_of_evo_releases_everything(self) -> None:
        e, f = self.start()
        e.ps2 += b"\x12\x1C"
        f.run(0.1)
        f.events()
        self.restart(e, f)
        self.assertIn(("released", 0), [(x["kind"], x["device"]) for x in f.events()])
        e.ps2 += b"\x1C"
        f.run(0.1)
        self.assertEqual(keys(f.events()), [(A, True)])

    def test_input_and_orders_together(self) -> None:
        e, f = self.start()
        typed = []
        for i in range(40):
            code, key = ((0x1C, A), (0x32, B), (0x21, C))[i % 3]
            e.ps2 += bytes([code, 0xF0, code])
            typed += [(key, True), (key, False)]
            self.assertEqual(f.order(CELLS_GET, b"\xB2")[0], OK)
            self.assertEqual(f.read(SD1, i * 15, 15)[0], OK)
        f.run(0.2)
        self.assertEqual(keys(f.events()), typed)


if __name__ == "__main__":
    unittest.main()
