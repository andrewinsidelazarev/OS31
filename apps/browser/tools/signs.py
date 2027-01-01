"""Шрифт знаков, которых нет в шрифтах системы: ▶ ✓ ★ ❯ ☰ и подобные. Сайты часто ставят их на кнопки и в списки.

    python tools/signs.py            записать web/src/font/signs.ttf

Каждый знак — простые фигуры на поле 2048×2048: многоугольники, круги и линии с толщиной. Строка стоит на нуле, прописные буквы
высотой около 1400, поэтому середина знака — на высоте 700. Файл — обычный TrueType, только самые нужные таблицы.
"""
from math import cos, hypot, pi, sin
from pathlib import Path
from struct import pack

OUT = Path(__file__).parent.parent / "web/src/font/signs.ttf"
UNITS, MIDDLE = 2048, 700


def turned(points, inside=False):
    """Обойти контур в нужную сторону: наружный — по часовой стрелке, дырку — против. Точка — (x, y, лежит ли на контуре)."""
    points = [(*point, True) if len(point) == 2 else point for point in points]
    area = sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(points, points[1:] + points[:1]))
    return points if (area < 0) != inside else points[::-1]


def circle(x, y, radius, inside=False):
    # Восемь дуг: точка на круге, потом точка-«магнит» снаружи него.
    far = radius / cos(pi / 8)
    return turned([(x + (radius if at % 2 == 0 else far) * cos(at * pi / 8), y + (radius if at % 2 == 0 else far) * sin(at * pi / 8), at % 2 == 0) for at in range(16)], inside)


def box(left, bottom, right, top, inside=False):
    return turned([(left, bottom), (right, bottom), (right, top), (left, top)], inside)


def line(thick, *points):
    """Ломаная с толщиной: полоса на каждый отрезок и круг на каждом изломе. Наложились — не беда: закрашивается их объединение."""
    shapes = []
    for (ax, ay), (bx, by) in zip(points, points[1:]):
        length = hypot(bx - ax, by - ay)
        dx, dy = (by - ay) / length * thick / 2, (ax - bx) / length * thick / 2
        shapes.append(turned([(ax + dx, ay + dy), (bx + dx, by + dy), (bx - dx, by - dy), (ax - dx, ay - dy)]))
    return shapes + [circle(x, y, thick / 2) for x, y in points]


def hollow(points, part=0.55):
    """Та же фигура контуром: внутри дырка такой же формы, поменьше."""
    x, y = (sum(point[at] for point in points) / len(points) for at in (0, 1))
    return [turned(points), turned([(x + (px - x) * part, y + (py - y) * part) for px, py in points], True)]


def star(x, y, radius):
    return [(x + (radius if at % 2 == 0 else radius * 0.4) * sin(at * pi / 5), y + (radius if at % 2 == 0 else radius * 0.4) * cos(at * pi / 5)) for at in range(10)]


def triangle(way, x, y, size):
    """Треугольник остриём вправо, влево, вверх или вниз."""
    half, deep = size / 2, size * 0.45
    return {"right": [(x - deep, y - half), (x - deep, y + half), (x + deep, y)], "left": [(x + deep, y - half), (x + deep, y + half), (x - deep, y)],
            "up": [(x - half, y - deep), (x + half, y - deep), (x, y + deep)], "down": [(x - half, y + deep), (x + half, y + deep), (x, y - deep)]}[way]


def arrow(way, thick):
    """Стрелка: древко и два крыла."""
    points = [(250, 0), (1550, 0)], [(1000, 550), (1550, 0), (1000, -550)]
    turn = {"right": lambda x, y: (x, MIDDLE + y), "left": lambda x, y: (1800 - x, MIDDLE + y), "up": lambda x, y: (900 + y, MIDDLE - 900 + x), "down": lambda x, y: (900 + y, MIDDLE + 900 - x)}[way]
    return [shape for part in points for shape in line(thick, *(turn(*point) for point in part))]


M = MIDDLE
TICK = [(260, 660), (640, 240), (1380, 1240)]
CROSS = [(300, M - 500), (1300, M + 500)], [(300, M + 500), (1300, M - 500)]
cross = lambda thick: [shape for part in CROSS for shape in line(thick, *part)]
HEART = [(900, 50), (150, 760, False), (150, 1080), (150, 1420, False), (520, 1420), (780, 1420, False), (900, 1180), (1020, 1420, False), (1280, 1420), (1650, 1420, False), (1650, 1080), (1650, 760, False)]
SIGNS = {}


def sign(letters, width, shapes):
    for letter in letters:
        SIGNS[ord(letter)] = (width, shapes)


for way, solid, empty, small in (("right", "▶⏵", "▷", "▸"), ("left", "◀⏴", "◁", "◂"), ("up", "⏶", "△", "▴"), ("down", "⏷", "▽", "▾")):
    sign(solid, 1600, [turned(triangle(way, 800, M, 1300))])
    sign(empty, 1600, hollow(triangle(way, 800, M, 1300), 0.62))
    sign(small, 1000, [turned(triangle(way, 500, M, 760))])
diamond = [(850, M + 750), (1600, M), (850, M - 750), (100, M)]
sign("◆", 1700, [turned(diamond)])
sign("◇", 1700, hollow(diamond, 0.75))
sign("★⭐", 1800, [turned(star(900, M - 50, 850))])
sign("☆", 1800, hollow(star(900, M - 50, 850), 0.68))
sign("✓", 1640, line(170, *TICK))
sign("✔", 1640, line(300, *TICK))
sign("✕✗⨯", 1600, cross(170))
sign("✖✘", 1600, cross(300))
sign("❮", 900, line(200, (640, M + 560), (240, M), (640, M - 560)))
sign("❯", 900, line(200, (260, M + 560), (660, M), (260, M - 560)))
sign("⋮", 700, [circle(350, M + shift, 120) for shift in (-480, 0, 480)])
sign("⋯", 1700, [circle(850 + shift, M, 120) for shift in (-480, 0, 480)])
sign("☰", 1800, [box(200, M + shift - 85, 1600, M + shift + 85) for shift in (-480, 0, 480)])
sign("⏸", 1600, [box(300, 50, 640, 1350), box(960, 50, 1300, 1350)])
sign("⏹", 1600, [box(200, 100, 1400, 1300)])
sign("⏺⚫⬤", 1700, [circle(850, M, 680)])
sign("⚪", 1700, [circle(850, M, 680), circle(850, M, 540, True)])
sign("⏭", 1800, [turned(triangle("right", 480, M, 1000)), turned(triangle("right", 1000, M, 1000)), box(1400, 200, 1580, 1200)])
sign("⏮", 1800, [turned(triangle("left", 1320, M, 1000)), turned(triangle("left", 800, M, 1000)), box(220, 200, 400, 1200)])
sign("⏩", 1800, [turned(triangle("right", 560, M, 1200)), turned(triangle("right", 1240, M, 1200))])
sign("⏪", 1800, [turned(triangle("left", 1240, M, 1200)), turned(triangle("left", 560, M, 1200))])
sign("❤", 1800, [turned(HEART)])
for way, letters in (("right", "➡➜➔"), ("left", "⬅"), ("up", "⬆"), ("down", "⬇")):
    sign(letters, 1800, arrow(way, 240))


def drawn(shapes):
    """Запись глифа в таблице glyf."""
    if not shapes:
        return b""
    points = [(round(x), round(y), on) for shape in shapes for x, y, on in shape]
    ends, last = [], -1
    for shape in shapes:
        last += len(shape)
        ends.append(last)
    xs, ys = [point[0] for point in points], [point[1] for point in points]
    data = pack(">hhhhh", len(shapes), min(xs), min(ys), max(xs), max(ys)) + b"".join(pack(">H", end) for end in ends) + pack(">H", 0)
    data += bytes(point[2] for point in points)                                    # флаг 1 — точка на контуре; координаты — по два байта
    for values in (xs, ys):
        data += b"".join(pack(">h", value - before) for before, value in zip([0] + values, values))
    return data + bytes(-len(data) % 4)


codes = sorted(SIGNS)
glyphs, numbers = [(1200, [box(200, 0, 1000, 1400), box(320, 120, 880, 1280, True)])], {}   # глиф 0 — «пустой квадратик»
known = {}
for code in codes:                                                                  # у одинаковых знаков один рисунок
    key = id(SIGNS[code][1])
    if key not in known:
        known[key] = len(glyphs)
        glyphs.append(SIGNS[code])
    numbers[code] = known[key]
glyf, loca = b"", [0]
for _, shapes in glyphs:
    glyf += drawn(shapes)
    loca.append(len(glyf))
runs = [(code, code, numbers[code] - code & 0xFFFF) for code in codes] + [(0xFFFF, 0xFFFF, 1)]   # формат 4: отрезок на каждый знак
power = 1
while power * 2 <= len(runs):
    power *= 2
cmap = pack(">HHHHHHH", 4, 16 + len(runs) * 8, 0, len(runs) * 2, power * 2, power.bit_length() - 1, len(runs) * 2 - power * 2)
cmap += b"".join(pack(">H", run[1]) for run in runs) + pack(">H", 0) + b"".join(pack(">H", run[0]) for run in runs)
cmap += b"".join(pack(">H", run[2]) for run in runs) + bytes(len(runs) * 2)
tables = {
    b"cmap": pack(">HHHHI", 0, 1, 3, 1, 12) + cmap,
    b"glyf": glyf,
    b"head": pack(">IIIIHHQQhhhhHHhhh", 0x10000, 0x10000, 0, 0x5F0F3CF5, 0, UNITS, 0, 0, 0, -300, 1900, 1700, 0, 8, 2, 1, 0),
    b"hhea": pack(">IhhhHhhhhhhhhhhhH", 0x10000, 1854, -434, 0, 1900, 0, 0, 1900, 1, 0, 0, 0, 0, 0, 0, 0, len(glyphs)),
    b"hmtx": b"".join(pack(">Hh", width, 0) for width, _ in glyphs),
    b"loca": b"".join(pack(">I", at) for at in loca),
    b"maxp": pack(">IH", 0x10000, len(glyphs)) + bytes(26),
}
at, listing, body = 12 + len(tables) * 16, b"", b""
for name, data in tables.items():
    listing += name + pack(">III", 0, at + len(body), len(data))
    body += data + bytes(-len(data) % 4)
OUT.write_bytes(pack(">IHHHH", 0x10000, len(tables), 64, 2, len(tables) * 16 - 64) + listing + body)
print(f"{OUT.name}: знаков {len(codes)}, рисунков {len(glyphs)}, байтов {OUT.stat().st_size}")
