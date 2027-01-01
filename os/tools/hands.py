"""Клавиатура и мышь этого компьютера — для ОС на плате, по домашней сети. Команда делает названное по порядку и уходит:

  python hands.py OS31 "click 640 360" "key ctrl+a" "text Привет" "key enter"

  at X Y                      поставить указатель; точки экрана ОС, 1280 × 720
  move DX DY                  сдвинуть, как настоящая мышь: с её скоростью и ускорением
  click [X Y]                 щёлкнуть; right, middle, double — другой кнопкой и дважды
  drag X Y X2 Y2              взять и перетащить
  press [right], release      нажать и держать; отпустить
  wheel N                     колесо: больше нуля — от себя
  key alt+tab                 клавиша или сочетание. hold alt и free alt — нажать и держать, отпустить
  text СЛОВА                  напечатать; язык ввода сменится сам и потом вернётся
  language ru                 сменить язык ввода
  wait 0.5                    подождать, секунды

Кого плата пускает — в modules/common/guest.rs, что ей говорят — в modules/netinput/src/lib.rs. Код платы — из send.codes, как у console.ps1.
"""
import struct
import sys
import time
from pathlib import Path

import netline

SCREEN = (1280, 720)
KEYBOARD, MOUSE, PLACE = 1, 2, 17                                                       # виды из abi/input.h
ITEMS, LANGUAGE, ALIVE = 0, 1, netline.ALIVE
LEFT, RIGHT, MIDDLE = 1, 2, 4
LAYOUTS = Path(__file__).resolve().parents[1] / "modules/input/layouts"

# Код клавиши — её место, а не знак (таблица 0x07 стандарта USB HID).
LETTERS = {chr(97 + n): 4 + n for n in range(26)}
ROWS = [[53, *range(30, 40), 45, 46], [*(LETTERS[c] for c in "qwertyuiop"), 47, 48], [*(LETTERS[c] for c in "asdfghjkl"), 51, 52, 49],
        [100, *(LETTERS[c] for c in "zxcvbnm"), 54, 55, 56]]                            # ряды — как в файлах раскладок
KEYS = LETTERS | {str((n + 1) % 10): 30 + n for n in range(10)} | {f"f{n + 1}": 58 + n for n in range(12)} | {
    "enter": 40, "esc": 41, "backspace": 42, "tab": 43, "space": 44, "caps": 57, "print": 70, "insert": 73, "home": 74, "pageup": 75, "delete": 76,
    "end": 77, "pagedown": 78, "right": 79, "left": 80, "down": 81, "up": 82, "menu": 101, "ctrl": 224, "shift": 225, "alt": 226, "gui": 227,
    "rctrl": 228, "rshift": 229, "ralt": 230, "rgui": 231, "mute": 127, "louder": 128, "quieter": 129, "minus": 45, "plus": 46}


def layout(mark: str) -> dict[str, tuple[int, bool]]:
    """Знак → клавиша и нужен ли Shift."""
    signs, shift, row = {}, None, 0
    for line in (LAYOUTS / f"{mark}.txt").read_text(encoding="utf-8").splitlines():
        if line in ("plain", "shift", "altgr", "both"):
            shift, row = {"plain": False, "shift": True}.get(line), 0
        elif shift is not None and line and not line.startswith("# "):
            for sign, code in zip(line.split(" "), ROWS[row]):
                if len(sign) == 1 and sign != "␣":
                    signs.setdefault(sign, (code, shift))
            row += 1
    return signs | {" ": (KEYS["space"], False), "\n": (KEYS["enter"], False), "\t": (KEYS["tab"], False)}


class Hands(netline.Talk):
    WHAT, PORT = "input", 5079

    def open(self) -> None:
        super().open()
        self.buttons = 0
        self.mark = self.sync()

    def items(self, *items: tuple) -> None:
        """items — (устройство, вид, код, x, y, колесо)."""
        self.send(ITEMS, b"".join(struct.pack("<IBBHHH", device, kind, code, x & 0xFFFF, y & 0xFFFF, wheel & 0xFFFF) for device, kind, code, x, y, wheel in items))

    def sync(self) -> str:
        """Дождаться, пока плата сделает всё, что ей сказано. Ответ — язык ввода."""
        self.send(ALIVE, b"")
        while True:
            for kind, text in self.frames(1):
                if kind == ALIVE:
                    return text.decode()

    def close(self) -> None:
        if self.socket:
            try:
                self.sync()                                                             # не уйти раньше, чем нас дослушали
            except OSError:
                pass
        super().close()

    # ---- Мышь ----

    def at(self, x: int, y: int) -> None:
        # Доля экрана с запасом до целой точки: плата округлит вниз и попадёт точно в неё.
        x, y = (-(-max(0, min(value, size - 1)) * 65536 // size) for value, size in zip((x, y), SCREEN))
        self.items((MOUSE, PLACE, self.buttons, x, y, 0))

    def move(self, dx: int, dy: int) -> None:
        self.items((MOUSE, MOUSE, self.buttons, dx, dy, 0))

    def wheel(self, turns: int) -> None:
        for _ in range(abs(turns)):
            self.items((MOUSE, MOUSE, self.buttons, 0, 0, 1 if turns > 0 else -1))
            time.sleep(0.02)

    def hold(self, button: int = LEFT) -> None:
        self.buttons |= button
        self.move(0, 0)

    def release(self) -> None:
        self.buttons = 0
        self.move(0, 0)

    def click(self, button: int = LEFT, times: int = 1) -> None:
        for _ in range(times):
            self.hold(button)
            time.sleep(0.04)
            self.release()
            time.sleep(0.04)

    def drag(self, x: int, y: int, x2: int, y2: int, steps: int = 20) -> None:
        self.at(x, y)
        self.hold()
        for step in range(1, steps + 1):
            time.sleep(0.02)
            self.at(x + (x2 - x) * step // steps, y + (y2 - y) * step // steps)
        time.sleep(0.05)
        self.release()

    # ---- Клавиши ----

    def key(self, code: int, down: bool) -> None:
        self.items((KEYBOARD, KEYBOARD, code, down, 0, 0))

    def chord(self, words: str) -> None:
        """«ctrl+shift+esc»: нажать по порядку, отпустить в обратном."""
        codes = [KEYS[word] for word in words.lower().split("+")]
        for code in codes:
            self.key(code, True)
        time.sleep(0.03)
        for code in reversed(codes):
            self.key(code, False)
        time.sleep(0.01)

    def language(self, mark: str) -> None:
        self.send(LANGUAGE, mark.encode())
        self.mark = self.sync()
        if self.mark != mark:
            raise ValueError(f"the board does not know the language {mark}")

    def text(self, text: str) -> None:
        before, signs = self.mark, layout(self.mark)
        for sign in text:
            if sign not in signs:
                for mark in ("en", "ru", *sorted(path.stem for path in LAYOUTS.glob("*.txt"))):
                    if sign in layout(mark):
                        self.language(mark)
                        signs = layout(mark)
                        break
                else:
                    raise ValueError(f"no key gives {sign!r}")
            code, shift = signs[sign]
            keys = [KEYS["shift"], code] if shift else [code]
            self.items(*((KEYBOARD, KEYBOARD, key, 1, 0, 0) for key in keys), *((KEYBOARD, KEYBOARD, key, 0, 0, 0) for key in reversed(keys)))
            time.sleep(0.005)
        if self.mark != before:
            self.language(before)

    def do(self, step: str) -> None:
        word, _, rest = step.strip().partition(" ")
        if word == "text":
            return self.text(rest)
        if word == "key":
            return self.chord(rest)
        if word == "language":
            return self.language(rest)
        if word == "wait":
            return time.sleep(float(rest))
        if word in ("hold", "free"):
            return self.key(KEYS[rest.lower()], word == "hold")
        if word == "press":
            return self.hold({"": LEFT, "left": LEFT, "right": RIGHT, "middle": MIDDLE}[rest])
        numbers = [int(part) for part in rest.replace(",", " ").split()]
        if word in ("click", "right", "middle", "double"):
            if numbers:
                self.at(*numbers)
                time.sleep(0.04)                                                        # пусть окно узнает, что указатель над ним
            return self.click({"right": RIGHT, "middle": MIDDLE}.get(word, LEFT), 2 if word == "double" else 1)
        if word not in ("at", "move", "drag", "wheel", "release"):
            raise ValueError(f"unknown step: {step}")
        getattr(self, word)(*numbers)


def main() -> None:
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    board, *steps = sys.argv[1:]
    code = netline.saved_code(board)
    if not code:
        sys.exit(f"The code of {board} is not known yet. Open the console once: .\\console.ps1 -To {board}")
    hands = Hands(board, code)
    try:
        hands.open()
        for step in steps:
            hands.do(step)
        hands.close()
    except netline.Refused as why:
        sys.exit(f"The board refused: {why}")
    except KeyError as word:
        sys.exit(f"No such key: {word}")
    except (OSError, ValueError, TypeError) as why:
        sys.exit(f"Failed: {why}")


if __name__ == "__main__":
    main()
