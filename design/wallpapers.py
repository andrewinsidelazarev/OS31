"""Три пары обоев OS31. Из папки design запустить python -I -B -X utf8 wallpapers.py."""
import math
import os
from pathlib import Path
import random
import sys

ROOT = Path(__file__).resolve().parent
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT))
os.environ["TMP"] = os.environ["TEMP"] = os.environ["TMPDIR"] = r"E:\zx\cache\tmp\codex_wall"

import numpy as np
from PIL import Image, ImageDraw, ImageFilter
from weather import Desk, DAY, MOON, OUT, icons, width

W, H = 1280, 720
X = np.arange(W, dtype=np.float32)[None, :] + .5
Y = np.arange(H, dtype=np.float32)[:, None] + .5
WALLS = ROOT / "wallpapers"


def rgb(value):
    """Три канала с запасом точности до самой записи PNG."""
    if isinstance(value, int):
        value = icons.rgb(value, False)
    return np.asarray(value, np.float32)


def ramp(a, b, x):
    t = np.clip((x-a)/(b-a), 0, 1)
    return t*t*(3-2*t)


def mix(a, b, amount):
    a, b = rgb(a), rgb(b)
    return a + (b-a)*np.asarray(amount, np.float32)[..., None]


def blend(canvas, color, amount):
    canvas += (rgb(color)-canvas)*np.asarray(amount, np.float32)[..., None]


def gradient(position, *stops):
    offsets, values = zip(*stops)
    return np.stack([np.interp(position, offsets, c).astype(np.float32)
                     for c in np.array(list(map(rgb, values))).T], axis=-1)


def halo(x, y, w, h):
    return np.exp(-((X-x)/w)**2-((Y-y)/h)**2)


def curve(start, *segments, n=100):
    """Кубические кривые с общей точкой у соседних отрезков."""
    t = np.linspace(0, 1, n+1)[1:, None]
    pts = [np.array(start)]
    for x1, y1, x2, y2, x3, y3 in segments:
        pts.extend(pts[-1]*(1-t)**3 + (x1, y1)*(3*t*(1-t)**2)
                   + (x2, y2)*(3*t*t*(1-t)) + (x3, y3)*t**3)
    return np.array(pts)


class Pen:
    """Совмещаем тонкие штрихи на увеличенном прозрачном слое."""
    def __init__(self, size=(W, H), scale=3):
        self.k = scale
        self.pic = Image.new("RGBA", tuple(v*scale for v in size))
        self.draw = ImageDraw.Draw(self.pic)

    def xy(self, pts):
        return [tuple(p) for p in np.rint(np.asarray(pts)*self.k).astype(int).tolist()]

    def ink(self, c, alpha):
        return (*np.rint(rgb(c)).astype(int), round(255*alpha))

    def line(self, pts, c, w=1, a=1):
        self.draw.line(self.xy(pts), self.ink(c, a), max(1, round(w*self.k)), joint="curve")

    def poly(self, pts, c, a=1):
        self.draw.polygon(self.xy(pts), self.ink(c, a))

    def dot(self, x, y, r, c, a=1, w=0):
        self.draw.ellipse(self.xy([(x-r, y-r), (x+r, y+r)]),
                          **self.style(c, a, w))

    def box(self, x, y, dx, dy, r, c, a=1, w=0):
        self.draw.rounded_rectangle(self.xy([(x, y), (x+dx, y+dy)]),
                                    round(r*self.k), **self.style(c, a, w))

    def style(self, c, a, w):
        if w:
            return dict(outline=self.ink(c, a), width=max(1, round(w*self.k)))
        return dict(fill=self.ink(c, a))

    def paint(self, canvas, blur=0, strength=1):
        pic = self.pic.resize((canvas.shape[1], canvas.shape[0]), Image.Resampling.LANCZOS)
        if blur:
            pic = pic.convert("RGBa").filter(ImageFilter.GaussianBlur(blur)).convert("RGBA")
        data = np.asarray(pic)
        blend(canvas, data[:, :, :3], data[:, :, 3]*(strength/255))


class Palette:
    def __init__(self, light):
        self.light = light
        for key in ("bg", "accent", "red", "yellow", "green", "blue", "pink", "ink", "shadow"):
            setattr(self, key, rgb(icons.rgb(key, light)))
        self.spectrum = [mix(c, v, .65) for c, v in zip(
            (self.red, self.yellow, self.green, self.blue),
            self((0xFF414D, 0xFFE030, 0x18F8A9, 0x16CDFF),
                 (0xFF3947, 0xFFBC00, 0x00BD78, 0x00AAED)))]

    def __call__(self, night, day):
        return day if self.light else night


def finish(canvas):
    # Небольшое общее зерно у трёх каналов размыкает контуры соседних
    # оттенков. Порядок точек для RGB565 накладывает уже сама ОС.
    rng = np.random.default_rng(31)
    grain = rng.standard_normal((H, W), dtype=np.float32)
    grain -= (np.roll(grain, 1, 0)+np.roll(grain, 1, 1))*.25
    return Image.fromarray(np.rint(canvas + grain[..., None]*.70).clip(0, 255).astype("uint8"))


def wave(p):
    """Поток. Четыре ленты выворачиваются на свет и расходятся по контактам."""
    rng = random.Random(331)
    canvas = mix(p.bg, p(0x282054, 0xBBCBFC), halo(685, 369, 465, 340))
    for x, y, dx, dy, c, weight in (
            (446, 285, 208, 155, p(0x7C325F, 0xFFBBBD), .52),
            (400, 460, 200, 125, p(0x123F53, 0x99EADC), .75),
            (790, 442, 280, 172, p(0x1C4892, 0x6CBEEF), .74),
            (576, 150, 282, 176, p(0x452469, 0xFCF4FF), .49),
            (700, 566, 260, 100, p(0x43277C, 0xEFBFEA), .52)):
        blend(canvas, c, weight*halo(x, y, dx, dy))

    # Края лент идут по разным кривым. В середине одна кромка
    # обгоняет другую, на обороте порядок цветов меняется.
    def profile(t, x):
        path = curve((0, 702+140*t),
                     (234, 505+140*t, 323, 433+142*t, 426, 330+124*t),
                     (520, 236+106*t, 562-100*t, 103+217*t, 682-34*t, 326-43*t),
                     (800-66*t, 545-308*t, 807+30*t, 589-221*t, 925, 424-112*t),
                     (949, 390-101*t, 961, 354-85*t, 993, 354-85*t),
                     (1150, 354-85*t, 1240, 354-85*t, 1280, 354-85*t))
        # При 90 % группа звука и сети доходит до Y=224.
        # Плавно опускаем всю гребёнку, сохраняя интервалы дорожек.
        return np.interp(x, *path.T).astype(np.float32) + 38*ramp(828, 993, x)

    # Отражённый свет за складкой.
    for i, t in enumerate((-.20, .04, .39, .87, 1.22)):
        d = Y-profile(t, X)
        a = np.exp(-(d/55)**2)*ramp(178, 536, X)*ramp(1100, 820, X)
        blend(canvas, (p.pink, p.red, p.yellow, p.green, p.blue)[i], a*.25)

    # До сгиба координаты общие для целой клетки 8 на 8.
    u, v = X//8*8+4, Y//8*8+4
    cells = ramp(487, 412, X)
    x, y = X+(u-X)*cells, Y+(v-Y)*cells
    noise = rng_field(401)
    for i, color in enumerate(p.spectrum):
        a, b = profile(i/4, x), profile((i+1)/4, x)
        d = (y-a)/(b-a+.00001)
        sep = np.minimum(abs(a-b)*.018, 1.1)
        mask = np.clip(np.minimum(y-np.minimum(a, b), np.maximum(a, b)-y)+.5-sep, 0, 1)
        mask *= ramp(972, 876, x)
        mask *= np.where(noise < ramp(231, 414, u), 1, .04)
        mask *= ramp(176, 340, u) * (1-(1-noise)*.38*ramp(470, 340, x))
        light = p(0xFFF9F2, 0xFFFEF9)
        shadow = p(0x190F41, 0x28186A)
        mid = mix(color, light, (.19+.10*i)*halo(590-i*23, 290, 63, 180))
        mid = mix(mid, shadow, (.72-.1*i)*halo(710, 365, 73, 147))
        mid = mix(mid, light, .31*halo(833, 434, 61, 130))
        mid = mix(mid, shadow, .38*ramp(.28, 1, d))
        mid = mix(mid, light, .5*np.exp(-abs(d)*14))
        blend(canvas, mid, mask)
        # Светящиеся нити в шёлке. Толщину считаем по вертикали.
        threads = np.zeros_like(y)
        for k in range(14):
            z = profile((i+(k+.5)/14)/4, X)
            threads = np.maximum(threads, np.clip(1-abs(Y-z), 0, 1)*rng.uniform(.09, .43))
        blend(canvas, light, threads*ramp(391, 550, X)*ramp(969, 846, X))
    # Разрозненные точки слева принадлежат той же сетке, что и сама лента.
    for _ in range(202):
        i = rng.randrange(4)
        col = rng.randrange(26, 59)
        row = round((330+31*i+426-8*col+rng.gauss(0, 55))/8)
        if not 22 < row < 78 or (426-col*8+328 < row*8 < 426-col*8+452 and col > 41):
            continue
        r = 8 if rng.random() < .61 else 4
        blend(canvas[row*8:row*8+r, col*8:col*8+r], p.spectrum[i],
              rng.uniform(.14, .92)*ramp(194, 350, col*8))
    # Контактные площадки, ветвления и тонкие внешние контуры.
    pen = Pen()
    for i, color in enumerate(p.spectrum):
        for j in range(4):
            t = (i+(j+.5)/4)/4
            x0 = 810 + rng.randint(-12, 12)
            x1 = 993
            xs = np.arange(x0, x1+1)
            ys = profile(t, xs)
            pts = list(zip(xs, ys))
            y0 = ys[-1]
            distance = max(i*4+j-8, 7-i*4-j)
            x2 = 1001+3*(7-distance)
            dy = (1 if i < 2 else -1)*(0, 0, 6, 12, 12, 20, 33, 38)[distance]
            x3 = x2+abs(dy)+rng.randint(15, 50)
            pts.extend([(x2, y0), (x2+abs(dy), y0+dy), (x3, y0+dy)])
            c = mix(color, p(0xFFFFFF, 0x25439F), .18)
            pen.line(pts, c, 1.7 if j == 1 else 1.15, .55 if j%2 else .82)
            pen.dot(x3, y0+dy, 3.2 if j == 1 else 2.4, c, .86, 1 if j == 1 else 0)
    for i, color in enumerate((p.pink, p.accent, p.blue)):
        for j in range(3):
            xs = np.arange(394+j*33, 936-j*20)
            t = (-.11-.08*j, 1.11+.10*j, 1.27+.11*j)[i]
            ys = profile(t, xs)+np.sin((xs-394)*.013)*10
            pen.line(list(zip(xs, ys)), color, .8, .26-.05*j)
    pen.paint(canvas, 4, .44)
    pen.paint(canvas)
    return finish(canvas)


def rng_field(seed):
    return np.random.default_rng(seed).random((H//8, W//8), dtype=np.float32).repeat(8, 0).repeat(8, 1)


def ether(p):
    """Эфир. От далёких хребтов к лесу на берегу."""
    rng = random.Random(804)
    sun, cy, radius, sea = 747, 294, 72, 419
    horizon = p(0xFFA180, 0xFFDB94)
    sky = gradient(Y, (0, p.bg), (150, p(0x252562, 0x91C9F0)),
                   (264, p(0x574595, 0xF5D5DA)), (340, p(0xDD7594, 0xFFA980)),
                   (sea, horizon))
    canvas = np.broadcast_to(sky, (H, W, 3)).copy()
    blend(canvas, p(0x6546A4, 0x78BAFF), halo(461, 182, 328, 200)*.36)
    blend(canvas, p(0xFF9A90, 0xFFC957), halo(sun, cy+30, 200, 118)*.84)
    blend(canvas, p(0xFFFFCE, 0xFFF9B2), halo(sun, cy+24, 97, 109)*.85)

    stars = Pen(scale=2)
    for _ in range(255):
        x, y = rng.randrange(160, 1112), rng.randrange(57, 300)
        k = rng.random()
        if not p.light:
            # Убираем звёзды под датой даже для длинной строки при 90 %.
            a = (.28+.69*k)*ramp(320, 125, y)*ramp(936, 855, x)
            stars.box(x, y, 1+k, 1+k, 0, p.ink, a)
            if k > .965:
                stars.line([(x-2, y+1), (x+4, y+1)], p.ink, 1, a*.68)
                stars.line([(x+1, y-3), (x+1, y+5)], p.ink, 1, a*.78)
    if p.light:
        for x, y, w in ((802, 184, 9), (835, 167, 13), (862, 186, 7), (883, 174, 5)):
            stars.poly([(x-w, y-2), (x-w*.44, y-2), (x, y+.6), (x+w*.44, y-3),
                        (x+w, y-4), (x+w*.5, y-.8), (x, y+3)], 0x464074, .74)
    else:
        for x, y in ((818, 171), (769, 174)):
            stars.poly([(x, y), (x+65, y-37), (x+1, y+1.6)], 0xC0CFFF, .56)
            stars.dot(x, y, 1, 0xFFFFFF)
    stars.paint(canvas)
    # Облака из горизонтальных мазков, кратных двум точкам.
    for cx, y, length, depth in ((542, 176, 83, 4), (326, 202, 105, 5), (280, 233, 152, 6),
                                 (967, 202, 160, 6), (869, 245, 104, 8), (580, 281, 115, 3),
                                 (679, 321, 110, 4), (806, 338, 123, 3)):
        for j in range(depth):
            left = cx + j*7 - rng.randint(8, length)*((depth-j)/depth)**.55
            right = cx + j*7 + rng.randint(4, length)*((depth-j)/depth)**.55
            x0, x1, v = int(left)//2*2, int(right)//2*2, y-j*4
            c = p(0xFFA5AC, 0xFFFDF2) if j < 2 else p(0xDC80BC, 0xFFF4ED)
            blend(canvas[v:v+4, x0:x1], c, (.43 if p.light else .24)*(1-j/depth))
            blend(canvas[v:v+2, x0-42:x0-6], c, .30 if p.light else .14)

    # Светило и разрывы строк в его нижней части.
    disk = np.clip(radius+.5-np.hypot(X-sun, Y-cy), 0, 1)
    for i, start in enumerate((302, 316, 328, 338, 347, 355)):
        disk[start:start+i+1] = 0
    suncolor = gradient(Y, (cy-radius, p(0xFFFBE4, 0xFFFCDF)),
                        (cy+23, p(0xFFDBA1, 0xFFED86)), (cy+radius, p(0xFF8F80, 0xFF9A38)))
    blend(canvas, suncolor, disk)

    # Несколько хребтов. Ближние силуэты строятся ступеньками, у дальних
    # остаются сколы скал и подсвеченные солнцем грани.
    def ridge(points, top, base, bottom, rough=1, trees=0, step=2, seed=0):
        local = random.Random(120+seed)
        xx = np.arange(0, W, step)
        edge = np.interp(xx, *zip(*points))
        for scale, amount in ((38, 6), (14, 3.8), (5, 1.8)):
            nodes = np.arange(0, W+scale, scale)
            edge += np.interp(xx, nodes, [local.uniform(-1, 1) for _ in nodes])*amount*rough
        edge = (np.round(edge/step)*step).repeat(step)[:W]
        ground = edge.copy()
        if trees:
            for x in range(5, W-5, max(2, step)):
                if local.random() > .70:
                    continue
                h = local.uniform(.16, 1)*trees*(.8+.28*math.sin(x/22))
                if 388 < x < 484 and seed == 5:
                    h *= .14
                pine(edge, x, int(ground[x])+step, h, step, local)
        strength = ramp(min(t[1] for t in points), bottom, Y)
        color = mix(top, base, strength)
        blend(canvas, color, (Y >= edge) & (Y < bottom))
        if trees >= 50:
            forest = Image.new("L", (W//2, H//2))
            draw = ImageDraw.Draw(forest)
            # У ближних елей отдельные ветви и просветы видны на фоне воды.
            for x in range(245, 1090, 15):
                y = int(ground[x])+8
                if y > bottom or (seed == 7 and 537 < x < 925):
                    continue
                h = round(local.uniform(.64, 1.52)*trees)
                draw.line([(x//2, (y-h)//2), (x//2, y//2)], 255, 1)
                for j in range(9):
                    tip = y-int(h*(1-.1*j))
                    span = round(h*(.034+.016*j))
                    for side in (-1, 1):
                        dx = side*round(span*local.uniform(.64, 1.15))
                        draw.polygon([(x//2, tip//2), ((x+dx)//2, (tip+int(h*.216))//2),
                                      (x//2, (tip+int(h*.134))//2)], 255)
            mask = np.asarray(forest.resize((W, H), Image.Resampling.NEAREST))
            blend(canvas, color, (mask > 0) & (Y < bottom))

    def pine(edge, x, y, h, step, local):
        for j in range(7):
            level = (j/7)**.88
            tip = y-h*(1-level)
            size = max(1, round(h*(.042+.16*level)*local.uniform(.72, 1.15)))
            left, right = max(0, x-size), min(W, x+size+1)
            dis = np.abs(np.arange(left, right)-x)/size
            spikes = np.round((tip+dis*h*.21)/step)*step
            if h > 32:
                # Прорези между лапами ели.
                spikes += np.repeat([local.choice((-1, 0, 0, 1)) for _ in range(size+1)], 2)[:len(dis)]*2
            edge[left:right] = np.minimum(edge[left:right], spikes)

    ridge([(0, 213), (189, 202), (308, 263), (369, 242), (491, 314),
           (538, 292), (556, 304), (585, 283), (631, 321), (714, 361),
           (765, 342), (805, 350), (860, 288), (882, 307), (928, 260),
           (970, 286), (1083, 227), (1280, 247)],
          p(0x935E97, 0xCC7890), p(0xFF9B93, 0xFFC795), sea, 1, seed=1)
    ridge([(0, 269), (228, 218), (320, 306), (343, 292), (459, 333),
           (556, 315), (653, 370), (716, 381), (784, 366), (873, 335),
           (984, 242), (1015, 268), (1060, 244), (1175, 301), (1280, 293)],
          p(0x4D4281, 0x7867A2), p(0xCB739A, 0xEE9790), sea, 1.2, seed=2)
    ridge([(0, 255), (215, 285), (340, 313), (451, 349), (555, 355),
           (643, 389), (756, 405), (885, 355), (937, 339), (1050, 281), (1280, 273)],
          p(0x342E69, 0x655A99), p(0x805598, 0xBF809F), sea, .78, 4, seed=3)
    ridge([(0, 233), (247, 308), (352, 289), (454, 357), (528, 370),
           (596, 377), (710, 422), (777, 420), (862, 398), (925, 364),
           (1037, 355), (1113, 291), (1280, 309)],
          p(0x211F4C, 0x434C8A), p(0x50418C, 0x826DAB), sea, .76, 11, seed=4)
    blend(canvas, horizon, halo(sun, 386, 122, 57)*.34)
    # Отражение гряд с небольшим ветром и дорожкой света.
    water = gradient(Y, (sea, p(0xC775AD, 0xFFA48A)), (460, p(0x513E94, 0xA687C8)),
                     (542, p(0x182F64, 0x489CCD)), (710, p.bg))
    surface = canvas[sea:]
    depth = Y[sea:]-sea
    flip = np.maximum(0, (sea-1-depth*.84).astype(int))
    ix = np.clip(X + np.array([rng.gauss(0, 4) for _ in range(H-sea)])[:, None], 0, W-1)
    surface[:] = mix(water[sea:], canvas[flip, ix.astype(int)], .48*ramp(158, 0, depth))
    blend(canvas, p(0xFFAC87, 0xFFDF84), halo(sun, sea+5, 104, 65)*.80*(Y > sea))
    for n in range(810):
        y = int(sea+rng.random()**1.6*280)
        k = (y-sea)/280
        x = int(rng.gauss(sun, 35+68*k)) if n%4 == 0 else rng.randrange(125, 1160)
        size = int((.26+k)*rng.uniform(12, 88))
        a = rng.uniform(.14, .67)
        if abs(x-sun) < rng.uniform(10, 87)*(1-.55*k):
            col = p(0xFFE0A7, 0xFFF7BB) if rng.random() > .34 else horizon
            a = rng.uniform(.38, 1)
        else:
            col = rng.choice((p.blue, p.accent, p(0x201B4D, 0xD5F9FF), p.pink))
        blend(canvas[y:y+1+int(3*k), max(0, x-size//2):x+size//2], col, a*(1-k))

    # Плечо с передатчиком и лес на другом берегу.
    cliff = p(0x171C43, 0x41497D)
    ridge([(0, 230), (217, 267), (319, 304), (392, 331), (462, 331),
           (503, 361), (519, 393), (589, 429), (638, 438), (648, 460),
           (857, 468), (883, 438), (983, 388), (1043, 377), (1136, 319), (1280, 307)],
          cliff, p(0x292458, 0x6570AC), 442, .45, 28, 4, 5)
    station(canvas, p, cliff)
    ridge([(0, 278), (255, 350), (334, 361), (414, 413), (490, 449), (554, 473),
           (590, 488), (665, 565), (821, 530), (963, 451), (1060, 411), (1280, 356)],
          p(0x12162D, 0x343970), p(0x141A38, 0x435497), 488, .92, 50, 4, 6)
    # По воде расходятся блики с изломами и пятачками проводников.
    glints = Pen()
    for i in range(4):
        x = 644-i*11
        y = 465+i*17
        q = 751+i*7
        col = mix(p.spectrum[i], p(0xFFE3CD, 0xFFFFF8), p(.29, .12))
        glints.line([(x, y+18), (682-i*9, y+18), (700-i*9, y), (q, y)], col, 2, .92)
        glints.dot(x, y+29, 3, col)
        end = 834+i*21
        glints.line([(q+11, y), (786+i*8, y), (804+i*8, y+18),
                     (end, y+18)], col, 1.6, .86)
        glints.dot(end, y+18, 2.4, col)
    glints.paint(canvas, 4, .45)
    glints.paint(canvas)
    ridge([(0, 363), (250, 461), (399, 493), (526, 567), (565, 585),
           (627, 633), (754, 710), (913, 590), (1108, 491), (1280, 387)],
          p(0x0B1020, 0x353B71), p(0x10121B, 0x9EAEDE), 727, .82, 68, 4, 7)
    # Дымка у краёв скрывает силуэт леса под подписями.
    quiet = ramp(509, 18, np.minimum(X, W-X))
    fog = gradient(Y, (0, p.bg), (192, p(0x192144, 0xB6DCFF)),
                   (344, p(0x1C1D31, 0xEBDEFA)), (528, p(0x10121F, 0xA8BFED)),
                   (720, p.bg))
    blend(canvas, fog, quiet*p(.83, .77))
    blend(canvas, p.bg, ramp(566, 746, Y)*.61)
    return finish(canvas)


def station(canvas, p, cliff):
    """Мачта на мысу. Обе стороны волны расходятся из одного огня."""
    x, y = 444, 226
    metal = p(0x151533, 0x38376A)
    glow = p(0xFFB788, 0xFFD254)
    pen = Pen()
    for i, radius in enumerate((28, 51, 79, 113, 154)):
        for side in (-1, 1):
            t = np.linspace(-.9, .74, 90)
            arc = np.stack((x+side*radius*np.cos(t), y+radius*np.sin(t)), axis=1)
            pen.line(arc, p(0xFFF0DB, 0xFFFFFF), 1.65-i*.14, .77-i*.15)
    # Раскосы, площадка, два яруса антенн.
    pen.line([(x-11, 330), (x, y+5), (x+11, 330)], metal, 2.8)
    for j in range(6):
        a = 252+j*13
        r = (a-y)*.105
        pen.line([(x-r, a), (x+r+1, a+13)], metal, 1.45)
        pen.line([(x+r, a), (x-r-1, a+13)], metal, 1.45)
    pen.line([(x, y), (x, y+30)], metal, 2)
    for a, r in ((247, 6), (260, 8), (284, 9)):
        pen.box(x-r, a, r*2, 3, 0, metal)
    pen.line([(x-6, 247), (x-6, 237)], metal, 1.5)
    pen.line([(x+7, 261), (x+7, 249)], metal, 2)
    pen.box(386, 330, 88, 8, 0, cliff)
    pen.box(399, 315, 31, 16, 0, metal)
    pen.box(395, 312, 38, 4, 0, metal)
    pen.box(407, 306, 12, 6, 0, metal)
    pen.box(456, 322, 11, 9, 0, metal)
    for a in range(403, 430, 7):
        pen.box(a, 319, 4, 4, 0, glow)
    pen.line([(417, 306), (417, 296)], metal, 1.4)
    pen.paint(canvas)
    blend(canvas, p(0xFF8482, 0xFFAD8C), .63*halo(x, y, 13, 13))
    blend(canvas, glow, .26*halo(416, 322, 20, 7))
    blend(canvas, p(0xFF7F70, 0xF64840), np.clip(4-np.hypot(X-x, Y-y), 0, 1))
    blend(canvas, 0xFFF3B5, np.clip(2-np.hypot(X-x, Y-y), 0, 1))


def bevel(x, y, w, h, r):
    """Расстояние до края скруглённого прямоугольника, внутри отрицательное."""
    dx, dy = abs(x)-w/2+r, abs(y)-h/2+r
    return np.hypot(dx.clip(0), dy.clip(0)) + np.minimum(np.maximum(dx, dy), 0)-r


def edge(d, offset=0):
    return np.clip(.5+2*(offset-d), 0, 1)


def loop(canvas, p):
    """Свободная лента. При повороте видны то ребро, то вся ширина."""
    line = curve((552, 474),
                 (422, 671, 385, 330, 295, 341),
                 (197, 353, 259, 574, 400, 516),
                 (525, 465, 529, 640, 703, 560),
                 (830, 502, 963, 539, 1026, 398),
                 (1088, 259, 945, 238, 942, 350),
                 (940, 461, 863, 492, 743, 404), n=168)
    dx, dy = np.gradient(line, axis=0).T
    length = np.hypot(dx, dy)
    arc = np.cumsum(length)
    t = arc/arc[-1]
    normal = np.stack([-dy/length, dx/length], axis=1)
    shade = p(0x15122B, 0x262548)
    tape = p(0x58457E, 0x675581)
    alpha = np.sin(t*math.pi*10.4-1.6)
    face = mix(shade, tape, .24+.69*abs(alpha))
    face = mix(face, p(0xC996AD, 0xEDADB0), .76*np.maximum(0, np.cos(t*38+1.6))**12)
    face = mix(face, p(0x92DFFF, 0x93E3FC), .79*np.maximum(0, np.cos(t*29-1.4))**12)
    broad = (1.4+6.6*np.abs(alpha))[:, None]*normal
    inner, outer = line-broad, line+broad
    shadow = Pen(scale=2)
    shadow.line(line+(3, 10), p(0x09091A, 0x35336C), 10)
    shadow.paint(canvas, 8, .39)
    film = Pen()
    # Небольшой нахлёст между соседними четырёхугольниками.
    for i in range(len(line)-1):
        film.poly((inner[i], outer[i], outer[i+1], inner[i+1]), face[i])
        if i%2 == 0:
            s = slice(max(i-2, 0), i+1)
            film.line(inner[s], mix(face[i], 0xFFFFFF, .46), .95)
            film.line(outer[s], shade, .85)
    film.paint(canvas)


def reel(canvas, p, x, y, cx, angle, radius):
    """Намотка, кольцо с шестью зубцами и центральное отверстие."""
    u, v = x-cx, y-139
    r = np.hypot(u, v)
    a = np.arctan2(v, u)+angle
    metal = p(0xB4CBE8, 0xF5FAFF)
    dark = p(0x080C23, 0x162044)
    tint = p(0x556092, 0x6277A7)
    spec = .5+.5*np.cos(2*a-1.1)
    film = mix(dark, p(0x342E51, 0x463750), .3+spec*.56+.11*np.sin(r*2.9))
    blend(canvas, film, edge(r, radius))
    for k in (radius-1, radius-4, radius-11, 51):
        blend(canvas, p.blue, edge(abs(r-k), .36)*.38)
    blend(canvas, dark, edge(r, 48))
    blend(canvas, mix(tint, metal, spec), edge(r, 45))
    blend(canvas, dark, edge(r, 43.5))
    blend(canvas, mix(tint, metal, .57+spec*.43), edge(r, 41))
    spoke = np.cos(a*6)
    blend(canvas, tint, edge(r, 37)*edge(-r, -30)*(spoke < .36)*.82)
    blend(canvas, dark, edge(r, 27.5))
    # Чуть сдвинутая внутренняя кромка показывает толщину втулки.
    for dz, shade in ((2, tint), (0, metal)):
        b = np.arctan2(v-dz, u)+angle
        tooth = ramp(.7, .78, np.cos(b*6))
        blend(canvas, shade, edge(np.hypot(u, v-dz), 26)*edge(-np.hypot(u, v-dz), -24+tooth*6))
    blend(canvas, p(0x23274A, 0x6C78A5), edge(np.hypot(u-1, v-4), 16))


def board(p):
    """Лицевая сторона кассеты. Местные координаты 500 × 320, две пробы по оси."""
    x = (np.arange(1000, dtype=np.float32)[None, :]+.5)/2
    y = (np.arange(640, dtype=np.float32)[:, None]+.5)/2
    shell = bevel(x-250, y-160, 500, 320, 16)
    inset = bevel(x-250, y-133, 450, 218, 16)
    glass = bevel(x-250, y-139, 324, 103, 44)
    dark = p(0x090C20, 0x152A50)
    white = p(0xE2E7FF, 0xFFFFFF)
    blue = p(0x85DFFF, 0x226DAC)
    trace = p(0x8DCBF7, 0x275895)
    metal = p(0x6570AB, 0x8CA6CC)
    body = gradient((x-250)*.77+y, (-120, p(0x8074BC, 0xFFFFFF)),
                    (10, p(0x393967, 0x91BEED)), (177, p(0x151631, 0xC7DEF4)),
                    (358, p(0x2C4261, 0x69BECD)), (468, p(0x264771, 0xDEF7FF)))
    for offset, w, c, opacity in ((2, 1, white, .93), (4, 1.4, dark, .9), (8, .8, blue, .72),
                                  (14, 2, dark, .35)):
        blend(body, c, edge(abs(shell+offset), w)*opacity)
    # Прозрачная вставка, тёмный паз по краю этикетки.
    blend(body, white, edge(inset, 2.8)*.72)
    blend(body, dark, edge(inset, 1.55))
    label = gradient(x+.45*y, (30, p(0x30245B, 0xC8D1FF)), (316, p(0x1C244F, 0xF4FCFF)),
                     (500, p(0x244976, 0x92E4E6)), (600, p(0x2E6583, 0xC7F3ED)))
    blend(body, label, edge(inset, -.4))
    # Сквозь пластик видны контуры катушек и медные дорожки.
    for cx, radius in ((147, 84), (353, 69)):
        r = np.hypot(x-cx, y-139)
        blend(body, dark, edge(r, radius)*.24)
        for k in range(0, 14, 3):
            blend(body, blue, edge(abs(r-radius+k), .35)*.19)
    pen = Pen((500, 320), 4)
    for i in range(7):
        a = 38+i*5
        b = 114+i*4
        pen.line([(462, a), (423-i*5, a), (403-i*5, a+20),
                  (340-i*5, a+20), (284-i*4, b)], trace, 1, .56)
        pen.dot(462, a, 1.5, trace, .83)
        a = 219-i*5
        pen.line([(44, a), (105+i*3, a), (113+i*8, 227)], trace, 1, .59)
        pen.dot(44, a, 1.5, trace, .84)
    for i in range(3):
        a = 177+i*9
        pen.line([(453, a-12), (432, a-12), (383, a+37), (297, a+37)], trace, 1.35, .59)
        pen.dot(453, a-12, 2.45, trace, .92, 1)
    # Четыре цвета записи. Начало дорожек рассыпано на целые клетки.
    rng = random.Random(31)
    for i, c in enumerate(p.spectrum):
        y0 = 38+i*10
        for j in range(9):
            if j < 5 and rng.random() < .38:
                continue
            pen.box(42+j*10, y0, 8, 8, 0, c, rng.uniform(.26, .92))
        a = 232-i*12
        pen.poly([(132, y0), (a, y0), (a+16, y0+16), (a+12, y0+20),
                  (a-1, y0+8), (132, y0+8)], c)
        pen.line([(a+13, y0+17), (a+30, y0+34), (a+30, 122)], c, 2.6)
    pen.paint(body)
    # Окошко между катушками. В глубине — два кристалла под одной крышкой.
    inside = np.broadcast_to(rgb(dark), body.shape).copy()
    blend(inside, p(0x2B5375, 0x32839D), .83*np.exp(-((x-250)/81)**2))
    reel(inside, p, x, y, 147, .25, 84)
    reel(inside, p, x, y, 353, 1.52, 69)
    pen = Pen((500, 320), 4)
    for i in range(8):
        d = 232+i*5
        col = p.spectrum[3-i//2]
        pen.line([(d, 87), (d, 123)], col, 1.9)
        pen.line([(d, 158), (d, 174), (d-9, 183), (d-9, 193)], trace, 1.5)
        for a in (113, 161):
            pen.box(d-1.5, a, 3, 7, .6, 0xFFC383)
    pen.box(228, 118, 44, 44, 3, 0x101326)
    pen.box(230, 120, 40, 40, 2, metal, .87, 1)
    for i in range(2):
        a = 235+i*17
        pen.box(a, 128, 13, 23, 1, (0x4DEAD6, 0xADA1FF)[i])
        for j in range(4):
            pen.box(a+2, 131+j*5, 9, 2, 0, dark, .42)
    pen.dot(233, 156, 1.3, 0xFFF9E5)
    pen.paint(inside)
    blend(body, white, edge(glass, 2.5)*.8)
    blend(body, dark, edge(glass, 1.25))
    blend(body, inside, edge(glass, -1.3))
    blend(body, dark, edge(glass, -1.3)*np.exp(-abs(glass+1.3)/4)*.68)
    details(body, p, dark, white, metal, blue)
    # Две длинные полосы отражения на крышке, короткие блики на фасках.
    for a, w, intensity in ((150, 67, .105), (203, 9, .16), (445, 27, .13), (469, 4, .27)):
        dist = x+.49*y-a
        blend(body, white, intensity*edge(abs(dist), w/2)*ramp(270, -48, y))
    blend(body, white, edge(abs(shell+1), 1)*ramp(307, 10, y)*.68)
    blend(body, blue, edge(abs(shell+1.5), 1)*ramp(155, 312, y)*.62)
    return Image.fromarray(np.dstack((body, edge(shell, -.42)*255)).clip(0, 255).astype("uint8"))


def details(body, p, dark, white, metal, blue):
    pen = Pen((500, 320), 4)
    for x in (8, 479):
        pen.box(x, 91, 13, 96, 5, dark, .38)
        for y in range(98, 185, 5):
            pen.line([(x+3, y), (x+10, y)], white, 1.2, .51)
    for x in (43, 457):
        pen.dot(x, 276, 24, dark, .64)
        pen.dot(x, 276, 23, blue, .54, 1)
        pen.dot(x, 276, 18, metal, .70)
        pen.dot(x, 276, 13, dark, .53)
        pen.dot(x, 276, 7, white, .74)
        pen.dot(x, 276, 4, dark)
    for i in range(25):
        x = 178+i*6
        pen.line([(x, 201), (x, 205+(4 if i%4 == 0 else 0))], blue, 1.25, .92)
    for i in range(4):
        pen.box(220+i*16, 222, 12, 4, 1, p.spectrum[i])
    # Выступ внизу, прорези под головки и отверстия ведущих валов.
    outer = [(77, 318), (91, 257), (97, 251), (403, 251), (409, 257), (423, 318)]
    pen.poly(outer, p(0x161636, 0x799CC1))
    pen.line(outer, white, 1.7, .85)
    pen.line([(82, 316), (97, 257), (403, 257), (417, 316)], blue, 1.5, .82)
    for x, r in ((135, 14), (186, 10), (314, 10), (365, 14)):
        y = 286 if r == 14 else 280
        pen.dot(x, y+1, r+2, white, .91)
        pen.dot(x, y, r+1.5, metal)
        pen.dot(x, y, r, dark)
        pen.dot(x, y+2, r-2, p(0x30345E, 0x39527F))
    for x in (165, 250, 335):
        pen.box(x-23, 306, 46, 10, 2, dark)
        pen.line([(x-21, 314), (x+21, 314)], 0xD38C72, 1.8)
    for i in range(7):
        x = 40+i*6
        for a in (x, 500-x):
            pen.line([(a, 106), (a, 172)], blue, 1.4, .44)
    for x, y in ((17, 17), (483, 17), (17, 303), (483, 303), (250, 277)):
        pen.dot(x, y, 10, blue, .72)
        pen.dot(x, y, 8.5, dark)
        pen.dot(x, y, 6, metal)
        pen.dot(x, y-1, 5, white, .91)
        pen.line([(x-3, y-2), (x+3, y+2)], dark, 1.6)
        pen.line([(x-2, y+3), (x+2, y-3)], dark, 1.6)
    pen.paint(body)


def cassette(p):
    """Кассета. Сначала тень и размотанная плёнка, затем торцы и крышка."""
    canvas = mix(p.bg, p(0x403373, 0xA8B9F0), halo(610, 337, 382, 283))
    blend(canvas, p(0x843453, 0xFFBDAD), .76*halo(419, 274, 164, 196))
    blend(canvas, p(0x075976, 0x6CE1ED), .87*halo(852, 355, 197, 197))
    blend(canvas, p(0xAD7CDD, 0xFFF9E5), .43*halo(547, 211, 166, 112))
    angle = math.radians(13)
    c, s = math.cos(angle), math.sin(angle)
    cx, cy = 635, 321
    scale = .9
    u = (X-cx)*c-(Y-cy)*s
    v = ((X-cx)*s+(Y-cy)*c)/scale
    for distance, spread, opacity in ((47, 53, .42), (26, 19, .48)):
        d = bevel(u, v-distance, 496, 317, 18)
        blend(canvas, p(0x060616, 0x29285D), opacity*ramp(spread*1.6, -spread, d))
    loop(canvas, p)
    side = bevel(u, v-15, 499, 320, 16)
    color = gradient(u, (-250, p(0x7271A9, 0xCEDAFF)), (-232, p(0x141634, 0x52699E)),
                     (-83, p(0x383767, 0x91B6DB)), (114, p(0x10102D, 0x3B4983)),
                     (223, p(0x244D70, 0x3F98B8)), (247, 0x8ACDDE))
    blend(color, 0x0F112B, .79*edge(abs(side+7), 1.5))
    blend(color, p(0x9DEEF4, 0xFFFFFF), .54*edge(abs(side+2), .75))
    blend(canvas, color, np.clip(.5-side, 0, 1))
    # Крышку поворачиваем сразу при переносе с удвоенного разрешения.
    matrix = (c, -s, 2*(250-c*cx+s*cy), s/scale, c/scale, 2*(160-(s*cx+c*cy)/scale))
    face = board(p).convert("RGBa").transform((2*W, 2*H), Image.Transform.AFFINE,
                                              matrix, Image.Resampling.BICUBIC)
    data = np.asarray(face.resize((W, H), Image.Resampling.LANCZOS).convert("RGBA"))
    blend(canvas, data[:, :, :3], data[:, :, 3]/255)
    return finish(canvas)


def screen565(pic, size=(W, H)):
    """Как Fit::finish из codec/fit.rs при масштабе 1 и scaled из shell/src/wall.rs."""
    pattern = np.array([[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]], np.int32)
    dots = np.tile(pattern, (H//4, W//4))[:, :, None]*2+1
    # При совпадении размеров вес исходной точки по вертикали равен 16384.
    data = np.asarray(pic, np.int32)
    levels = (data*(249, 253, 249)+dots*(64, 32, 64)) >> (11, 10, 11)
    if size != (W, H):
        for axis, old, new in ((1, W, size[0]), (0, H, size[1])):
            f = np.clip((np.arange(new)*2+1)*old*128//new-128, 0, (old-1)*256)
            small, frac = np.divmod(f, 256)
            frac = frac.reshape((-1, 1, 1) if axis == 0 else (1, -1, 1))
            levels = (levels.take(small, axis)*(256-frac)
                      + levels.take(np.minimum(small+1, old-1), axis)*frac)
        levels = (levels + 32768) >> 16
    return Image.fromarray(((levels << (3, 2, 3)) | (levels >> (2, 4, 2))).astype("uint8"))


class Desktop(Desk):
    """Панели и погода из weather.py, полный столбец из shell/src/widgets.rs."""
    def desktop_icons(self, kind):
        x = self.aw-80 if kind == "bar" else 80
        y = 44+(self.wx.BAR_H if kind == "bar" else 0)
        for i, (name, label) in enumerate((("sd", "Карта Evo"), ("chip", "Диск ОС"),
                                           ("hdd", "Диск Nemo"), ("folder", "Программы"),
                                           ("folder", "Музыка"))):
            if kind != "free" or i:
                w = width(label)+14
                self.translucent(x-w//2, y+25, w, 23, 8, "bg", 0xA8)
            if i:
                self.icon(name, x, y, 44)
                self.text(x, y+36, label, 16, "ink", "c")
            y += 107
        super().desktop_icons(kind)

    def wallpaper(self, x, y, w, h):
        # В свободной раскладке картинка уже подложена перед вызовом scene.
        pass


def desktop(wall, light, kind, percent=100):
    c = Desktop(percent, light)
    assert c.pic.size == wall.size
    c.pic.paste(wall)
    c.scene(kind, DAY if light else MOON, opened=False)
    return c


def render():
    WALLS.mkdir(exist_ok=True)
    OUT.mkdir(exist_ok=True)
    for name, draw in (("wave", wave), ("ether", ether), ("cassette", cassette)):
        for light, theme in enumerate(("dark", "light")):
            pic = draw(Palette(light))
            file = WALLS/f"zx_s31_{name}_{theme}.png"
            pic.save(file, compress_level=9)
            assert pic.mode == "RGB" and pic.size == (W, H)
            assert file.stat().st_size <= 1_500_000, file
            print(file.name, file.stat().st_size, flush=True)
            wall = screen565(pic)
            for layout, kind in (("windows", "panel"), ("macos", "bar")):
                c = desktop(wall, light, kind)
                c.save(OUT/f"wall_{name}_{theme}_{layout}.png")


if __name__ == "__main__":
    render()
