"""Файлы HE-AAC и HE-AAC v2 для проверки: обычный AAC от ffmpeg, а в каждый его кадр вписаны случайные, но правильные подсказки о верхних
частотах и стерео. Свободного кодера, который пользуется всеми возможностями формата, нет, а тут за одну песню бывает всё: любые деления
кадра по времени, общая громкость пары, сглаживание, чистые тона, смена полос посреди песни."""
import re
from copy import deepcopy
from math import log2
from pathlib import Path
from random import Random

TABLES = Path(__file__).parents[2] / "formats" / "aac" / "src" / "tables.rs"
RATES = 96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000


def table(name: str) -> str:
    return re.search(rf"pub const {name}: .*?= \[(.*?)\n\];", TABLES.read_text("utf-8"), re.S)[1]


def codes(name: str) -> list[dict]:
    """Коды из таблиц модуля: что значит слово → (слово, длина). Правильность самих таблиц проверяет ffmpeg: он читает этот же поток."""
    found = []
    for runs, signs in re.findall(r"runs: &\[(.*?)\],\s*signs: &\[(.*?)\]", table(name), re.S):
        lengths = [int(length) for count, length in re.findall(r"\((\d+), (\d+)\)", runs) for _ in range(int(count))]
        signs = [int(sign) for sign in re.findall(r"\d+", signs)]
        word, book = 0, {}
        for sign, length in zip(signs, lengths, strict=True):
            book[sign - len(signs) // 2] = word >> 32 - length, length
            word += 1 << 32 - length
        found.append(book)
    return found


ENVELOPE, STEREO = codes("ENVELOPE"), codes("STEREO")
BEGIN, END = ([[int(one) for one in re.findall(r"\d+", row)] for row in table(name).split("\n") if row.strip()] for name in ("BEGIN", "END"))


class Bits:
    def __init__(self) -> None:
        self.value, self.count = 0, 0

    def put(self, value: int, count: int) -> None:
        assert 0 <= value < 1 << count or not count
        self.value, self.count = self.value << count | value, self.count + count

    def bytes(self) -> bytes:
        rest = -self.count % 8
        return (self.value << rest).to_bytes((self.count + rest) // 8, "big")


def near(x: float) -> int:
    return int(x + 0.5)


def split(low: int, high: int, count: int) -> list[int]:
    edges = [near(low * (high / low) ** (at / count)) for at in range(count + 1)]
    return sorted(b - a for a, b in zip(edges, edges[1:]))


def bands(rate: int, start: int, stop: int, over: int, scale: int, alter: int, noise: int) -> tuple[int, int, int] | None:
    """Сколько мелких групп, крупных и групп шума. None — такого сочетания стандарт не разрешает."""
    low = BEGIN[rate][start]
    high = min(64, {14: 2 * low, 15: 3 * low}.get(stop) or END[rate][stop])
    if not 0 < high - low <= (48 if RATES[rate] <= 32000 else 35 if RATES[rate] == 44100 else 32):
        return None
    if scale:
        half = 7 - scale
        two = high / low > 2.2449
        middle = 2 * low if two else high
        widths = split(low, middle, 2 * near(half * log2(middle / low))) if near(half * log2(middle / low)) else [0]
        if two:
            count = 2 * near(half * log2(high / middle) / (1.3 if alter else 1))
            if not count:
                return None
            more = split(middle, high, count)
            if more[0] < widths[-1]:
                change = min(widths[-1] - more[0], (more[-1] - more[0]) // 2)
                more[0], more[-1] = more[0] + change, more[-1] - change
            widths = widths + sorted(more)
    else:
        step = 1 + alter
        count = 2 * near((high - low) / 4) if alter else (high - low) // 2 * 2
        if not count:
            return None
        widths = [step] * count
        rest = high - low - step * count
        for at in range(abs(rest)):
            widths[-1 - at if rest > 0 else at] += 1 if rest > 0 else -1
    if min(widths) < 1 or len(widths) - over < 1:
        return None
    first = low + sum(widths[:over])
    count = len(widths) - over
    quiet = max(1, near(noise * log2(high / first)))
    edges = [low + sum(widths[:at]) for at in range(len(widths) + 1)]
    return None if first > 32 or quiet > 5 or not copies(rate, low, first, edges) else (count, (count + 1) // 2, quiet)


def copies(rate: int, low: int, first: int, edges: list[int]) -> bool:
    """Сложатся ли верхние полосы из копий нижних целиком. Если самый верх остался пустым, ffmpeg играет там что попало: не проверить."""
    goal = near(2048000 / RATES[rate])
    last = len(edges) - 1
    at = next(at for at, edge in enumerate(edges) if edge >= goal) if goal < edges[-1] else last
    high, done, sizes = low, first, []
    while True:
        top = next((edge for edge in edges[at::-1] if edge <= low - 1 + high - (edge + low) % 2), None)
        if top is None:
            return False
        if top > done:
            sizes.append(top - done)
            done = high = top
        else:
            high = first
        if edges[at] < top + 3:
            at = last
        if top == edges[-1]:
            return len(sizes) < 6 and (len(sizes) == 1 or sizes[-1] > 2)
        if len(sizes) > 6:
            return False


class Channel:
    def __init__(self) -> None:
        self.end, self.loud, self.fine, self.hiss = 16, None, False, None


class Upper:
    """Подсказки о верхних частотах для кадра за кадром."""
    def __init__(self, dice: Random, rate: int, two: bool, stereo: bool) -> None:
        self.dice, self.rate, self.two, self.stereo = dice, rate, two, stereo
        self.channels = [Channel() for _ in range(1 + two)]
        self.header, self.place, self.like, self.frame, self.coupled = None, None, None, 0, False

    def write(self) -> bytes:
        dice, bits = self.dice, Bits()
        bits.put(13, 4)
        begin, self.changed = self.frame % 12 == 0, False
        self.frame += 1
        bits.put(begin, 1)
        if begin:
            self.start(bits)
        (rough, *_), (fine, wide, quiet) = self.header
        bits.put(0, 1)
        sides = self.channels
        coupled = self.two and dice.random() < 0.5 and sides[0].end == sides[1].end
        if self.two:
            bits.put(coupled, 1)
            if coupled != self.coupled:
                sides[1].loud = sides[1].hiss = None           # числа второго канала теперь значат другое: разность не с чем считать
            self.coupled = coupled
        grids = []
        for side in sides[:1] if coupled else sides:
            grids.append(self.grid(bits, side, rough))
        if coupled:
            grids *= 2
            sides[1].end = sides[0].end
        ways = []
        for side, (times, fines, step) in zip(sides, grids):
            count = len(fines)
            louds = [dice.random() < 0.5 and (at > 0 or side.loud is not None and not begin) for at in range(count)]
            hiss = [dice.random() < 0.5 and (at > 0 or side.hiss is not None and not begin) for at in range(min(count, 2))]
            ways.append((louds, hiss))
            for way in louds + hiss:
                bits.put(way, 1)
        for _ in sides[:1] if coupled else sides:
            for _ in range(quiet):
                bits.put(dice.randrange(4), 2)
        jobs = [lambda n=n, what=what: what(bits, sides[n], grids[n], ways[n], n == 1 and coupled) for n in range(len(sides)) for what in (self.louds, self.hiss)]
        for job in jobs if coupled else jobs[::2] + jobs[1::2]:
            job()
        for _ in sides:
            # Звучал ли тон раньше, после смены полос каждый решает по-своему: в таком кадре тонов нет.
            tones = dice.random() < 0.4 and not self.changed
            bits.put(tones, 1)
            for _ in range(fine if tones else 0):
                bits.put(dice.random() < 0.2, 1)
        bits.put(self.stereo, 1)
        if self.stereo:
            more = Bits()
            more.put(2, 2)
            self.place_all(more, begin)
            more = more.bytes()
            bits.put(min(len(more), 15), 4)
            if len(more) >= 15:
                bits.put(len(more) - 15, 8)
            bits.put(int.from_bytes(more, "big"), 8 * len(more))
        return bits.bytes()

    def start(self, bits: Bits) -> None:
        dice, before = self.dice, self.header
        if self.header and dice.random() < 0.6:
            head, counts = self.header
            # Сглаживание посреди песни не включаем: ffmpeg не помнит, от чего сглаживать.
            head = (dice.randrange(2), *head[1:7], *(dice.randrange(4) for _ in range(2)), dice.randrange(2), head[10])
        else:
            while True:
                head = (dice.randrange(2), dice.randrange(16), dice.randrange(16), dice.randrange(4), dice.randrange(4), dice.randrange(2), dice.randrange(4),
                        *(dice.randrange(4) for _ in range(2)), *(dice.randrange(2) for _ in range(2)))
                counts = bands(self.rate, *head[1:7])
                if counts:
                    break
        self.header = head, counts
        self.changed = not before or before[0][1:7] != head[1:7]
        for value, count in zip((*head[:4], 0, 1, 1, *head[4:]), (1, 4, 4, 3, 2, 1, 1, 2, 1, 2, 2, 2, 1, 1), strict=True):
            bits.put(value, count)

    def grid(self, bits: Bits, side: Channel, rough: int) -> tuple:
        """Деление кадра по времени: подбираем случайное, пока границы не встанут по порядку."""
        dice = self.dice
        lead = side.end - 16
        while True:
            kind = dice.choice((2, 3) if lead else (0, 1, 2, 3))
            fields = [(kind, 2)]
            if kind == 0:
                power = dice.randrange(3)
                fine = dice.randrange(2)
                fields += [(power, 2), (fine, 1)]
                times, fines = [16 * at >> power for at in range((1 << power) + 1)], [fine] * (1 << power)
                rough = rough if power else 0
            else:
                late, tail = kind & 2, kind & 1
                last = dice.randrange(4) if tail else 0
                heads, tails = (dice.randrange(4) if one else 0 for one in (late, tail))
                fields += [(lead, 2)] * bool(late) + [(last, 2)] * bool(tail) + [(heads, 2)] * bool(late) + [(tails, 2)] * bool(tail)
                count = heads + tails + 1
                times = [lead if late else 0] + [0] * (count - 1) + [16 + last]
                for at in range(heads):
                    step = dice.randrange(4)
                    fields.append((step, 2))
                    times[at + 1] = times[at] + 2 * step + 2
                for at in range(tails):
                    step = dice.randrange(4)
                    fields.append((step, 2))
                    times[count - 1 - at] = times[count - at] - 2 * step - 2
                fields.append((dice.randrange(min(count + 2, 1 << count.bit_length())), count.bit_length()))
                fines = [dice.randrange(2) for _ in range(count)]
                fields += [(fine, 1) for fine in (fines[::-1] if kind == 1 else fines)]
                if count > 5 or any(a >= b for a, b in zip(times, times[1:])):
                    continue
            break
        for value, count in fields:
            bits.put(value, count)
        side.end = times[-1]
        return times, fines, rough

    def louds(self, bits: Bits, side: Channel, grid: tuple, ways: tuple, balance: bool) -> None:
        _, fines, rough = grid
        by_time, first = ENVELOPE[4 * rough + 2 * balance:][:2]
        fine, wide, _ = self.header[1]
        most = 24 >> rough if balance else 63 >> rough
        middle = most // 2 if balance else 34 >> rough
        for now, way in zip(fines, ways[0]):
            count = fine if now else wide
            goal = [min(most, max(0, middle + self.dice.randrange(-3, 4) - at // 4)) for at in range(count)]
            if way:
                odd = fine % 2
                before = side.loud
                if now and not side.fine:
                    before = [before[(at + odd) // 2] for at in range(count)]
                elif side.fine and not now:
                    before = [before[2 * at - odd if at else 0] for at in range(count)]
                steps = [b - a for a, b in zip(before, goal)]
            else:
                bits.put(goal[0], 7 - rough - balance)
                steps = [b - a for a, b in zip(goal, goal[1:])]
            book = by_time if way else first
            most_step = max(book)
            done = []
            value = goal[0]
            for at, step in enumerate(steps):
                step = max(-most_step, min(most_step, step))
                value = before[at] + step if way else value + step
                done.append(value)
                bits.put(*book[step])
            side.loud, side.fine = done if way else [goal[0], *done], bool(now)

    def hiss(self, bits: Bits, side: Channel, _grid: tuple, ways: tuple, balance: bool) -> None:
        by_time, first = ENVELOPE[8 + balance], ENVELOPE[5 + 2 * balance]
        for way in ways[1]:
            goal = [self.dice.randrange(3, 12) for _ in range(self.header[1][2])]
            if way:
                for a, b in zip(side.hiss, goal):
                    bits.put(*by_time[b - a])
            else:
                bits.put(goal[0], 5)
                for a, b in zip(goal, goal[1:]):
                    bits.put(*first[b - a])
            side.hiss = goal

    def place_all(self, bits: Bits, begin: bool) -> None:
        """Стерео: места групп между колонками и похожесть каналов."""
        dice = self.dice
        bits.put(begin, 1)
        if begin:
            self.modes = [dice.choice((None, 0, 1, 3, 4)) for _ in range(2)]
            for mode in self.modes:
                bits.put(mode is not None, 1)
                if mode is not None:
                    bits.put(mode, 3)
            bits.put(0, 1)
            self.place, self.like = None, None
        uneven = dice.randrange(2)
        index = dice.randrange(1 if begin and not uneven else 0, 4)  # новая запись не может начаться с «всё как было»
        bits.put(uneven, 1)
        bits.put(index, 2)
        count = index + 1 if uneven else (0, 1, 2, 4)[index]
        for end in sorted(dice.sample(range(31), count)) if uneven else ():
            bits.put(end, 5)
        place, like = self.modes
        if place is not None:
            fine = place > 2
            self.place = self.numbers(bits, STEREO[0 if fine else 2:][:2], self.place, count, (10, 20)[place % 3], *((-15, 15) if fine else (-7, 7)))
        if like is not None:
            self.like = self.numbers(bits, STEREO[4:], self.like, count, (10, 20)[like % 3], 0, 7)

    def numbers(self, bits: Bits, books: list, last: list | None, count: int, size: int, low: int, high: int) -> list | None:
        for _ in range(count):
            goal = [self.dice.randint(low, high) for _ in range(size)]
            way = last is not None and self.dice.random() < 0.5
            bits.put(way, 1)
            for a, b in zip(last if way else [0, *goal], goal):
                bits.put(*books[way][b - a])
            last = goal
        return last


def raised(data: bytes, seed: int, stereo: bool = False) -> bytes:
    """Вписать в поток AAC подсказки о верхних частотах: каждому кадру — свои."""
    out, at, upper = [], 0, None
    while at < len(data):
        size = (data[at + 3] & 3) << 11 | data[at + 4] << 3 | data[at + 5] >> 5
        head, frame = bytearray(data[at:at + 7]), data[at + 7:at + size]
        at += size
        if upper is None:
            two = (head[2] & 1) << 2 | head[3] >> 6 == 2
            upper = Upper(Random(seed), (head[2] >> 2 & 15) - 3, two, stereo)
        # Кадр кончается тремя единицами и нулями до целого байта: наше место — перед единицами.
        value = int.from_bytes(frame, "big")
        zeros = (value & -value).bit_length() - 1
        assert value >> zeros & 7 == 7 and zeros < 8
        bits = Bits()
        bits.value, bits.count = value >> zeros + 3, len(frame) * 8 - zeros - 3
        # В добавку к кадру влезает 269 байтов. Не влезло — придумываем кадр заново.
        while len(more := (trial := deepcopy(upper)).write()) > 269:
            upper.dice.random()
        upper = trial
        bits.put(6, 3)
        bits.put(min(len(more), 15), 4)
        if len(more) >= 15:
            bits.put(len(more) - 14, 8)
        bits.put(int.from_bytes(more, "big"), 8 * len(more))
        bits.put(7, 3)
        frame = bits.bytes()
        size = len(frame) + 7
        head[3], head[4], head[5] = head[3] & 0xFC | size >> 11, size >> 3 & 0xFF, head[5] & 0x1F | (size & 7) << 5
        out.append(bytes(head) + frame)
    return b"".join(out)
