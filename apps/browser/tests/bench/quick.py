"""Быстрый снимок стола: команды ускорителя исполняет не настоящее ядро в симуляторе (это минуты), а numpy (это секунды).

Точки страницы, заливки и копии здесь точные; края букв, круглых углов и значков — похожие, поэтому для сверки «точка в точку» есть
screen/picture.py ОС. Форматы команд — GPU2D.md и modules/screen/src/commands.rs.
"""
import struct

import numpy as np
from PIL import Image

SIZES = {0: 1, 1: 1, 2: 1, 3: 4, 4: 3, 5: 3, 0x10: 4, 0x11: 4, 0x12: 3, 0x20: 1, 0x21: 2, 0x30: 2, 0x31: 1, 0x32: 1, 0x40: 5, 0x43: 15}
BITS = {0: 16, 1: 32, 2: 16, 3: 8, 4: 8, 5: 4, 6: 1}
KIND = {0: np.uint16, 1: np.uint32, 2: np.uint16, 3: np.uint8, 4: np.uint8}


def pair(w):
    return int(w) & 0xFFFF, int(w) >> 16


def signed(w):
    return struct.unpack("<hh", struct.pack("<I", int(w)))


def whole(w):
    return struct.unpack("<i", struct.pack("<I", int(w)))[0]


class Board:
    def __init__(self):
        self.memory = np.zeros(2 << 20, np.uint32)
        self.shapes, self.target, self.source, self.clip = {}, None, None, (0, 0, 0, 0)
        self.font, self.color, self.shown, self.plane, self.arrow, self.path = None, 0, None, None, None, None

    def view(self, number):
        """Поверхность как таблица точек: пишем в неё — меняется память."""
        base, form, stride, width, height = self.shapes[number]
        row = stride * 32 // BITS[form]
        return self.memory[base:base + stride * height].view(KIND[form]).reshape(height, row)[:, :width]

    def cut(self, x, y, w, h):
        x0, y0, x1, y1 = self.clip
        return max(x, x0), max(y, y0), min(x + w, x1), min(y + h, y1)

    def blend(self, x, y, cover):
        """Положить краску: cover — доля в каждой точке, 0…1."""
        h, w = cover.shape
        x0, y0, x1, y1 = self.cut(x, y, w, h)
        if x0 >= x1 or y0 >= y1:
            return
        part = cover[y0 - y:y1 - y, x0 - x:x1 - x] * ((self.color >> 24) / 255)
        place = self.view(self.target)[y0:y1, x0:x1]
        if self.shapes[self.target][1] != 0:
            return                                                                      # слой с прозрачностью: указатель мыши рисуем не мы
        old = place.astype(np.uint32)
        out = 0
        for shift, bits, at in ((11, 5, 16), (5, 6, 8), (0, 5, 0)):
            most = (1 << bits) - 1
            own = (old >> shift & most) * (255 / most)
            new = own + ((self.color >> at & 255) - own) * part
            out = out | (np.round(new * most / 255).astype(np.uint32) << shift)
        place[...] = out

    def run(self, words):
        q, at, end = np.asarray(words, np.uint32), 0, len(words)
        while at < end:
            code, low = int(q[at]) >> 24, int(q[at]) & 0xFFFFFF
            size = {0x22: 5 if low & 0x100 else 1, 0x42: 3 + (low + 1) // 2, 0x44: 2 + 2 * (low & 0xFFF)}.get(code) or SIZES[code]
            a = q[at + 1:at + size]
            at += size
            if self.path and code != 0x44:
                self.contour()
            if code == 3:
                self.shapes[low] = (int(a[0]), int(a[1]) >> 16 & 15, int(a[1]) & 0xFFF, *pair(a[2]))
            elif code == 1:
                self.target, self.clip = low, (0, 0, *self.shapes[low][3:])
            elif code == 2:
                self.source = low
            elif code == 4:
                (x0, y0), (x1, y1) = signed(a[0]), signed(a[1])
                self.clip = max(x0, 0), max(y0, 0), min(x1, self.shapes[self.target][3]), min(y1, self.shapes[self.target][4])
            elif code == 5:
                self.font = low, int(a[0]), int(a[1]) & 0xFFFF
            elif code == 0x10:
                x0, y0, x1, y1 = self.cut(*signed(a[1]), *pair(a[2]))
                if x0 < x1 and y0 < y1:
                    kind = KIND[self.shapes[self.target][1]]
                    self.view(self.target)[y0:y1, x0:x1] = int(a[0]) & np.iinfo(kind).max
            elif code == 0x11:
                (sx, sy), (dx, dy) = signed(a[0]), signed(a[1])
                x0, y0, x1, y1 = self.cut(dx, dy, *pair(a[2]))
                if x0 < x1 and y0 < y1:
                    self.view(self.target)[y0:y1, x0:x1] = self.view(self.source)[y0 - dy + sy:y1 - dy + sy, x0 - dx + sx:x1 - dx + sx].copy()
            elif code == 0x12:
                (x, y), (w, h) = signed(a[0]), pair(a[1])
                base, form, stride, *_ = self.shapes[self.target]
                line = (w * BITS[form] + 31) // 32
                if at + line * h > len(q):
                    break                                                               # снимок сделан посреди выгрузки: остаток ещё в пути
                data = q[at:at + line * h].reshape(h, line)
                at += line * h
                rows = np.ascontiguousarray(data).view(KIND[form]).reshape(h, -1)[:, :w]
                self.view(self.target)[y:y + h, x:x + w] = rows
            elif code == 0x20:
                self.shown = low
            elif code == 0x22 and low & 7 == 0:
                self.plane = (int(a[0]) & 0x1FFFFF, int(a[0]) >> 31, pair(a[1]), pair(a[2]), int(a[3])) if low & 0x100 else None
            elif code == 0x22:
                self.arrow = (int(a[0]), pair(a[1]), pair(a[2]), int(a[3])) if low & 0x100 else None
            elif code == 0x30:
                self.color = int(a[0])
            elif code == 0x42:
                self.text(a, low)
            elif code == 0x43:
                self.shape(a, low)
            elif code == 0x44:
                column, row = signed(a[0])
                self.path = self.path or ([], low >> 23 & 1)
                for one, two in zip(a[1::2], a[2::2]):
                    (x0, y0), (x1, y1) = pair(one), pair(two)
                    self.path[0].append((x0 / 256 + column * 64, y0 / 256 + row * 16, x1 / 256 + column * 64, y1 / 256 + row * 16))

    def text(self, a, count):
        atlas, table, most = self.font
        letters = self.view(atlas)
        x, y = whole(a[0]), whole(a[1])
        for number in [n for w in a[2:] for n in pair(w)][:count]:
            if number >= most:
                continue
            place, size, shift, step = self.memory[table + 4 * number:table + 4 * number + 4]
            (px, py), (w, h), (dx, dy) = pair(place), pair(size), signed(shift)
            if w and h:
                self.blend((x >> 8) + dx, (y >> 8) - dy, letters[py:py + h, px:px + w] / 255)
            x += int(step)

    def shape(self, a, flags):
        x0, y0, x1, y1 = (whole(w) // 256 for w in a[:4])
        x0, y0, x1, y1 = self.cut(x0 - 1, y0 - 1, x1 - x0 + 3, y1 - y0 + 3)
        if x0 >= x1 or y0 >= y1:
            return
        cx, cy = whole(a[4]) / 256, whole(a[5]) / 256
        (hx, hy), corners = (v / 16 for v in pair(a[10])), [v / 16 for w in a[11:13] for v in pair(w)]
        soft, line = pair(a[13])
        x, y = np.arange(x0, x1) + 0.5 - cx, (np.arange(y0, y1) + 0.5 - cy)[:, None]
        radius = np.where(y > 0, np.where(x > 0, corners[0], corners[1]), np.where(x > 0, corners[2], corners[3]))
        dx, dy = np.abs(x) - hx + radius, np.abs(y) - hy + radius
        far = np.hypot(np.maximum(dx, 0), np.maximum(dy, 0)) + np.minimum(np.maximum(dx, dy), 0) - radius
        if line:
            far = np.maximum(far, -far - line / 16)
        if flags & 8:
            part = np.clip(0.5 - far * (soft / 65536 if soft else 1), 0, 1)
            part = part * part * (3 - 2 * part)
        else:
            part = np.clip(0.5 - far, 0, 1)
        self.blend(x0, y0, part)

    def contour(self):
        """Залить контур: на каждой из четырёх строчек внутри точки считаем, сколько раз он её обошёл."""
        lines, holes = self.path
        self.path = None
        if not lines:
            return
        all_ = np.array(lines)
        x0, y0, x1, y1 = self.cut(int(all_[:, ::2].min()) - 1, int(all_[:, 1::2].min()) - 1, int(np.ptp(all_[:, ::2])) + 4, int(np.ptp(all_[:, 1::2])) + 4)
        if x0 >= x1 or y0 >= y1:
            return
        fine, wide, high = 4, (x1 - x0) * 4, (y1 - y0) * 4
        turn = np.zeros((high, wide + 1), np.int32)
        for ax, ay, bx, by in lines:
            way = 1 if by > ay else -1
            if way < 0:
                ax, ay, bx, by = bx, by, ax, ay
            for row in range(max(int(np.ceil((ay - y0) * fine - 0.5)), 0), min(int(np.ceil((by - y0) * fine - 0.5)), high)):
                at = ax + (bx - ax) * ((row + 0.5) / fine + y0 - ay) / (by - ay)
                turn[row, min(max(round((at - x0) * fine), 0), wide)] += way
        inside = np.cumsum(turn, axis=1)[:, :wide]
        inside = (inside & 1 if holes else inside != 0).astype(np.float32)
        self.blend(x0, y0, inside.reshape(y1 - y0, fine, x1 - x0, fine).mean(axis=(1, 3)))

    def frame(self):
        out = self.view(self.shown).astype(np.uint32).copy()
        if self.plane:
            start, half, (dx, dy), (w, h), stride = self.plane
            out[dy:dy + h, dx:dx + w] = np.lib.stride_tricks.as_strided(self.memory[start:].view(np.uint16)[half:], (h, w), (stride * 4, 2))
        rgb = np.stack([(out >> 11) * 255 // 31, (out >> 5 & 63) * 255 // 63, (out & 31) * 255 // 31], axis=-1).astype(np.float32)
        if self.arrow:
            start, (dx, dy), (w, h), stride = self.arrow
            dots = np.lib.stride_tricks.as_strided(self.memory[start:], (h, w), (stride * 4, 4))
            for n, shift in enumerate((16, 8, 0)):                                      # цвет уже умножен на прозрачность
                rgb[dy:dy + h, dx:dx + w, n] = rgb[dy:dy + h, dx:dx + w, n] * (1 - (dots >> 24) / 255) + (dots >> shift & 255)
        return Image.fromarray(np.clip(rgb, 0, 255).astype(np.uint8))


def shot(tang, path):
    with tang.lock:
        words = np.array(tang.words, np.uint32)
    board = Board()
    board.run(words)
    board.frame().save(path)
