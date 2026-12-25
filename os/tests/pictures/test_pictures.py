"""Служба pictures: каждый вид картинки сверяется с Pillow — той же картинкой, уменьшенной так же."""
import io
import random
import struct
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "host")]

import host                                                                             # noqa: E402
import numpy as np                                                                      # noqa: E402
from fakes import Files                                                                 # noqa: E402
from host import ABI, Client, Module, OsError                                           # noqa: E402
from PIL import Image, ImageDraw                                                        # noqa: E402

INSIDE, COVER = ABI["PICTURE_INSIDE"], ABI["PICTURE_COVER"]


SVG = """<svg xmlns="http://www.w3.org/2000/svg" width="120" height="90" viewBox="0 0 120 90"><style>.a{fill:url(#g)}</style>
<linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="#00f8"/></linearGradient>
<g transform="rotate(10) scale(.9)"><path class="a" d="M10 10C20 0 40 5 50 30S80 60 90 20A10 15 30 1 0 60 5z"/>
<rect x="5" y="40" width="50" height="30" rx="6" stroke="#0a0" stroke-width="3" stroke-dasharray="5 2" fill="none"/><use href="#c" x="9"/></g>
<clipPath id="k"><circle cx="50" cy="50" r="30"/></clipPath><mask id="m"><path d="M9 9 99 9 50 80" fill="#fff"/></mask><g mask="url(#m)" opacity=".8" clip-path="url(#k)"><path d="M0 0H99V99H0"/></g>
<circle id="c" cx="80" cy="60" r="20" opacity=".7" stroke="navy" stroke-linejoin="round"/><polygon points="1,2 30,40 5,60"/></svg>"""


def photo(width: int, height: int, mode: str = "RGB") -> Image.Image:
    """Похоже на снимок: плавные переходы, пятна, линии и немного шума."""
    y, x = np.mgrid[0:height, 0:width].astype(np.float32)
    r = 128 + 100 * np.sin(x / 37) * np.cos(y / 29)
    g = 255 * x / width
    b = 255 * y / height
    data = np.stack([r, g, b], -1) + np.random.default_rng(1).normal(0, 3, (height, width, 3))
    image = Image.fromarray(np.clip(data, 0, 255).astype(np.uint8))
    draw = ImageDraw.Draw(image)
    draw.ellipse((width // 5, height // 5, width // 2, height // 2), fill=(250, 40, 30))
    draw.rectangle((width // 2, height // 2, width * 4 // 5, height * 3 // 4), outline=(255, 255, 255), width=max(2, width // 80))
    if mode == "RGBA":
        alpha = Image.linear_gradient("L").resize((width, height))
        image.putalpha(alpha)
        return image
    return image.convert(mode)


def saved(image: Image.Image, kind: str, **how) -> bytes:
    out = io.BytesIO()
    image.save(out, kind, **how)
    return out.getvalue()


class PicturesTest(unittest.TestCase):
    def setUp(self) -> None:
        host.forget()
        self.files = Files()
        self.pictures = Module("pictures")
        self.app = Client("program", host.PROGRAM, "files")
        self.link = self.app.open("picture")

    def tearDown(self) -> None:
        self.app.stop()
        self.assertEqual(self.pictures.faults(), 0, host.journal())
        self.pictures.stop()
        self.files.stop()

    def open(self, data: bytes, size=(0, 0), how: int = INSIDE, under: int = 0) -> np.ndarray:
        self.files.files["/evo/x"] = data
        ret, _ = self.app.call(self.link, ABI["PICTURE_OPEN"], size[0] | size[1] << 16, how, under, data=b"/evo/x")
        width, height = ret[1] & 0xFFFF, ret[1] >> 16
        self.source = ret[2] & 0xFFFF, ret[2] >> 16
        stride, rows = (width + 1) // 2 * 4, b""
        while len(rows) < stride * height:
            back, part = self.app.call(self.link, ABI["PICTURE_READ"], ret[0], len(rows) // stride, room=65536)
            self.assertEqual(len(part), back[0] * stride)
            rows += part
        self.app.call(self.link, ABI["PICTURE_CLOSE"], ret[0])
        points = np.frombuffer(rows, "<u2").reshape(height, stride // 2)[:, :width].astype(int)
        return np.stack([(points >> 11) * 255 / 31, (points >> 5 & 63) * 255 / 63, (points & 31) * 255 / 31], -1)

    def refuse(self, name: str, data: bytes, **how) -> None:
        with self.assertRaises(OsError) as caught:
            self.open(data, **how)
        self.assertEqual(host.ERRORS[caught.exception.status], f"OS_E_{name}")

    def like(self, got: np.ndarray, wanted: Image.Image, limit: float, worst: float = 60) -> None:
        """Средняя разница по пятнам 2×2: дизеринг RGB565 в них почти исчезает."""
        want = np.asarray(wanted.convert("RGB")).astype(float)
        self.assertEqual(got.shape, want.shape)
        height, width = (n // 2 * 2 for n in got.shape[:2])
        spots = lambda a: a[:height, :width].reshape(height // 2, 2, width // 2, 2, 3).mean((1, 3))     # noqa: E731
        away = np.abs(spots(got) - spots(want))
        self.assertLess(away.mean(), limit)
        self.assertLess(away.max(), worst)

    def shrunk(self, image: Image.Image, size: tuple) -> Image.Image:
        """То, что должно выйти: заполнить size, лишнее обрезать поровну."""
        scale = max(size[0] / image.width, size[1] / image.height)
        w, h = size[0] / scale, size[1] / scale
        x, y = (image.width - w) / 2, (image.height - h) / 2
        return image.resize(size, Image.BILINEAR, box=(x, y, x + w, y + h))

    # ---- JPEG ----

    def test_jpeg(self) -> None:
        image = photo(333, 217)
        for sampling in (0, 1, 2):
            for progressive in (False, True):
                with self.subTest(sampling=sampling, progressive=progressive):
                    data = saved(image, "JPEG", quality=92, subsampling=sampling, progressive=progressive)
                    self.like(self.open(data), Image.open(io.BytesIO(data)), 3)
        self.assertEqual(self.source, (333, 217))

    def test_jpeg_gray_and_cmyk(self) -> None:
        for progressive in (False, True):
            data = saved(photo(200, 150, "L"), "JPEG", quality=90, progressive=progressive)
            self.like(self.open(data), Image.open(io.BytesIO(data)), 3)
        data = saved(photo(200, 150, "CMYK"), "JPEG", quality=95)
        want = 255 - np.asarray(Image.open(io.BytesIO(data))).astype(int)                # Pillow уже перевернул: 255 — краска есть
        rgb = (want[..., :3] * want[..., 3:] // 255).astype(np.uint8)
        self.like(self.open(data), Image.fromarray(rgb), 4)

    def test_jpeg_restart_marks(self) -> None:
        for how in (dict(restart_marker_blocks=3), dict(restart_marker_rows=1), dict(restart_marker_blocks=7, progressive=True)):
            data = saved(photo(320, 240), "JPEG", quality=85, **how)
            self.assertIn(b"\xFF\xDD", data)
            self.like(self.open(data), Image.open(io.BytesIO(data)), 3)

    def test_jpeg_smaller(self) -> None:
        image = photo(1600, 1200)
        for progressive in (False, True):
            data = saved(image, "JPEG", quality=90, progressive=progressive)
            whole = Image.open(io.BytesIO(data)).convert("RGB")
            for size in ((1280, 720), (700, 394), (320, 180), (160, 90), (33, 77)):
                with self.subTest(progressive=progressive, size=size):
                    self.like(self.open(data, size, COVER), self.shrunk(whole, size), 3, 90)

    def test_turned_photo(self) -> None:
        image = photo(300, 200)
        for turn in range(1, 9):
            exif = Image.Exif()
            exif[0x0112] = turn
            data = saved(image, "JPEG", quality=92, exif=exif)
            from PIL import ImageOps
            want = ImageOps.exif_transpose(Image.open(io.BytesIO(data)))
            with self.subTest(turn=turn):
                self.like(self.open(data), want, 3)
                self.assertEqual(self.source, want.size)
                self.like(self.open(data, (120, 90), COVER), self.shrunk(want.convert("RGB"), (120, 90)), 3, 90)

    def test_cut_off_jpeg(self) -> None:
        for progressive in (False, True):
            data = saved(photo(640, 480), "JPEG", quality=90, progressive=progressive)
            got = self.open(data[:len(data) // 2], under=0x0000FF)
            self.assertEqual(got.shape, (480, 640, 3))
            if not progressive:
                self.assertTrue((got[-20:] == (0, 0, 255)).all())                       # чего не было в файле, закрашено
                self.like(got[:160], Image.open(io.BytesIO(data)).crop((0, 0, 640, 160)), 3)

    # ---- PNG ----

    def test_png(self) -> None:
        image = photo(237, 151)
        images = {"RGB": image, "L": image.convert("L"), "P": image.quantize(200), "P4": image.quantize(13), "P2": image.quantize(4), "1": image.convert("1"), "I;16": None}
        for name, picture in images.items():
            with self.subTest(name):
                if name == "I;16":
                    picture = Image.fromarray((np.asarray(image.convert("L")).astype(np.uint16) * 257))
                data = saved(picture, "PNG", **({"bits": int(name[1])} if name in ("P4", "P2") else {}))
                want = image.convert("L") if name == "I;16" else picture
                self.like(self.open(data), want, 2, 9)

    def test_png_transparent(self) -> None:
        image = photo(200, 160, "RGBA")
        under = Image.new("RGBA", image.size, (20, 40, 200))
        want = Image.alpha_composite(under, image)
        self.like(self.open(saved(image, "PNG"), under=0x1428C8), want, 2, 9)
        gray = image.convert("LA")
        self.like(self.open(saved(gray, "PNG"), under=0x1428C8), Image.alpha_composite(under, gray.convert("RGBA")), 2, 9)
        flat = photo(200, 160).quantize(50)
        data = saved(flat, "PNG", transparency=bytes([0] * 25 + [128] * 10))
        self.like(self.open(data, under=0x1428C8), Image.alpha_composite(under, Image.open(io.BytesIO(data)).convert("RGBA")), 2, 9)

    def test_png_woven(self) -> None:
        """Чересстрочный: Pillow такие не пишет, собираем сами."""
        import zlib
        for width, height in ((67, 45), (3, 2), (1, 1), (8, 9)):
            pixels = np.asarray(photo(max(width, 16), max(height, 16)))[:height, :width]
            raw = b""
            for x0, y0, dx, dy in ((0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)):
                part = pixels[y0::dy, x0::dx]
                if part.size:
                    raw += b"".join(b"\0" + row.tobytes() for row in part)
            chunk = lambda name, data: struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))      # noqa: E731
            packed = zlib.compress(raw)
            parts = [packed[i:i + 50] for i in range(0, len(packed), 50)]               # и в нескольких кусках
            data = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 1)) + b"".join(chunk(b"IDAT", p) for p in parts) + chunk(b"IEND", b"")
            self.assertEqual(Image.open(io.BytesIO(data)).convert("RGB").tobytes(), pixels.tobytes())
            self.assertLess(np.abs(self.open(data) - pixels).max(), 9)

    def test_png_levels(self) -> None:
        for level in (0, 1, 9):
            data = saved(photo(300, 200), "PNG", compress_level=level)
            self.like(self.open(data), Image.open(io.BytesIO(data)), 2, 9)

    # ---- WebP ----

    def test_webp(self) -> None:
        image, clear = photo(333, 217), photo(200, 160, "RGBA")
        for how in (dict(quality=90), dict(lossless=True)):
            data = saved(image, "WEBP", **how)
            self.like(self.open(data), Image.open(io.BytesIO(data)), 3)
            data = saved(clear, "WEBP", **how)
            want = Image.alpha_composite(Image.new("RGBA", clear.size, (20, 40, 200)), Image.open(io.BytesIO(data)))
            self.like(self.open(data, under=0x1428C8), want, 3)
        data = saved(photo(1600, 1200), "WEBP", quality=90)
        for size in ((1280, 720), (320, 180), (33, 77)):
            self.like(self.open(data, size, COVER), self.shrunk(Image.open(io.BytesIO(data)).convert("RGB"), size), 4, 90)

    def test_moving_webp(self) -> None:
        frames = [photo(160, 120), Image.new("RGB", (160, 120), (0, 255, 0))]
        data = saved(frames[0], "WEBP", save_all=True, append_images=frames[1:], duration=100, quality=90)
        self.like(self.open(data), Image.open(io.BytesIO(data)).convert("RGB"), 3)

    # ---- GIF ----

    def test_gif(self) -> None:
        image = photo(237, 151)
        for colors in (2, 4, 13, 100, 256):
            for woven in (0, 1):
                with self.subTest(colors=colors, woven=woven):
                    data = saved(image.quantize(colors), "GIF", interlace=woven)
                    self.like(self.open(data), Image.open(io.BytesIO(data)), 2, 9)
        self.assertEqual(self.source, (237, 151))
        data = saved(photo(1200, 800).quantize(256), "GIF")                             # словарь LZW не раз начинается заново
        self.like(self.open(data, (320, 180), COVER), self.shrunk(Image.open(io.BytesIO(data)).convert("RGB"), (320, 180)), 3, 90)

    def test_gif_transparent_and_moving(self) -> None:
        flat = photo(120, 90).quantize(20)
        data = saved(flat, "GIF", transparency=3)
        want = Image.alpha_composite(Image.new("RGBA", flat.size, (20, 40, 200)), Image.open(io.BytesIO(data)).convert("RGBA"))
        self.like(self.open(data, under=0x1428C8), want, 2, 9)
        frames = [photo(120, 90).quantize(64), Image.new("RGB", (120, 90), (0, 255, 0)).quantize(2)]
        data = saved(frames[0], "GIF", save_all=True, append_images=frames[1:], duration=100, loop=0)
        self.like(self.open(data), Image.open(io.BytesIO(data)).convert("RGB"), 2, 9)

    def test_gif_small_frame(self) -> None:
        """Кадр меньше самой картинки: вокруг него — то, что под ней."""
        data = bytearray(saved(photo(40, 30).quantize(64), "GIF", interlace=0))
        whole = Image.open(io.BytesIO(bytes(data))).convert("RGB")
        data[6:10] = struct.pack("<HH", 100, 80)
        at = data.index(b"\x2C", 13 + 3 * 64)
        data[at + 1:at + 5] = struct.pack("<HH", 10, 20)
        want = Image.new("RGB", (100, 80), (20, 40, 200))
        want.paste(whole, (10, 20))
        self.like(self.open(bytes(data), under=0x1428C8), want, 2, 9)

    # ---- BMP ----

    def bmp(self, bits: int, rows: list[bytes], size: tuple, palette: bytes = b"", kind: int = 0, masks: bytes = b"", down: bool = False) -> bytes:
        body = b"".join(rows if down else reversed(rows))
        head = struct.pack("<IiiHHIIiiII", 40, size[0], -size[1] if down else size[1], 1, bits, kind, len(body), 0, 0, len(palette) // 4, 0) + masks + palette
        return b"BM" + struct.pack("<IHHI", 14 + len(head) + len(body), 0, 0, 14 + len(head)) + head + body

    def test_bmp(self) -> None:
        image = photo(237, 151)
        for name, picture in {"RGB": image, "L": image.convert("L"), "P": image.quantize(200), "1": image.convert("1")}.items():
            with self.subTest(name):
                self.like(self.open(saved(picture, "BMP")), picture, 2, 9)
        points = np.asarray(photo(33, 21))
        # Сверху вниз.
        rows = [row[:, ::-1].tobytes() + b"\0" for row in points]
        self.like(self.open(self.bmp(24, rows, (33, 21), down=True)), Image.fromarray(points), 2, 9)
        # Четыре разряда на точку.
        flat = photo(33, 21).quantize(16)
        palette = b"".join(bytes(flat.getpalette()[i * 3:i * 3 + 3][::-1]) + b"\0" for i in range(16))
        rows = [bytes(a << 4 | b for a, b in zip([*row, 0][::2], [*row, 0][1::2])) for row in np.asarray(flat)]
        rows = [row + bytes(-len(row) % 4) for row in rows]
        self.like(self.open(self.bmp(4, rows, (33, 21), palette)), flat, 2, 9)
        # Шестнадцать: 5-5-5 и, по маскам, 5-6-5.
        r, g, b = (points[..., k].astype(np.uint16) for k in range(3))
        rows = [row.astype("<u2").tobytes() + b"\0\0" for row in (r >> 3 << 10 | g >> 3 << 5 | b >> 3)]
        self.like(self.open(self.bmp(16, rows, (33, 21))), Image.fromarray(points), 6, 14)
        rows = [row.astype("<u2").tobytes() + b"\0\0" for row in (r >> 3 << 11 | g >> 2 << 5 | b >> 3)]
        self.like(self.open(self.bmp(16, rows, (33, 21), kind=3, masks=struct.pack("<3I", 0xF800, 0x7E0, 0x1F))), Image.fromarray(points), 6, 14)

    def test_bmp_packed(self) -> None:
        """RLE: «столько-то одинаковых», «столько-то разных», сдвиг, конец строки."""
        flat = photo(40, 24).quantize(16)
        points = np.asarray(flat)
        palette = b"".join(bytes(flat.getpalette()[i * 3:i * 3 + 3][::-1]) + b"\0" for i in range(16))
        for bits in (8, 4):
            rows = []
            for y, row in enumerate(points):
                out, x = b"", 0
                while x < 40:
                    same = 1
                    while x + same < 40 and row[x + same] == row[x]:
                        same += 1
                    if same < 3 and 40 - x >= 5 and y % 2:                              # пять разных подряд
                        five = row[x:x + 5]
                        body = bytes(five) if bits == 8 else bytes([five[0] << 4 | five[1], five[2] << 4 | five[3], five[4] << 4])
                        out, x = out + b"\0\5" + body + bytes(len(body) % 2), x + 5
                    else:
                        out, x = out + bytes([same, row[x] if bits == 8 else row[x] * 17]), x + same
                rows.append(out + b"\0\0")
            rows[0] += b"\0\1"                                                          # строка 0 в файле последняя
            data = self.bmp(bits, rows, (40, 24), palette, kind=1 if bits == 8 else 2)
            with self.subTest(bits=bits):
                self.like(self.open(data), flat, 2, 9)

    def test_bmp_cut_off(self) -> None:
        data = saved(photo(100, 80), "BMP")
        got = self.open(data[:len(data) // 2], under=0x0000FF)
        self.like(got[-36:], photo(100, 80).crop((0, 44, 100, 80)), 2, 9)               # строки в файле — снизу вверх
        self.assertTrue((got[:36] == (0, 0, 255)).all())

    # ---- SVG ----

    FINE = 8                                    # эталон рисуется крупнее и уменьшается; фигуры у Pillow на точку толще — это восьмая часть настоящей

    def svg(self, body: str, head: str = 'viewBox="0 0 100 100"', size=(200, 200), how: int = INSIDE, under: int = 0xFFFFFF) -> np.ndarray:
        return self.open(f'<?xml version="1.0"?>\n<!-- рисунок -->\n<svg xmlns="http://www.w3.org/2000/svg" {head}>{body}</svg>'.encode(), size, how, under)

    def drawn(self, paint, size=(200, 200), color="white") -> Image.Image:
        big = Image.new("RGB", (size[0] * self.FINE, size[1] * self.FINE), color)
        k = size[0] * self.FINE / 100
        draw = ImageDraw.Draw(big)
        paint(lambda *points: [tuple(v * k for v in p) for p in points], draw, k)
        return big.resize(size, Image.BOX)

    def test_svg_shapes(self) -> None:
        def wanted(at, draw, k):
            draw.rectangle(at((10, 10), (40, 30)), fill="red")
            draw.ellipse(at((50, 10), (90, 50)), fill="#00f")
            draw.polygon(at((10, 90), (30, 50), (50, 90)), fill=(0, 128, 0))
            draw.polygon(at((60, 60), (90, 60), (90, 90), (60, 90)), fill="black")
            draw.polygon(at((70, 70), (80, 70), (80, 80), (70, 80)), fill="white")
        want = self.drawn(wanted)
        ways = ("""<rect x="10" y="10" width="30" height="20" fill="red"/><circle cx="70" cy="30" r="20" fill="#00f"/>
                   <polygon points="10,90 30,50 50,90" fill="rgb(0, 50%, 0)"/><path fill-rule="evenodd" d="M60 60h30v30h-30zM70 70h10v10h-10z"/>""",
                """<style> .a { fill: red } #b{fill:blue} polygon, path {fill:hsl(120,100%,25.1%)} @media print { rect { fill: lime } } .c{fill:black !important}</style>
                   <rect class="x a" x="10" y="10" width="30" height="20"/><ellipse id="b" cx="70" cy="30" rx="20" ry="20"/>
                   <polygon points="10-90 30-50 50-90" transform="scale(1-1)"/><path class="c" d="m60,60 30,0 0,30 -30,0z m10 10v10h10v-10z"/>""",
                """<defs><rect id="r" x="10" y="10" width="30" height="20"/><g id="g"><circle cx="70" cy="30" r="20"/></g></defs>
                   <use href="#r" fill="red"/><g fill="blue"><use xlink:href="#g"/></g><g style="fill:green" transform="translate(10 90)"><path d="M0 0 20-40 40 0"/></g>
                   <symbol id="s" viewBox="0 0 3 3"><path d="M0,0H3V3H0ZM1,1V2H2V1Z"/></symbol><use href="#s" x="60" y="60" width="30" height="30"/>""",
                """<path fill="red" d="M10,10L40,10 40,30 10,30"/><path fill="blue" d="M50 30a20 20 0 1 1 40 0A20 20 0 0 1 50 30"/>
                   <path fill="green" d="M10 90 30 50 50 90"/><path d="M60 60l30 0 0 30-30 0z"/><rect x="70" y="70" width="10" height="10" fill="white"/>""")
        for number, body in enumerate(ways):
            with self.subTest(number):
                self.like(self.svg(body), want, 0.7, 45)

    def test_svg_curves(self) -> None:
        def wanted(at, draw, k):
            line = lambda f: at(*(f(i / 400) for i in range(401)))                      # noqa: E731
            cubic = lambda a, b, c, d: lambda t: tuple((1 - t) ** 3 * p + 3 * (1 - t) ** 2 * t * q + 3 * (1 - t) * t * t * r + t ** 3 * s for p, q, r, s in zip(a, b, c, d))     # noqa: E731
            quad = lambda a, b, c: lambda t: tuple((1 - t) ** 2 * p + 2 * (1 - t) * t * q + t * t * r for p, q, r in zip(a, b, c))                                                # noqa: E731
            draw.polygon(line(cubic((10, 30), (15, 0), (40, 0), (45, 30))) + line(cubic((45, 30), (50, 60), (30, 60), (10, 30))), fill="navy")
            draw.polygon(line(quad((60, 40), (70, 0), (80, 40))) + line(quad((80, 40), (90, 80), (95, 40))), fill="orange")
            draw.rounded_rectangle(at((10, 60), (45, 90)), radius=8 * k, fill="teal")
            turned = [(75 + 20 * np.cos(a) * np.cos(0.5) - 8 * np.sin(a) * np.sin(0.5), 70 + 20 * np.cos(a) * np.sin(0.5) + 8 * np.sin(a) * np.cos(0.5)) for a in np.linspace(0, 6.283, 400)]
            draw.polygon(at(*turned), fill="purple")
        body = """<path fill="navy" d="M10 30C15 0 40 0 45 30S30 60 10 30"/><path fill="orange" d="M60 40Q70 0 80 40T95 40z"/>
                  <rect x="10" y="60" width="35" height="30" rx="8" fill="teal"/><ellipse rx="20" ry="8" fill="purple" transform="translate(75,70) rotate(28.6479)"/>"""
        self.like(self.svg(body), self.drawn(wanted), 0.7, 45)

    def test_svg_strokes(self) -> None:
        def wanted(at, draw, k):
            draw.polygon(at((10, 8), (40, 8), (40, 12), (10, 12)), fill="black")
            draw.polygon(at((48, 8), (82, 8), (82, 12), (48, 12)), fill="black")        # квадратные концы
            draw.rounded_rectangle(at((8, 18), (42, 22)), radius=2 * k, fill="black")   # круглые
            for x in (50, 60, 70):
                draw.rectangle(at((x, 18), (x + 6, 22)), fill="black")                  # пунктир
            draw.polygon(at((8, 28), (42, 28), (42, 52), (8, 52)), fill="red")          # острые углы
            draw.polygon(at((12, 32), (38, 32), (38, 48), (12, 48)), fill="yellow")
            draw.rounded_rectangle(at((48, 28), (82, 52)), radius=2 * k, fill="red")    # круглые углы
            draw.rectangle(at((52, 32), (78, 48)), fill="white")
            draw.polygon(at((10, 58), (40, 58), (42, 60), (42, 80), (40, 82), (10, 82), (8, 80), (8, 60)), fill="blue")     # срезанные
            draw.rectangle(at((12, 62), (38, 78)), fill="white")
            draw.ellipse(at((48, 58), (76, 86)), fill="green")
            draw.ellipse(at((52, 62), (72, 82)), fill="white")
        body = """<g stroke="black" stroke-width="4" fill="none"><path d="M10 10H40"/><path d="M50 10H80" stroke-linecap="square"/><line x1="10" y1="20" x2="40" y2="20" stroke-linecap="round"/>
                  <polyline points="50,20 78,20" stroke-dasharray="6 4"/><rect x="10" y="30" width="30" height="20" fill="yellow" stroke="red"/>
                  <rect x="50" y="30" width="30" height="20" stroke="red" stroke-linejoin="round"/><path d="M10 60h30v20h-30z" stroke="blue" stroke-linejoin="bevel"/>
                  <circle cx="62" cy="72" r="12" stroke="green"/></g>"""
        self.like(self.svg(body), self.drawn(wanted), 0.9, 45)

    def test_svg_gradients(self) -> None:
        y, x = (np.mgrid[0:200, 0:200] + 0.5) / 2                                        # середины точек — в числах рисунка
        mix = lambda a, b, t: np.array(a) + (np.array(b) - np.array(a)) * np.clip(t, 0, 1)[..., None]     # noqa: E731
        got = self.svg("""<linearGradient id="a"><stop offset="0" stop-color="red"/><stop offset="100%" stop-color="blue"/></linearGradient>
                          <rect width="100" height="100" fill="url(#a)"/>""")
        self.like(got, Image.fromarray(mix((255, 0, 0), (0, 0, 255), x / 100).round().astype(np.uint8)), 2, 9)
        got = self.svg("""<defs><linearGradient id="z"><stop stop-color="#fff"/><stop offset="1" style="stop-color:black"/></linearGradient>
                          <radialGradient id="a" href="#z" gradientUnits="userSpaceOnUse" cx="50" cy="50" r="40"/></defs><path d="M0 0H100V100H0" fill="url(#a)"/>""")
        self.like(got, Image.fromarray(mix((255,) * 3, (0,) * 3, np.hypot(x - 50, y - 50) / 40).round().astype(np.uint8)), 2, 9)
        got = self.svg("""<linearGradient id="a" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="0" y2="25" spreadMethod="reflect" gradientTransform="translate(0,10)">
                          <stop stop-color="lime"/><stop offset="1" stop-color="lime" stop-opacity="0"/></linearGradient><rect width="100" height="100" fill="url(#a)"/>""")
        t = np.abs((y - 10) / 25 % 2)
        self.like(got, Image.fromarray(mix((0, 255, 0), (255, 255, 255), np.where(t > 1, 2 - t, t)).round().astype(np.uint8)), 2, 9)
        got = self.svg('<rect width="100" height="100" fill="url(#none) red"/>')         # нет такого градиента — запасной цвет
        self.assertTrue((got == (255, 0, 0)).all())

    def test_svg_opacity(self) -> None:
        half = '<rect width="100" height="100" fill="black" %s/>'
        for how in ('opacity=".5"', 'fill-opacity="50%"', 'style="opacity:.5"', 'fill="#00000080"', 'style="fill:rgba(0,0,0,.5)"'):
            with self.subTest(how):
                self.assertLess(np.abs(self.svg(half % how if "fill=" not in how else f'<rect width="100" height="100" {how}/>').mean() - 127.5), 1.5)
        self.assertLess(np.abs(self.svg('<g opacity=".5">' + half % 'opacity=".5"' + "</g>").mean() - 191), 1.5)
        for how in ('display="none"', 'visibility="hidden"', 'fill="none"', 'transform="scale(0)"'):
            self.assertTrue((self.svg(half.replace('fill="black"', "") % how) == 255).all(), how)

    def test_svg_groups(self) -> None:
        """Полупрозрачная группа — одно целое: там, где её фигуры лежат друг на друге, она не темнее."""
        two = '<rect x="10" y="10" width="50" height="50" fill="red" {0}/><rect x="40" y="40" width="50" height="50" fill="red" stroke="red" stroke-width="4" {0}/>'
        got = self.svg('<g opacity=".5">' + two.format("") + "</g>")
        red = got[got[..., 1] < 200]
        self.assertGreater(len(red), 15000)
        self.assertLess(np.abs(red.mean(0) - (255, 127.5, 127.5)).max(), 2)
        self.assertLess(red.std(0).max(), 6)
        self.assertLess(self.svg(two.format('opacity=".5"'))[100, 100][1], 80)           # по отдельности — темнее

    def test_svg_cut(self) -> None:
        def wanted(at, draw, k):
            draw.ellipse(at((10, 10), (50, 50)), fill="blue")
            draw.rectangle(at((60, 10), (75, 40)), fill="lime")
            draw.rectangle(at((10, 60), (40, 90)), fill="black")
            draw.rectangle(at((20, 70), (30, 80)), fill="white")
        body = """<defs><clipPath id="c"><circle cx="30" cy="30" r="20"/></clipPath><rect id="r" width="15" height="100"/>
                  <clipPath id="u" clip-path="url(#v)"><use href="#r" x="60"/></clipPath><clipPath id="v" clipPathUnits="objectBoundingBox"><rect y=".1" width="1" height=".3"/></clipPath>
                  <clipPath id="e" transform="translate(10,60)"><path clip-rule="evenodd" d="M0 0h30v30h-30zM10 10h10v10h-10z"/></clipPath></defs>
                  <g clip-path="url(#c)"><path d="M0 0H100V100H0z" fill="blue"/></g><rect style="clip-path:url(#u)" width="100" height="100" fill="lime"/>
                  <g clip-path="url(#e)"><g clip-path="url(#none)"><rect y="50" width="60" height="50"/></g></g>"""
        self.like(self.svg(body), self.drawn(wanted), 0.7, 45)

    def test_svg_mask(self) -> None:
        got = self.svg("""<linearGradient id="g"><stop stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient>
                          <mask id="m"><rect width="100" height="100" fill="url(#g)"/></mask><mask id="a" style="mask-type:alpha"><rect width="100" height="50" opacity=".5"/></mask>
                          <g mask="url(#m)"><rect width="100" height="50" fill="red"/></g><rect y="50" width="100" height="50" mask="url(#a)"/><rect width="100" height="20" mask="url(#a)"/>""")
        x = np.broadcast_to((np.arange(200) + 0.5) / 200, (60, 200))
        want = np.stack([np.full_like(x, 255), 255 - 255 * x, 255 - 255 * x], -1).round().astype(np.uint8)
        self.like(got[40:100], Image.fromarray(want), 2.5, 9)
        self.assertTrue((got[100:] == 255).all())                                       # маска здесь пуста
        self.assertLess(np.abs(got[:40, 100:].mean((0, 1)) - np.array([127, 32, 32])).max(), 3)

    def test_svg_sizes(self) -> None:
        red = '<rect width="100%" height="100%" fill="red"/>'
        for head, size in (('width="40" height="30"', (40, 30)), ('viewBox="0 0 50 20"', (50, 20)), ("", (300, 150)), ('width="1in" height="10mm"', (96, 38)), ('width="80" viewBox="0 0 10 20"', (80, 160))):
            with self.subTest(head):
                got = self.svg(red, head, (0, 0))
                self.assertEqual(got.shape, (size[1], size[0], 3))
                self.assertEqual(self.source, size)
                self.assertTrue((got[1:-1, 1:-1] == (255, 0, 0)).all())
        self.assertEqual(self.svg(red, 'width="40" height="30"', (400, 400)).shape, (300, 400, 3))        # растёт: точек в нём нет
        disk = '<circle cx="20" cy="20" r="10" fill="blue"/>'
        got = self.svg(disk, 'viewBox="0 0 40 40"', (1280, 720), COVER)                  # на весь экран, лишнее обрезано поровну
        y, x = np.mgrid[0:720, 0:1280]
        away = np.hypot(x + 0.5 - 640, y + 0.5 - 360)
        self.assertTrue((got[away < 319] == (0, 0, 255)).all())
        self.assertTrue((got[away > 321] == 255).all())
        # Поля: картинка другой формы, чем её место, — посередине или прижата.
        for how, left in (("", 50), ('preserveAspectRatio="xMinYMid meet"', 0), ('preserveAspectRatio="xMaxYMax"', 100)):
            got = self.svg(red, f'width="200" height="100" viewBox="0 0 10 10" {how}', (0, 0))
            self.assertEqual([int(np.flatnonzero(got[50, :, 1] == 0)[k]) for k in (0, -1)], [left, left + 99])

    def test_svg_refusals(self) -> None:
        self.refuse("BAD_VALUE", b"<html><body><svg></svg></body></html>")
        self.refuse("BAD_VALUE", b"<?xml version='1.0'?><note>text</note>")
        # Копии внутри копий: сотня байтов, миллиарды фигур.
        body = "<g id='a0'><path d='M0 0h1v1z'/></g>" + "".join(f"<g id='a{n}'>" + f"<use href='#a{n - 1}'/>" * 40 + "</g>" for n in range(1, 8)) + "<use href='#a7'/>"
        self.refuse("TOO_BIG", f"<svg xmlns='http://www.w3.org/2000/svg'>{body}</svg>".encode())
        self.svg("<g id='a'><use href='#a'/></g>")                                       # сам в себе
        self.svg("<mask id='a'><rect width='9' height='9' mask='url(#a)'/></mask><rect width='9' height='9' mask='url(#a)'/>")
        self.svg("<clipPath id='a' clip-path='url(#a)'><use href='#b'/><use id='b' href='#b'/></clipPath><rect width='9' height='9' clip-path='url(#a)'/>")
        self.refuse("TOO_BIG", ("<svg xmlns='http://www.w3.org/2000/svg'>" + "<g opacity='.9'>" * 100).encode())
        self.svg("<g>" * 50000)                                                          # глубже любого стека

    # ---- Размеры и отказы ----

    def test_sizes(self) -> None:
        data = saved(photo(400, 200), "PNG")
        self.assertEqual(self.open(data, (100, 100)).shape, (50, 100, 3))               # поместить целиком
        self.assertEqual(self.open(data, (1000, 1000)).shape, (200, 400, 3))            # маленькая остаётся маленькой
        self.assertEqual(self.open(data, (1280, 720), COVER).shape, (720, 1280, 3))
        dot = saved(Image.new("RGB", (1, 1), (255, 255, 255)), "PNG")
        self.assertTrue((self.open(dot, (1280, 720), COVER) == 255).all())              # белое остаётся белым
        dot = saved(Image.new("RGB", (5, 5), (0, 0, 0)), "PNG")
        self.assertTrue((self.open(dot, (64, 64), COVER) == 0).all())                   # чёрное — чёрным
        strip = saved(Image.new("RGB", (3000, 2), (255, 0, 0)), "PNG")
        self.assertTrue((self.open(strip, (100, 100))[..., 0] == 255).all())

    def test_refusals(self) -> None:
        self.refuse("BAD_VALUE", b"")
        self.refuse("BAD_VALUE", b"just a text, not a picture")
        self.refuse("BAD_VALUE", b"\xFF\xD8\xFF\xD9")
        self.refuse("BAD_VALUE", b"\x89PNG\r\n\x1a\n")
        huge = bytearray(saved(photo(64, 64), "JPEG", progressive=True))
        at = huge.index(b"\xFF\xC2") + 5
        huge[at:at + 4] = b"\xFF\xFF\xFF\xFF"
        self.refuse("TOO_BIG", bytes(huge))
        with self.assertRaises(OsError):
            self.app.call(self.link, ABI["PICTURE_OPEN"], data=b"/evo/none")
        stranger = Client("stranger", host.PROGRAM)
        self.addCleanup(stranger.stop)
        with self.assertRaises(OsError) as caught:
            stranger.call(stranger.open("picture"), ABI["PICTURE_OPEN"], data=b"/evo/x")
        self.assertEqual(host.ERRORS[caught.exception.status], "OS_E_DENIED")

    def test_spoiled(self) -> None:
        """Испорченные файлы: служба или отказывает, или что-то показывает, но живёт."""
        chance = random.Random(5)
        small = photo(120, 90)
        samples = [saved(small, "JPEG"), saved(small, "JPEG", progressive=True), saved(small, "JPEG", restart_marker_blocks=4), saved(small, "PNG"), saved(small.quantize(16), "PNG"), saved(small, "WEBP"),
                   saved(small, "WEBP", lossless=True), saved(photo(120, 90, "RGBA"), "WEBP"),
                   saved(small.quantize(64), "GIF"), saved(small.quantize(16), "BMP"), saved(small, "BMP"), SVG.encode()]
        shown = 0
        for number in range(720):
            data = bytearray(samples[number % len(samples)])
            for _ in range(chance.choice((1, 2, 5, 30))):
                data[chance.randrange(len(data))] = chance.randrange(256)
            if chance.random() < 0.2:
                del data[chance.randrange(len(data)):]
            try:
                self.open(bytes(data), chance.choice(((0, 0), (64, 48))), chance.choice((INSIDE, COVER)))
                shown += 1
            except OsError as error:
                self.assertIn(host.ERRORS[error.status], ("OS_E_BAD_VALUE", "OS_E_TOO_BIG"))
        self.assertGreater(shown, 200)
        self.like(self.open(samples[0]), Image.open(io.BytesIO(samples[0])), 3)

    def test_memory_returns(self) -> None:
        data = saved(photo(640, 480), "JPEG")
        self.open(data)
        before = self.pictures.memory()
        for _ in range(3):
            self.open(data)
        self.assertEqual(self.pictures.memory(), before)
        self.files.files["/evo/x"] = data
        for _ in range(ABI["PICTURE_LIMIT"]):
            self.app.call(self.link, ABI["PICTURE_OPEN"], data=b"/evo/x")
        with self.assertRaises(OsError):
            self.app.call(self.link, ABI["PICTURE_OPEN"], data=b"/evo/x")
        self.app.close(self.link)                                                       # клиент ушёл — его картинок больше нет
        self.link = self.app.open("picture")
        self.open(data)


if __name__ == "__main__":
    unittest.main()
