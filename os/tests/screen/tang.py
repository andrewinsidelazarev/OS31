"""Tang на ПК: драйвер tang.link и ПЛИС за ним.

Отвечает то TS-Config (слот 0: мост к flash и ящик для BL616), то ядро ОС (слот 4: очередь команд ускорителя). Команды
разбираются строго, как в os_gpu.sv: неверная останавливает ускоритель. Рисунка здесь нет, но видно, что написано: у каждой
поверхности — список букв с их местами. Все слова запоминаются: их можно скормить настоящему ядру в симуляторе (picture.py).
"""
import random
import re
import struct
import threading
import time
from pathlib import Path

from host import ABI, OS_ROOT, Service

ID, TS, OS_CORE = 0x56444334, 0x01, 0x10
SYNC = bytes((0xA5, 0xC3, 0x06, 0, 0, 0, 0, 0, 0x08, 0x1B))
FRAME = 0


def _letters() -> list[str]:
    text = (OS_ROOT / "modules" / "screen" / "src" / "fonts.rs").read_text(encoding="utf-8")
    return [chr(int(code, 16)) for code in re.findall(r"0x(\w+)", re.search(r"CHARS: \[u32; \d+\] = \[(.*?)\];", text, re.S)[1])]


CHARS = _letters()


class Surface:
    def __init__(self, base: int, form: int, stride: int, width: int, height: int) -> None:
        self.base, self.form, self.stride, self.width, self.height = base, form, stride, width, height
        self.letters: dict = {}                             # (x, y пера) → (буква, цвет)
        self.fills: list = []                               # (x0, y0, x1, y1, цвет)
        self.points: dict = {}                              # цвет RGB565 в редких точках, 20 + 40·n: видно, что лежит на столе

    def erase(self, x0, y0, x1, y1) -> None:
        self.letters = {at: v for at, v in self.letters.items() if not (x0 <= at[0] < x1 and y0 <= at[1] < y1)}
        self.points = {at: v for at, v in self.points.items() if not (x0 <= at[0] < x1 and y0 <= at[1] < y1)}

    @staticmethod
    def grid(x0, y0, x1, y1):
        return ((x, y) for y in range((y0 + 19) // 40 * 40 + 20, y1, 40) for x in range((x0 + 19) // 40 * 40 + 20, x1, 40))


class Tang(Service):
    """core — какое ядро работает; slot4 — что лежит во flash; limit — выше какой частоты линия портит слова; loads — сколько секунд
    грузится ядро ОС; torn — линия без контакта, «core» — провода целы, а ядра в ПЛИС нет."""

    LINES = ("cs", "sck", "io0", "io1", "io2", "io3", "irq")
    PINS = {"cs": 2, "sck": 4, "io0": 3, "io1": 6, "io2": 5, "io3": 59, "irq": 47}

    def __init__(self, core: int = TS, powered: bool = True, slot4: bytes = b"\xff" * 16 + SYNC, limit: int = 27_000_000, extra: int = 1, bl616: int = 0x10, boots: bool = True, loads: float = 0.2, torn: str = "") -> None:
        self.torn = torn
        self.powered, self.slot4, self.limit, self.extra, self.bl616, self.boots, self.loads = powered, slot4, limit, extra, bl616, boots, loads
        self.lock = threading.RLock()
        self.clock, self.wait, self.monitor, self.noise = 0, 0, False, 0
        self.booted, self.calls, self.mode_log = 0, 0, []
        self.words: list[int] = []                          # всё, что ушло ускорителю с его запуска
        self.dark_until, self.failure = 0.0, ""
        self.load(core)
        super().__init__("tang", "tang.link", self.answer)

    def load(self, core: int) -> None:
        with self.lock:
            self.core, self.regs, self.page, self.box = core, {}, 0, {}
            self.flash_buffer, self.flash_at, self.flash_busy = [0] * 16, None, 0
            self.reset_accelerator()
            self.mode, self.sizes = 1, []

    def reset_accelerator(self) -> None:
        self.words, self.queue, self.error, self.overflow = [], [], False, False
        self.surfaces, self.target, self.source, self.clip = {}, None, None, None
        self.font, self.flipped, self.memory = None, None, {}
        self.stuck, self.arrow, self.arrow_size, self.shapes = False, None, None, 0

    def reload(self, core: int, seconds: float = 0.2) -> None:
        self.load(core)
        self.dark_until = time.monotonic() + seconds

    # ---- Линия ----

    def answer(self, request, data):
        with self.lock:
            self.calls += 1
            code = request.code
            if code == ABI["TANG_POWERED"]:
                self.clock = 0                              # линию отпустили
                pins = bytes(self.PINS[wire] for wire in self.LINES) + b"\0"
                return 0, (int(self.powered and self.torn != "irq"), sum(1 << i for i, wire in enumerate(self.LINES) if wire == self.torn), *struct.unpack("<2I", pins)), b""
            assert self.powered, "линию трогают, а у Tang нет питания"
            if code == ABI["TANG_CLOCK"]:
                assert request.arg[0] <= 40_000_000 and request.arg[1] <= 2
                self.clock, self.wait = request.arg[0], request.arg[1]
                return 0, (self.clock,), b""
            assert self.clock and request.arg[0] % 4 == 0
            if code == ABI["TANG_WRITE"]:
                assert data and len(data) % 4 == 0 and len(data) <= 4 * ABI["TANG_WRITE_WORDS"]
                if self.core == OS_CORE and 0x10000 <= request.arg[0] >> 2 < 0x20000:      # очередь ускорителя: всю пачку сразу, так быстрее
                    words = struct.unpack(f"<{len(data) // 4}I", data)
                    self.words += words
                    self.queue += words
                    self.run()
                    return 0, (), b""
                for i, (word,) in enumerate(struct.iter_unpack("<I", data)):
                    self.write((request.arg[0] >> 2) + (i if request.arg[1] or len(data) <= 1024 else i % 256), word)
                return 0, (), b""
            assert code == ABI["TANG_READ"]
            count = request.out_size // 4
            assert count <= ABI["TANG_READ_WORDS"]
            # Без CS, такта или IO0 команда до Tang не доходит, и она молчит. Без другой линии Tang видит на ней единицу (подтяжка) —
            # и адрес не тот; а у ESP на этой линии всегда единица.
            lost = {"io1": 0x22222222, "io2": 0x44444444, "io3": 0x88888888}.get(self.torn, 0)
            words = [self.read(((request.arg[0] | lost) >> 2 & 0xFFF) + i & 0xFFF) | lost for i in range(count)]
            if self.torn and not lost: words = [0xFFFFFFFF] * count
            if time.monotonic() < self.dark_until:
                words = [0xFFFFFFFF] * count                # ПЛИС перезагружается: линию никто не держит
            elif self.clock > 10_000_000 and self.wait != self.extra or self.clock > self.limit:
                words = [(w << 4 | random.getrandbits(4)) & 0xFFFFFFFF for w in words]
            elif self.noise and random.random() < self.noise:
                words[random.randrange(count)] ^= 1 << random.randrange(32)
            return 0, (), struct.pack(f"<{count}I", *words)

    # ---- Регистры, номера слов ----

    def read(self, at: int) -> int:
        if at == 0: return ID
        if at == 1: return self.core << 24 | (0x01000A if self.core == OS_CORE else 0x010146)
        if at == 0x0F: return self.regs.get(0x0F, 0)
        if self.core == OS_CORE:
            if at == 2: return 1 | (not self.queue) << 1 | self.error << 3 | self.overflow << 4 | (self.mode & 1) << 5 | (self.mode >> 1 & 3) << 6 | self.monitor << 12
            if at == 4:
                free = 0 if self.stuck else 512
                return free ^ free >> 1                     # код Грея
            if at == 0x10: return self.mode
            return 0
        if self.core == TS:
            if at == 0x0C: return self.box.get("answer", 0)
            if at == 0x13: return self.flash_busy
            if 0x20 <= at < 0x30: return self.flash_buffer[at - 0x20]
        return 0

    def write(self, at: int, word: int) -> None:
        if at == 0x0F:
            self.regs[0x0F] = word
            return
        if at == 0x3C:
            assert word == 0x424F4F54
            self.reload(TS)
        elif self.core == OS_CORE:
            if at == 0x11:
                if word & 1: self.reset_accelerator()
            elif at == 0x10:
                assert word >> 1 & 3 != 3
                self.mode = word
                self.mode_log.append(word)
            else:
                assert 0x10000 <= at < 0x20000, hex(at)
                self.words.append(word)
                self.queue.append(word)
                self.run()
        elif self.core == TS:
            if at == 0x0D: self.page = word
            elif at == 0x12: self.flash(word)
            elif 0x20 <= at < 0x30: self.flash_buffer[at - 0x20] = word
            elif 0x80 <= at < 0x100:
                self.box[self.page * 128 + at - 0x80] = word
                if self.page * 128 + at - 0x80 == 0: self.order(word)
            else: raise AssertionError(f"запись в TS-Config по адресу {at:#x}")
        else:
            raise AssertionError("чужому ядру ничего писать нельзя")

    def flash(self, order: int) -> None:
        sent, wanted, keep = order & 0xFF, order >> 8 & 0xFF, order >> 16 & 1
        raw = struct.pack(">16I", *self.flash_buffer)
        if sent:
            assert sent == 4 and raw[0] == 3 and not wanted and keep, "эта команда flash здесь не нужна"
            self.flash_at = int.from_bytes(raw[1:4], "big")
        if wanted:
            assert self.flash_at is not None
            whole = self.slot4 + b"\xff" * 4096 if self.flash_at >= 0x400000 else b"\xff" * 4096
            at = self.flash_at & 0xFFFFF
            self.flash_buffer = list(struct.unpack(">16I", whole[at:at + 64]))
            self.flash_at = self.flash_at + wanted if keep else None

    def order(self, word: int) -> None:
        assert word >> 24 == 0xB7 and word >> 16 & 0xFF == 9 and self.box[1] == 0x400000
        self.box["answer"] = 0xC2 << 24 | self.bl616 << 16 | word & 0xFFFF
        if self.bl616 != 0x10: return
        self.booted += 1
        if self.boots:
            threading.Timer(0.03, self.reload, (OS_CORE, self.loads)).start()

    # ---- Ускоритель ----

    def run(self) -> None:
        while self.queue and not self.error:
            size = self.execute(self.queue)
            if size < 0: return
            del self.queue[:size]

    def fail(self, what: str) -> int:
        self.error, self.failure = True, what
        return 0

    def execute(self, q: list[int]) -> int:
        """Исполнить первую команду очереди; −1 — пришла ещё не вся."""
        code, low = q[0] >> 24, q[0] & 0xFFFFFF
        sizes = {0: 1, 1: 1, 2: 1, 3: 4, 4: 3, 5: 3, 0x10: 4, 0x11: 4, 0x12: 3, 0x20: 1, 0x21: 2, 0x22: 5 if low & 0x100 else 1, 0x30: 2, 0x31: 1, 0x32: 1, 0x40: 5, 0x42: 3 + (low + 1) // 2, 0x43: 15, 0x44: 2 + 2 * (low & 0xFFF)}
        if code not in sizes: return self.fail(f"неизвестная команда {q[0]:08x}")
        size = sizes[code]
        if len(q) < size: return -1
        a = q[1:size]
        pair = lambda w: (w & 0xFFFF, w >> 16)                                          # noqa: E731
        signed = lambda w: struct.unpack("<hh", struct.pack("<I", w))                   # noqa: E731
        if code == 3:
            width, height = pair(a[2])
            stride, form = a[1] & 0xFFF, a[1] >> 16 & 15
            bits = {0: 16, 1: 32, 2: 16, 3: 8, 4: 8, 5: 4, 6: 1}[form]
            if not width or width > 2040 or height > 2048 or stride * 32 < width * bits or a[0] + stride * height > 2 << 20: return self.fail("поверхность")
            self.surfaces[low] = Surface(a[0], form, stride, width, height)
        elif code in (1, 2):
            if low not in self.surfaces: return self.fail("нет поверхности")
            if code == 1: self.target, self.clip = self.surfaces[low], (0, 0, self.surfaces[low].width, self.surfaces[low].height)
            else: self.source = self.surfaces[low]
        elif code == 4:
            (x0, y0), (x1, y1) = signed(a[0]), signed(a[1])
            self.clip = max(x0, 0), max(y0, 0), min(x1, self.target.width), min(y1, self.target.height)
        elif code == 5: self.font = (low, a[0], a[1] & 0xFFFF)
        elif code == 0x10:
            (x, y), (w, h) = signed(a[1]), pair(a[2])
            if max(w, h) > 4095: return self.fail("заливка")
            cut = max(x, self.clip[0]), max(y, self.clip[1]), min(x + w, self.clip[2]), min(y + h, self.clip[3])
            self.target.erase(*cut)
            self.target.fills.append((*cut, a[0]))
            for at in Surface.grid(*cut): self.target.points[at] = a[0] & 0xFFFF
        elif code == 0x11:
            (sx, sy), (dx, dy), (w, h) = signed(a[0]), signed(a[1]), pair(a[2])
            if self.source.form != self.target.form: return self.fail("копирование")
            x0, y0, x1, y1 = max(dx, self.clip[0]), max(dy, self.clip[1]), min(dx + w, self.clip[2]), min(dy + h, self.clip[3])
            self.target.erase(x0, y0, x1, y1)
            for (x, y), v in self.source.letters.items():
                at = x - sx + dx, y - sy + dy
                if x0 <= at[0] < x1 and y0 <= at[1] < y1: self.target.letters[at] = v
            for (x, y), v in self.source.points.items():
                at = x - sx + dx, y - sy + dy
                if x0 <= at[0] < x1 and y0 <= at[1] < y1 and at[0] % 40 == at[1] % 40 == 20: self.target.points[at] = v
        elif code == 0x12:
            w, h = pair(a[1])
            bits = {0: 16, 1: 32, 4: 8}[self.target.form]
            words = (w * bits + 31) // 32 * h
            if len(q) < size + words: return -1
            x, y = signed(a[0])
            if x < 0 or y < 0 or x + w > self.target.width or y + h > self.target.height: return self.fail("выгрузка за краем")
            if self.target.form == 0:                       # картинка: рисунок не храним, но буквы она закрывает
                self.target.erase(x, y, x + w, y + h)
                for px, py in Surface.grid(x, y, x + w, y + h):
                    self.target.points[px, py] = q[size + (py - y) * (words // h) + (px - x) // 2] >> (px - x) % 2 * 16 & 0xFFFF
                return size + words
            assert x == 0
            for row in range(h):
                n = words // h
                for i in range(n): self.memory[self.target.base + (y + row) * self.target.stride + i] = q[size + row * n + i]
            return size + words
        elif code == 0x20: self.flipped = self.surfaces[low]
        elif code == 0x22:                                                              # слой: здесь нужен только указатель мыши
            if low & 7 != 4: return self.fail("лишний слой")
            if low & 0x100:
                (dx, dy), (w, h) = pair(a[1]), pair(a[2])
                limit = {0: (1280, 720), 1: (1216, 684), 2: (1152, 648)}[self.mode >> 1 & 3]
                if not w or not h or dx + w > limit[0] or dy + h > limit[1] or w > 248 or a[3] % 8 or not low & 0x200: return self.fail("указатель")
                shape = next(n for n, s in self.surfaces.items() if s.form == 1 and s.base <= a[0] < s.base + s.stride * s.height)
                x, y = (a[0] - self.surfaces[shape].base) % a[3], (a[0] - self.surfaces[shape].base) // a[3]
                self.arrow, self.arrow_size = (dx - x, dy - y, shape - 4), (w, h)
            else: self.arrow = None
        elif code == 0x43:                                                              # сплошная фигура закрывает буквы под собой
            x0, y0, x1, y1 = (struct.unpack("<i", struct.pack("<I", w))[0] / 256 for w in a[:4])
            self.shapes += 1
            if self.paint >> 24 == 255 and not a[13]:                                    # не рамка и не тень
                self.target.erase(max(round(x0) + 2, self.clip[0]), max(round(y0) + 2, self.clip[1]), min(round(x1) - 2, self.clip[2]), min(round(y1) - 2, self.clip[3]))
        elif code == 0x30: self.paint = a[0]
        elif code == 0x42:
            atlas, table, count = self.font
            assert self.surfaces[atlas].form == 4
            x, y = (struct.unpack("<i", struct.pack("<I", w))[0] / 256 for w in a[:2])
            for number in [n for w in a[2:] for n in pair(w)][:low]:
                if number >= count: continue
                assert table + 4 * number in self.memory, "таблица знаков не выгружена"
                if self.clip[0] <= x < self.clip[2] and self.clip[1] <= y < self.clip[3]:
                    self.target.letters[round(x), round(y)] = CHARS[number], self.paint
                x += self.memory[table + 4 * number + 3] / 256
        return size

    # ---- Что видно ----

    def rows(self, x0: int = 0, x1: int = 1280) -> list[list]:
        """Строки показанного кадра сверху вниз: у каждой — буквы слева направо с их местами. Промежуток между текстами — пробелы."""
        with self.lock:
            if not self.flipped: return []
            found: dict = {}
            for (x, y), (letter, _) in self.flipped.letters.items():
                if x0 <= x < x1: found.setdefault(y, []).append((x, letter))
        out = []
        for y in sorted(found):
            row = []
            for x, letter in sorted(found[y]):
                if row and x - row[-1][0] > 18: row += [(row[-1][0] + 1, y, " ")] * (round((x - row[-1][0]) / 11) - 1)
                row.append((x, y, letter))
            while row and row[0][2] == " ": row.pop(0)
            while row and row[-1][2] == " ": row.pop()
            if row: out.append(row)
        return out

    def lines(self, x0: int = 0, x1: int = 1280) -> list[str]:
        return ["".join(letter for _, _, letter in row) for row in self.rows(x0, x1)]

    def where(self, text: str) -> tuple[int, int] | None:
        """Где на экране начинается этот текст: перо первой буквы."""
        for row in self.rows():
            at = "".join(letter for _, _, letter in row).find(text)
            if at >= 0: return row[at][:2]
        return None

    def color(self, x: int, y: int) -> tuple[int, int, int] | None:
        """Цвет показанного кадра в ближайшей из редких точек; None — там нарисовано что-то сложное."""
        with self.lock:
            c = self.flipped.points.get((x // 40 * 40 + 20, y // 40 * 40 + 20)) if self.flipped else None
        return None if c is None else ((c >> 11) * 255 // 31, (c >> 5 & 63) * 255 // 63, (c & 31) * 255 // 31)

    def settle(self) -> None:
        """Дождаться, пока ускорителю перестанут слать команды."""
        seen, since = -1, time.monotonic()
        while time.monotonic() - since < 0.12:
            if len(self.words) != seen: seen, since = len(self.words), time.monotonic()
            time.sleep(0.01)


def save(tang: Tang, path: Path) -> None:
    path.write_text("\n".join(f"{w:08x}" for w in tang.words) + "\n", encoding="ascii")
