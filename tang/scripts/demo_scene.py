# SPDX-License-Identifier: Apache-2.0
#
# Показ ускорителя ядра ОС: сцена 1280×720 из команд ускорителя → симулятор (tb/tb_demo.sv) →
# картинка PNG. Запуск — scripts/run_demo.sh; здесь два шага:
#   python demo_scene.py make <папка>   — шрифты, маски, картинка и команды сцены → demo_cmd.hex;
#                                         печатает «n=… dump=…» для симулятора
#   python demo_scene.py png  <папка>   — demo_mem.hex → demo_frame.png и demo_zoom.png (увеличенные
#                                         куски), demo_marks.txt → время частей сцены
# Нужны Pillow и numpy. Шрифт — Segoe UI из Windows (C:/Windows/Fonts, только чтение).
#
# Всё, что видно на картинке, нарисовал ускоритель: этот сценарий только готовит слова команд —
# так же, как их будет готовить ОС на S31. Формат команд — в начале rtl/os_gpu.sv.

import os
import sys

import numpy as np
from PIL import Image, ImageDraw, ImageFont

FONTS = "C:/Windows/Fonts"
# Замена файлов шрифтов и строк окна 1 — для демы на плате (demo/os2d/tools/make_scene.py): там
# свободный шрифт Liberation Sans вместо Segoe UI и текст про плату, а не про симулятор.
FONT_FILES = {}
LINES = None

# ---------------------------------------------------------------------------------------------
# Команды ускорителя (слова по 32 бита)
# ---------------------------------------------------------------------------------------------
cmd = []          # все слова сцены
marks = []        # имена частей сцены: MARK 1, 2, … отделяет их


def u32(v):
    return v & 0xFFFFFFFF


def xy(x, y):                       # {y, x} — две половины по 16 бит со знаком
    return ((y & 0xFFFF) << 16) | (x & 0xFFFF)


def surface(n, base, fmt, stride, w, h):
    cmd.extend([0x03000000 | n, base, (fmt << 16) | stride, (h << 16) | w])


def target(n):
    cmd.append(0x01000000 | n)


def source(n):
    cmd.append(0x02000000 | n)


def fill(pix, x, y, w, h):
    cmd.extend([0x10000000, u32(pix), xy(x, y), (h << 16) | w])


def copy(sx, sy, dx, dy, w, h):
    cmd.extend([0x11000000, xy(sx, sy), xy(dx, dy), (h << 16) | w])


def upload(x, y, w, h, rows):       # rows — список строк, строка — список слов
    cmd.extend([0x12000000, xy(x, y), (h << 16) | w])
    for r in rows:
        cmd.extend(r)


def mark(name):
    marks.append(name)
    cmd.extend([0x21000000, len(marks)])


def paint(argb):
    cmd.extend([0x30000000, u32(argb)])


def opacity(a):
    cmd.append(0x31000000 | a)


def blend(m):
    cmd.append(0x32000000 | m)


# ---- градиенты (этап 5): таблица 256 цветов и параметры — так их будет готовить библиотека S31 ----
def gradient(stops):
    """Таблица GRADIENT по опорным цветам [(место 0…1, ARGB с обычной альфой)]: слово k — цвет
    середины своей доли (k + ½)/256, переход — в предумноженных цветах (как требует CSS)."""
    pm = [(t, (c >> 24) & 255, ((c >> 16) & 255) * ((c >> 24) & 255) / 255,
           ((c >> 8) & 255) * ((c >> 24) & 255) / 255, (c & 255) * ((c >> 24) & 255) / 255) for t, c in stops]
    words = []
    for k in range(256):
        t = (k + 0.5) / 256
        i = 0
        while i < len(pm) - 2 and t > pm[i + 1][0]:
            i += 1
        t0, t1 = pm[i][0], pm[i + 1][0]
        f = min(max((t - t0) / (t1 - t0), 0.0), 1.0) if t1 > t0 else 0.0
        ch = [round(pm[i][j] + (pm[i + 1][j] - pm[i][j]) * f) for j in range(1, 5)]
        words.append((ch[0] << 24) | (ch[1] << 16) | (ch[2] << 8) | ch[3])
    cmd.extend([0x33000100] + words)


def _c18(v):                        # 18 бит со знаком (переход не короче 8 точек)
    return u32(max(-131071, min(131071, round(v)))) & 0x3FFFF


def lin_grad(x0, y0, x1, y1, rep=0):
    """Линейный градиент: t = 0 в точке (x0, y0), t = 1 в (x1, y1); rep: 0 край, 1 повтор, 2 зеркало."""
    dx, dy = x1 - x0, y1 - y0
    l2 = dx * dx + dy * dy
    k = (1 << 20) / l2
    cmd.extend([0x34000000 | (rep << 1), _c18(dx * k), _c18(dy * k),
                u32(round(((0.5 - x0) * dx + (0.5 - y0) * dy) * k))])


def rad_grad(cx, cy, rx, ry=None, ang=0.0, rep=0):
    """Радиальный: t = 0 в центре, t = 1 на эллипсе с полуосями rx, ry, повёрнутом на ang градусов."""
    ry = rx if ry is None else ry
    import math
    c, s_ = math.cos(math.radians(ang)), math.sin(math.radians(ang))
    m = 1 << 20
    cmd.extend([0x34000001 | (rep << 1),
                _c18(m * c / rx), _c18(m * s_ / rx), u32(round(m * ((0.5 - cx) * c + (0.5 - cy) * s_) / rx)),
                _c18(-m * s_ / ry), _c18(m * c / ry), u32(round(m * (-(0.5 - cx) * s_ + (0.5 - cy) * c) / ry))])


def rect(x0, y0, x1, y1):           # края в точках, дробные: в команде — 24.8
    cmd.extend([0x40000000] + [u32(round(v * 256)) for v in (x0, y0, x1, y1)])


# SHAPE — круглая фигура (os_sdf.sv): флаги, рамка (точки), центр (точки), A…D, bx, by, радиусы
# углов r0…r3 (r0 — правый нижний, r1 — левый нижний, r2 — правый верхний, r3 — левый верхний),
# рамка t и ширина края w (точки). Флаги: 1 — кольцо, 2 — дуга, 4 — дуга больше 180°, 8 — плавный край
def shape(flags, box, cx, cy, abcd, bx, by, r, t=0.0, w=1.0):
    k = 0 if w <= 1.0 else round(65536 / w)
    s16 = lambda v: round(v * 16) & 0xFFFF
    cmd.extend([0x43000000 | flags] + [u32(round(v * 256)) for v in box] +
               [u32(round(cx * 256)), u32(round(cy * 256))] +
               [round(v * 65536) & 0x3FFFF for v in abcd] +
               [(s16(by) << 16) | s16(bx), (s16(r[1]) << 16) | s16(r[0]), (s16(r[3]) << 16) | s16(r[2]),
                (s16(t) << 16) | k])


ROT0 = (1.0, 0.0, 0.0, 1.0)


def rrect(x, y, w, h, r, soft=1.0, gauss=False, stroke=0.0):
    # скруглённый прямоугольник; r — число или (правый нижний, левый нижний, правый верхний, левый верхний)
    rr = (r,) * 4 if isinstance(r, (int, float)) else r
    m = soft / 2 + 1
    shape(8 if gauss else 0, (x - m, y - m, x + w + m, y + h + m), x + w / 2, y + h / 2, ROT0,
          w / 2, h / 2, rr, stroke, soft)


def ring(cx, cy, ro, ri=0.0, a0=None, a1=None, soft=1.0):
    # круг (ri = 0), кольцо, дуга или сектор от угла a0 до a1 (градусы, по часовой: экран, y вниз)
    import math
    flags, abcd = 1, ROT0
    if a0 is not None:
        al, th = math.radians((a0 + a1) / 2), math.radians((a1 - a0) / 2)
        abcd = (-math.sin(al + th), math.cos(al + th), math.sin(al - th), -math.cos(al - th))
        flags |= 2 | (4 if th > math.pi / 2 else 0)
    m = ro + soft / 2 + 1
    shape(flags, (cx - m, cy - m, cx + m, cy + m), cx, cy, abcd, ro, ro, (ro,) * 4,
          ro - ri if ri > 0 else 0.0, soft)


def capsule(x0, y0, x1, y1, half, rnd=True):
    # толстый отрезок толщиной 2·half: концы круглые (rnd) или плоские
    import math
    ln = math.hypot(x1 - x0, y1 - y0)
    c, s_ = (x1 - x0) / ln, (y1 - y0) / ln
    m = half + 1
    shape(0, (min(x0, x1) - m, min(y0, y1) - m, max(x0, x1) + m, max(y0, y1) + m),
          (x0 + x1) / 2, (y0 + y1) / 2, (c, s_, -s_, c), ln / 2 + (half if rnd else 0), half,
          (half if rnd else 0.0,) * 4)


# ---------------------------------------------------------------------------------------------
# Контуры (TILE, os_path.sv) — так их будет готовить библиотека S31: кривые Безье → отрезки (с
# допуском 1/8 точки) → куски по плиткам 64×16 → команды TILE полосами по 16 строк, слева направо.
# Формат TILE — предложение этапа 4 (начало rtl/os_gpu.sv).
# ---------------------------------------------------------------------------------------------
class Path:
    """Контур из замкнутых частей: move — новая часть, line / quad / cubic — к точке (в точках)."""
    TOL = 0.125

    def __init__(self):
        self.segs, self.cur, self.start = [], None, None

    def move(self, x, y):
        self.close()
        self.cur = self.start = (x, y)
        return self

    def line(self, x, y):
        if (x, y) != self.cur:
            self.segs.append((self.cur, (x, y)))
        self.cur = (x, y)
        return self

    def quad(self, cx, cy, x, y):
        (x0, y0) = self.cur
        return self.cubic(x0 + 2 / 3 * (cx - x0), y0 + 2 / 3 * (cy - y0),
                          x + 2 / 3 * (cx - x), y + 2 / 3 * (cy - y), x, y)

    def cubic(self, ax, ay, bx, by, x, y):
        import math
        (x0, y0) = self.cur
        # число отрезков: отклонение кривой от хорды части ≤ 3/4 · max|P0 − 2P1 + P2| / n²
        dd = max(math.hypot(x0 - 2 * ax + bx, y0 - 2 * ay + by), math.hypot(ax - 2 * bx + x, ay - 2 * by + y))
        n = max(1, math.ceil(math.sqrt(0.75 * dd / self.TOL)))
        for i in range(1, n + 1):
            t = i / n
            u = 1 - t
            self.line(u ** 3 * x0 + 3 * u * u * t * ax + 3 * u * t * t * bx + t ** 3 * x,
                      u ** 3 * y0 + 3 * u * u * t * ay + 3 * u * t * t * by + t ** 3 * y)
        return self

    def circle(self, cx, cy, r, ccw=False):
        k = 0.5523 * r
        d = -1 if ccw else 1
        self.move(cx + r, cy)
        self.cubic(cx + r, cy + d * k, cx + k, cy + d * r, cx, cy + d * r)
        self.cubic(cx - k, cy + d * r, cx - r, cy + d * k, cx - r, cy)
        self.cubic(cx - r, cy - d * k, cx - k, cy - d * r, cx, cy - d * r)
        self.cubic(cx + k, cy - d * r, cx + r, cy - d * k, cx + r, cy)
        return self.close()

    def poly(self, pts):
        self.move(*pts[0])
        for p in pts[1:]:
            self.line(*p)
        return self.close()

    def close(self):
        if self.cur is not None and self.cur != self.start:
            self.line(*self.start)
        self.cur = self.start
        return self


def tile_cut(segs):
    """Отрезки (точки) → {(ty, tx): [куски в 1/256 точки от угла плитки]}. Точка на вертикали плиток
    — x ровно на ней, на горизонтали — y; другая координата округляется; кусок — плитке своей середины."""
    import math
    out = {}
    for (fx0, fy0), (fx1, fy1) in segs:
        ax, ay, bx, by = (round(v * 256) for v in (fx0, fy0, fx1, fy1))
        if ay == by:
            continue
        cr = []
        if ax != bx:
            for k in range(min(ax, bx) // 16384, max(ax, bx) // 16384 + 2):
                t = (k * 16384 - ax) / (bx - ax)
                if 0 < t < 1:
                    cr.append((t, k, None))
        for j in range(min(ay, by) // 4096, max(ay, by) // 4096 + 2):
            t = (j * 4096 - ay) / (by - ay)
            if 0 < t < 1:
                cr.append((t, None, j))
        cr.sort()
        pts = [(ax, ay)]
        i = 0
        while i < len(cr):
            t, kx, ky = cr[i]
            if i + 1 < len(cr) and cr[i + 1][0] - t < 1e-12:      # угол плиток
                kx = kx if kx is not None else cr[i + 1][1]
                ky = ky if ky is not None else cr[i + 1][2]
                i += 1
            pts.append((kx * 16384 if kx is not None else math.floor(ax + t * (bx - ax) + 0.5),
                        ky * 4096 if ky is not None else math.floor(ay + t * (by - ay) + 0.5)))
            i += 1
        pts.append((bx, by))
        for (xa, ya), (xb, yb) in zip(pts, pts[1:]):
            if ya == yb:
                continue
            tx, ty = math.floor((xa + xb) / 2 / 16384), math.floor((ya + yb) / 2 / 4096)
            out.setdefault((ty, tx), []).append((xa - tx * 16384, ya - ty * 4096, xb - tx * 16384, yb - ty * 4096))
    return out


def fill_path(path, eo=False):
    path.close()
    pieces = tile_cut(path.segs)
    for ty in sorted({k[0] for k in pieces}):
        txs = [k[1] for k in pieces if k[0] == ty]
        for tx in range(min(txs), max(txs) + 1):
            pc = pieces.get((ty, tx), [])
            assert len(pc) < 4096
            cmd.append(0x44000000 | (eo << 23) | ((tx == min(txs)) << 22) | len(pc))
            cmd.append(((ty & 0xFFFF) << 16) | (tx & 0xFFFF))
            for x0, y0, x1, y1 in pc:
                cmd.extend([(y0 << 16) | x0, (y1 << 16) | x1])


def mask(sx, sy, dx, dy, w, h):
    cmd.extend([0x41000000, xy(sx, sy), xy(dx, dy), (h << 16) | w])


def image(sx, sy, dx, dy, w, h):     # картинка 1 : 1 из источника (этап 5)
    cmd.extend([0x45000000, xy(sx, sy), xy(dx, dy), (h << 16) | w])


def font_cmd(atlas, table, count):
    cmd.extend([0x05000000 | atlas, table, count])


def text_idx(idx, pen_x, pen_y):
    cmd.extend([0x42000000 | len(idx), u32(round(pen_x * 256)), u32(round(pen_y * 256))])
    for i in range(0, len(idx), 2):
        lo = idx[i]
        hi = idx[i + 1] if i + 1 < len(idx) else 0xFFFF
        cmd.append((hi << 16) | lo)


def rgb565(r, g, b):
    return ((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3)


def rows_a8(img):                   # массив h×w байтов → строки слов (байт с меньшим x — младший)
    h, w = img.shape
    wp = (w + 3) // 4 * 4
    a = np.zeros((h, wp), np.uint8)
    a[:, :w] = img
    return [list(map(int, a[y].view('<u4'))) for y in range(h)]


def rows_8888(img):                 # массив h×w×4 (a, r, g, b; предумноженные) → строки слов ARGB8888
    p = img.astype(np.uint32)
    q = (p[:, :, 0] << 24) | (p[:, :, 1] << 16) | (p[:, :, 2] << 8) | p[:, :, 3]
    return [list(map(int, q[y])) for y in range(q.shape[0])]


def rows_565(img):                  # массив h×w×3 → строки слов RGB565 (чётная точка — младшая)
    h, w, _ = img.shape
    p = ((img[:, :, 0].astype(np.uint32) >> 3) << 11) | ((img[:, :, 1].astype(np.uint32) >> 2) << 5) \
        | (img[:, :, 2].astype(np.uint32) >> 3)
    wp = (w + 1) // 2 * 2
    q = np.zeros((h, wp), np.uint32)
    q[:, :w] = p
    return [[int(q[y, i] | (q[y, i + 1] << 16)) for i in range(0, wp, 2)] for y in range(h)]


# ---------------------------------------------------------------------------------------------
# Шрифты: знаки растрируются в один атлас A8, у каждого шрифта своя таблица знаков
# ---------------------------------------------------------------------------------------------
CHARS = [chr(c) for c in range(32, 127)] + [chr(c) for c in range(0x410, 0x450)] + \
        list("Ёё«»—–…·×°≤≥№→")


class Font:
    def __init__(self, file, size):
        self.f = ImageFont.truetype(os.path.join(FONTS, FONT_FILES.get(file, file)), size)
        self.glyphs = []            # (картинка, bx, by, продвижение 24.8)
        for ch in CHARS:
            x0, y0, x1, y1 = self.f.getbbox(ch, anchor='ls')
            adv = round(self.f.getlength(ch) * 256)
            if x1 <= x0 or y1 <= y0:
                self.glyphs.append((None, 0, 0, adv))
                continue
            im = Image.new('L', (x1 - x0, y1 - y0), 0)
            ImageDraw.Draw(im).text((-x0, -y0), ch, font=self.f, fill=255, anchor='ls')
            self.glyphs.append((np.array(im), x0, -y0, adv))
        self.table_base = 0
        self.place = []             # (ax, ay) в атласе

    def idx(self, s):
        return [CHARS.index(c) for c in s]

    def width(self, s):
        return sum(self.glyphs[i][3] for i in self.idx(s)) / 256


def pack_atlas(fonts, aw=1024):
    """Полки: знаки слева направо, новая полка — когда строка кончилась."""
    x = y = shelf = 0
    for f in fonts:
        for g in f.glyphs:
            im = g[0]
            if im is None:
                f.place.append((0, 0))
                continue
            h, w = im.shape
            if x + w > aw:
                x, y, shelf = 0, y + shelf + 1, 0
            f.place.append((x, y))
            x += w + 1
            shelf = max(shelf, h)
    ah = y + shelf + 1
    atlas = np.zeros((ah, aw), np.uint8)
    for f in fonts:
        for g, (ax, ay) in zip(f.glyphs, f.place):
            if g[0] is not None:
                h, w = g[0].shape
                atlas[ay:ay + h, ax:ax + w] = g[0]
    return atlas


def table_words(f):
    words = []
    for (im, bx, by, adv), (ax, ay) in zip(f.glyphs, f.place):
        h, w = (0, 0) if im is None else im.shape
        words += [(ay << 16) | ax, (h << 16) | w, xy(bx, by), u32(adv)]
    return words


# ---------------------------------------------------------------------------------------------
# Сцена
# ---------------------------------------------------------------------------------------------
S_FRAME, S_ATLAS, S_MASK, S_PIC, S_ICON = 0, 1, 2, 3, 4
S_TAB = 8                            # таблицы знаков: поверхности 8, 9, 10, …
FW, FH = 1280, 720


def make(outdir):
    body = Font("segoeui.ttf", 19)
    title = Font("segoeuib.ttf", 20)
    small = Font("segoeui.ttf", 12)
    big = Font("segoeuil.ttf", 34)
    fonts = [body, title, small, big]
    atlas = pack_atlas(fonts)
    ah = atlas.shape[0]

    # раскладка памяти (слова SDRAM): кадр, атлас, таблицы знаков, маски, картинка
    base = FW * FH // 2
    def take(n):
        nonlocal base
        b = base
        base = (base + n + 7) // 8 * 8
        return b

    surface(S_FRAME, 0, 0, FW // 2, FW, FH)
    atlas_base = take(256 * ah)
    surface(S_ATLAS, atlas_base, 4, 256, 1024, ah)
    for k, f in enumerate(fonts):
        f.table_base = take(4 * len(CHARS))
        surface(S_TAB + k, f.table_base, 1, 4 * len(CHARS), 4 * len(CHARS), 1)

    # маски A8: круг и кольцо со сглаженным краем (площадь по 16×16 подточкам)
    def disk(r_out, r_in, size):
        ss = 16
        c = (np.arange(size * ss) + 0.5) / ss - size / 2
        d = np.hypot(c[None, :], c[:, None])
        m = ((d <= r_out) & (d >= r_in)).astype(np.float32)
        return np.round(m.reshape(size, ss, size, ss).mean(axis=(1, 3)) * 255).astype(np.uint8)
    msk = np.zeros((104, 216), np.uint8)
    msk[:, :104] = disk(50, 0, 104)
    msk[:, 112:216] = disk(50, 36, 104)
    mask_base = take(54 * 104)
    surface(S_MASK, mask_base, 4, 54, 216, 104)

    # картинка RGB565 200×150: «плазма»
    yy, xx = np.mgrid[0:150, 0:200].astype(np.float32)
    v = np.sin(xx / 17) + np.sin(yy / 11) + np.sin((xx + yy) / 23) + np.sin(np.hypot(xx - 100, yy - 75) / 9)
    pic = np.stack([127 + 127 * np.sin(v * 1.1), 127 + 127 * np.sin(v * 1.1 + 2.1),
                    127 + 127 * np.sin(v * 1.1 + 4.2)], -1).astype(np.uint8)
    pic_base = take(100 * 150)
    surface(S_PIC, pic_base, 0, 100, 200, 150)
    # картинка ARGB8888 52×52 для IMAGE: кусок той же «плазмы» в круге с мягким краем (альфа),
    # цвета предумножены на альфу
    ia = disk(26, 0, 52).astype(np.uint32)
    ic = (pic[49:101, 74:126].astype(np.uint32) * ia[:, :, None] + 127) // 255
    icon = np.dstack([ia, ic])
    icon_base = take(52 * 52)
    surface(S_ICON, icon_base, 1, 52, 52, 52)

    # загрузка: атлас, таблицы, маски, картинка — командой UPLOAD, как это сделает ОС
    target(S_ATLAS)
    upload(0, 0, 1024, ah, rows_a8(atlas))
    for k, f in enumerate(fonts):
        target(S_TAB + k)
        upload(0, 0, 4 * len(CHARS), 1, [table_words(f)])
    target(S_MASK)
    upload(0, 0, 216, 104, rows_a8(msk))
    target(S_PIC)
    upload(0, 0, 200, 150, rows_565(pic))
    target(S_ICON)
    upload(0, 0, 52, 52, rows_8888(icon))
    mark("загрузка атласа знаков, таблиц, масок и картинки (UPLOAD)")

    cur = [None]
    def text(f, x, y, s, argb):
        if cur[0] is not f:
            font_cmd(S_ATLAS, f.table_base, len(CHARS))
            cur[0] = f
        if argb is not None:                 # None — краска уже задана (градиент)
            paint(argb)
        text_idx(f.idx(s), x, y)

    target(S_FRAME)
    blend(0)
    opacity(255)

    # фон: вертикальный переход цвета полосами FILL по 8 строк
    for i in range(FH // 8):
        t = i / (FH // 8 - 1)
        c = [round(a + (b - a) * t) for a, b in zip((22, 40, 70), (58, 40, 84))]
        fill(rgb565(*c), 0, i * 8, FW, 8)
    mark("фон: 90 полос FILL 1280×8")

    # картинки: COPY из поверхности картинки
    source(S_PIC)
    copy(0, 0, 1050, 30, 200, 150)
    copy(0, 0, 960, 395, 200, 150)
    text(small, 1050, 196, "COPY 200×150 из поверхности", 0xFFDDE6F5)
    mark("две картинки COPY 200×150")

    # маски: круг и кольцо, краска с альфой
    source(S_MASK)
    paint(0xFFFF7043)
    mask(0, 0, 770, 40, 104, 104)
    paint(0xD040C080)
    mask(112, 0, 840, 80, 104, 104)
    paint(0x9040A0FF)
    mask(0, 0, 900, 30, 104, 104)
    text(small, 770, 200, "MASK A8: круг и кольцо, краска с альфой", 0xFFDDE6F5)
    # тонкие линии с дробными краями: толщина 0,25…2 точки
    for k, hgt in enumerate((0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0)):
        paint(0xFFFFFFFF)
        rect(770 + k * 0.125, 222 + k * 9 + 0.3, 1030 + k * 0.125, 222 + k * 9 + 0.3 + hgt)
    for k in range(9):
        paint(0xFFFFD54F)
        rect(1050 + k * 21 + k * 0.125, 222, 1050 + k * 21 + k * 0.125 + 0.25 + k * 0.25, 282)
    text(small, 770, 304, "RECT: края в 1/256 точки, линии 0,25…2 точки", 0xFFDDE6F5)
    mark("маски MASK и линии RECT с дробными краями")

    # окно 1: мягкая тень (одна команда SHAPE с плавным краем), тело и заголовок со скруглёнными
    # углами, текст, кнопки-«пилюли»
    def shadow(x, y, w, h, r):
        paint(0x70000000)
        rrect(x + 4, y + 10, w, h, r + 6, soft=30, gauss=True)

    x, y, w, h = 60, 60, 650, 420
    shadow(x, y, w, h, 12)
    paint(0xFFF4F5F8)
    rrect(x, y, w, h, 12)
    gradient([(0, 0xFF3A7BEA), (1, 0xFF6A3FD0)])       # заголовок — градиент слева направо
    lin_grad(x, y, x + w, y + 40)
    rrect(x, y, w, 40, (0, 0, 12, 12))
    text(title, x + 18, y + 27, "VDAC4 · ядро ОС · 2D-ускоритель", 0xFFFFFFFF)
    lines = ["Всё на этой картинке нарисовал ускоритель в симуляторе:",
             "команды очереди → os_gpu → os_draw / os_fast → SDRAM.",
             "",
             "Заливка RGB565 — 1,75 точки за такт",
             "Копирование — 0,86 точки за такт",
             "Прямоугольник и круглые фигуры со смешиванием — 0,93",
             "Текст: кэш таблицы знаков, знаки внахлёст",
             "22 режима смешивания, предумноженная альфа",
             "Контуры TILE, градиенты, картинки IMAGE"]
    if LINES is not None:
        lines = LINES
    for i, s in enumerate(lines):
        if s:
            text(body, x + 22, y + 78 + 30 * i, s, 0xFF1E2430)
    paint(0xFFD5D9E2)
    rect(x + 20, y + h - 70, x + w - 20, y + h - 69)
    for bx, lab, col, tc in ((x + w - 250, "Отмена", 0xFFE3E6ED, 0xFF1E2430), (x + w - 130, "OK", 0xFF2F6FDE, 0xFFFFFFFF)):
        if lab == "OK":                                   # кнопка OK — градиент сверху вниз
            gradient([(0, 0xFF5A93F2), (1, 0xFF2459C4)])
            lin_grad(bx, y + h - 52, bx, y + h - 18)
        else:
            paint(col)
        rrect(bx, y + h - 52, 110, 34, 17)
        text(body, bx + 55 - body.width(lab) / 2, y + h - 29, lab, tc)
    mark("окно 1: тень SHAPE, тело и заголовок со скруглёнными углами, 10 строк текста, кнопки")

    # контуры TILE (этап 4): два крупных — в окне 1 справа, до окна 2 (оно и его тень — поверх)
    import math
    def heart(x, y, s):
        p = Path().move(x + .5 * s, y + .92 * s)
        p.cubic(x + .1 * s, y + .62 * s, x - .02 * s, y + .35 * s, x + .2 * s, y + .14 * s)
        p.cubic(x + .34 * s, y, x + .5 * s, y + .08 * s, x + .5 * s, y + .26 * s)
        p.cubic(x + .5 * s, y + .08 * s, x + .66 * s, y, x + .8 * s, y + .14 * s)
        p.cubic(x + 1.02 * s, y + .35 * s, x + .9 * s, y + .62 * s, x + .5 * s, y + .92 * s)
        return p
    def star(cx, cy, n, ro, ri, a0=-90):
        return Path().poly([(cx + (ro if k % 2 == 0 else ri) * math.cos(math.radians(a0 + 180 * k / n)),
                             cy + (ro if k % 2 == 0 else ri) * math.sin(math.radians(a0 + 180 * k / n)))
                            for k in range(2 * n)])
    def gear(cx, cy, ro, ri, teeth, hole):
        pts = []
        for k in range(teeth * 4):
            a = 2 * math.pi * (k + 0.5 * (k % 2)) / (teeth * 4)
            r = ro if (k % 4) in (1, 2) else ri
            pts.append((cx + r * math.cos(a), cy + r * math.sin(a)))
        return Path().poly(pts).circle(cx, cy, hole, ccw=True)
    paint(0xFFE53950)
    fill_path(heart(592, 108, 104))
    paint(0xFF607D8B)
    fill_path(gear(644, 262, 50, 39, 12, 16))
    mark("контуры TILE: сердце и шестерня в окне 1")

    # окно 2: полупрозрачное поверх окна 1 и картинки
    x, y, w, h = 520, 320, 520, 215
    shadow(x, y, w, h, 14)
    paint(0xC0101820)
    rrect(x, y, w, h, 14)
    paint(0x50FFFFFF)
    rrect(x + 0.5, y + 0.5, w - 1, h - 1, 13.5, stroke=1)
    text(title, x + 18, y + 34, "Полупрозрачное окно", 0xFFFFFFFF)
    for i, s in enumerate(["Альфа 75 %, режим SRC_OVER: видно окно 1",
                           "и картинку под ним. Тень — одна команда",
                           "SHAPE с плавным краем шириной 30 точек."]):
        text(body, x + 20, y + 78 + 30 * i, s, 0xFFE8ECF4)
    mark("окно 2: полупрозрачное, с тенью, рамкой и текстом")

    # круглые фигуры: круг, кольцо, шкала-дуга со стрелкой, сектор, рамка, отрезки
    cy = 528
    paint(0xFFFF7043)
    ring(86, cy, 24)
    paint(0xFF26C6DA)
    ring(146, cy, 24, 15)
    paint(0x40FFFFFF)
    ring(210, cy, 26, 20, -225, 45)
    paint(0xFFFFD54F)
    ring(210, cy, 26, 20, -225, -10)
    paint(0xFFFFFFFF)
    capsule(210, cy, 226, cy - 14, 2)
    ring(210, cy, 4)
    paint(0xFF66BB6A)
    ring(272, cy, 24, 0, -60, 240)
    paint(0xFFE3E6ED)
    rrect(310, cy - 22, 74, 44, (4, 14, 14, 4), stroke=2)
    paint(0xFFAB47BC)
    for k in range(5):                       # толщина 1…5 точек; концы через один круглые и плоские
        capsule(404 + k * 20, cy + 20, 420 + k * 20, cy - 20, 0.5 + 0.5 * k, rnd=k % 2 == 0)
    mark("круглые фигуры SHAPE: круг, кольцо, дуга, сектор, рамка, отрезки")

    # контуры TILE: значки в полосе над окном 1 (крупные — в окне 1, выше)
    icons_y = 6
    x0 = 24
    paint(0xFFF0506E)
    fill_path(heart(x0, icons_y, 44))
    paint(0xFFFFD54F)
    fill_path(star(x0 + 78, icons_y + 23, 5, 23, 9.5))
    paint(0xFFFF8A3D)
    fill_path(Path().poly([(x0 + 132 + 22 * math.cos(math.radians(-90 + 144 * k)),
                            icons_y + 24 + 22 * math.sin(math.radians(-90 + 144 * k))) for k in range(5)]), eo=True)
    paint(0xFF66BB6A)
    fill_path(Path().poly([(x0 + 166, icons_y + 15), (x0 + 188, icons_y + 15), (x0 + 188, icons_y + 3),
                           (x0 + 212, icons_y + 22), (x0 + 188, icons_y + 41), (x0 + 188, icons_y + 29),
                           (x0 + 166, icons_y + 29)]))
    paint(0xFF42A5F5)
    p = Path().move(x0 + 228, icons_y + 8).quad(x0 + 228, icons_y + 2, x0 + 234, icons_y + 5)
    p.line(x0 + 262, icons_y + 19).quad(x0 + 268, icons_y + 22, x0 + 262, icons_y + 25)
    p.line(x0 + 234, icons_y + 39).quad(x0 + 228, icons_y + 42, x0 + 228, icons_y + 36)
    fill_path(p)
    paint(0xFF26C6DA)
    fill_path(Path().circle(x0 + 300, icons_y + 22, 21).circle(x0 + 300, icons_y + 22, 12, ccw=True))
    paint(0xC0AB47BC)
    p = Path().move(x0 + 330, icons_y + 44).line(x0 + 330, icons_y + 26)
    for k in range(4):                       # волна из четырёх кубических кривых
        xa, yc = x0 + 330 + 12 * k, icons_y + (10 if k % 2 == 0 else 38)
        p.cubic(xa + 4, yc, xa + 8, yc, xa + 12, icons_y + 26)
    p.line(x0 + 378, icons_y + 44)
    fill_path(p)
    paint(0xFFE3E6ED)
    fill_path(gear(x0 + 410, icons_y + 22, 22, 16, 9, 7))
    paint(0xFFFFEE58)
    fill_path(Path().poly([(x0 + 452, icons_y + 1), (x0 + 440, icons_y + 26), (x0 + 451, icons_y + 26),
                           (x0 + 444, icons_y + 45), (x0 + 464, icons_y + 16), (x0 + 453, icons_y + 16),
                           (x0 + 460, icons_y + 1)]))
    paint(0xFF8BC34A)
    p = Path().move(x0 + 490, icons_y + 44).cubic(x0 + 470, icons_y + 30, x0 + 474, icons_y + 6, x0 + 510, icons_y + 2)
    p.cubic(x0 + 514, icons_y + 30, x0 + 506, icons_y + 42, x0 + 490, icons_y + 44)
    fill_path(p)
    paint(0xFFFFFFFF)
    p = Path().move(x0 + 530, icons_y + 4).line(x0 + 586, icons_y + 4).quad(x0 + 592, icons_y + 4, x0 + 592, icons_y + 10)
    p.line(x0 + 592, icons_y + 28).quad(x0 + 592, icons_y + 34, x0 + 586, icons_y + 34).line(x0 + 552, icons_y + 34)
    p.line(x0 + 540, icons_y + 45).line(x0 + 542, icons_y + 34).line(x0 + 530, icons_y + 34)
    p.quad(x0 + 524, icons_y + 34, x0 + 524, icons_y + 28).line(x0 + 524, icons_y + 10)
    p.quad(x0 + 524, icons_y + 4, x0 + 530, icons_y + 4)
    fill_path(p)
    def star73(cx):                          # звезда {7/3}: контур пересекает сам себя
        return Path().poly([(cx + 23 * math.cos(math.radians(-90 + 360 * 3 * k / 7)),
                             icons_y + 23 + 23 * math.sin(math.radians(-90 + 360 * 3 * k / 7))) for k in range(7)])
    paint(0xFF5C6BC0)
    fill_path(star73(x0 + 630))              # nonzero: середина залита
    paint(0xFFEF6C00)
    fill_path(star73(x0 + 690), eo=True)     # even-odd: середина пустая
    text(small, 760, 18, "TILE: контуры, nonzero и even-odd", 0xFFDDE6F5)
    mark("контуры TILE: 13 значков (Безье → отрезки → плитки 64×16)")

    # градиенты (этап 5): «солнце» — радиальный с прозрачным краем, эллипс с повтором, полоса
    # прогресса — линейный с зеркалом, звезда-контур — радиальный
    gradient([(0, 0xFFFFF4C0), (0.45, 0xFFFFB03A), (0.8, 0x80FF6A20), (1, 0x00FF4000)])
    rad_grad(1100, 334, 40)
    ring(1100, 334, 40)
    gradient([(0, 0xFF26C6DA), (0.5, 0xFF7E57C2), (1, 0xFF26C6DA)])
    rad_grad(1205, 334, 36, 18, ang=30, rep=1)
    ring(1205, 334, 40)
    gradient([(0, 0xFF66BB6A), (1, 0xFFFFEE58)])
    lin_grad(1066, 0, 1150, 0, rep=2)
    rrect(1066, 378, 196, 12, 6)
    mark("градиенты PAINT_GRAD: круг, эллипс с повтором, полоса")

    # картинка 1 : 1 (IMAGE): ARGB8888 с альфой — непрозрачно и с общей прозрачностью 50 %
    blend(0)
    source(S_ICON)
    image(0, 0, 1168, 402, 52, 52)
    opacity(128)
    image(0, 0, 1222, 402, 52, 52)
    opacity(255)
    text(small, 1166, 474, "IMAGE ARGB8888:", 0xFFDDE6F5)
    text(small, 1166, 490, "альфа и 50 %", 0xFFDDE6F5)
    mark("картинки IMAGE ARGB8888 52×52: с альфой и с прозрачностью 50 %")

    # крупный текст — градиентом по строке (знаки текста — те же маски, краска у каждой точки своя)
    gradient([(0, 0xFFFFFFFF), (0.35, 0xFF80D8FF), (0.7, 0xFFFFC1E3), (1, 0xFFFFFFFF)])
    lin_grad(40, 0, 900, 0)
    text(big, 40, 590, "Съешь же ещё этих мягких французских булок", None)
    mark("крупный текст Segoe UI Light 34 — градиентом")

    # 22 режима смешивания: подложка — оранжевая и синяя половины, сверху — бирюзовый квадрат с альфой
    modes = [(0, "OVER"), (1, "SRC"), (2, "DST"), (3, "DOVR"), (4, "SIN"), (5, "DIN"), (6, "SOUT"),
             (7, "DOUT"), (8, "SATP"), (9, "DATP"), (10, "XOR"), (11, "CLR"), (12, "PLUS"),
             (13, "MOD"), (16, "MUL"), (17, "SCR"), (18, "OVL"), (19, "DARK"), (20, "LITE"),
             (21, "DIFF"), (22, "EXCL"), (23, "HARD")]
    for i, (m, lab) in enumerate(modes):
        sx = 14 + i * 57
        sy = 610
        blend(0)
        paint(0xFFF08A24)
        rect(sx, sy, sx + 25, sy + 50)
        paint(0xFF2A6FDB)
        rect(sx + 25, sy, sx + 50, sy + 50)
        blend(m)
        paint(0xB000C8A0)
        rect(sx + 9, sy + 9, sx + 41, sy + 41)
        blend(0)
        text(small, sx + 25 - small.width(lab) / 2, sy + 66, lab, 0xFFDDE6F5)
    mark("22 режима смешивания")

    os.makedirs(outdir, exist_ok=True)
    with open(os.path.join(outdir, "demo_cmd.hex"), "w") as fo:
        fo.write("\n".join("%08x" % w for w in cmd) + "\n")
    with open(os.path.join(outdir, "demo_parts.txt"), "w", encoding="utf-8") as fo:
        fo.write("\n".join(marks) + "\n")
    print("n=%d dump=%d" % (len(cmd), FW * FH // 2))
    return fonts, base                   # шрифты и первое свободное слово SDRAM — для демы


def png(outdir):
    words = np.array([int(l, 16) for l in open(os.path.join(outdir, "demo_mem.hex")) if l.strip()
                      and not l.startswith("//")], np.uint32)
    p = words.view('<u2')[:FW * FH].reshape(FH, FW).astype(np.uint32)
    r, g, b = (p >> 11) & 31, (p >> 5) & 63, p & 31
    rgb = np.stack([(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)], -1).astype(np.uint8)
    img = Image.fromarray(rgb)
    img.save(os.path.join(outdir, "demo_frame.png"))
    # увеличенные куски (×4, без сглаживания): текст, тонкие линии, край тени, режимы
    parts = [(78, 118, 380, 70), (765, 218, 300, 72), (500, 300, 200, 60), (60, 498, 440, 60), (10, 605, 300, 80),
             (20, 2, 430, 52), (586, 106, 120, 120)]
    z = 4
    out = Image.new('RGB', (max(w for _, _, w, _ in parts) * z, sum(h * z + 8 for *_, h in parts)), (40, 40, 40))
    yo = 0
    for x, y, w, h in parts:
        out.paste(img.crop((x, y, x + w, y + h)).resize((w * z, h * z), Image.NEAREST), (0, yo))
        yo += h * z + 8
    out.save(os.path.join(outdir, "demo_zoom.png"))
    names = open(os.path.join(outdir, "demo_parts.txt"), encoding="utf-8").read().splitlines()
    prev = 0
    for l in open(os.path.join(outdir, "demo_marks.txt")):
        a, c = l.split()
        c = int(c)
        if a == "end":
            print("всего: %d тактов, %.2f мс" % (c, c / 60750))
        else:
            print("%-70s %9d тактов  %6.2f мс" % (names[int(a) - 1], c - prev, (c - prev) / 60750))
            prev = c


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")       # консоль Windows — не UTF-8
    {"make": make, "png": png}[sys.argv[1]](sys.argv[2])
