"""Архивы 7z для проверок. Сжимает их Python (модуль lzma), а оглавление и BCJ2 — здесь: готового упаковщика 7z в нём нет."""
import lzma
import struct
import zlib

FOLDER, LINK = "folder", "link"                                                         # вместо содержимого — папка; («link», путь) — ссылка


def number(value: int) -> bytes:
    """Число 7z: сколько единиц в начале первого байта, столько байтов следом."""
    for more in range(8):
        if value < 1 << 7 * (more + 1):
            return bytes([0xFF00 >> more & 0xFF | value >> 8 * more]) + (value & (1 << 8 * more) - 1).to_bytes(more, "little")
    return b"\xFF" + value.to_bytes(8, "little")


def bits(flags) -> bytes:
    out = bytearray((len(flags) + 7) // 8)
    for i, flag in enumerate(flags):
        out[i // 8] |= bool(flag) << 7 - i % 8
    return bytes(out)


class Range:
    """Пишет ответы «да» и «нет» одним длинным числом — так же, как LZMA."""

    def __init__(self) -> None:
        self.low, self.range, self.cache, self.wait, self.out = 0, 0xFFFFFFFF, 0, 1, bytearray()

    def shift(self) -> None:
        if self.low < 0xFF000000 or self.low > 0xFFFFFFFF:
            carry = self.low >> 32
            while self.wait:
                self.out.append(self.cache + carry & 0xFF)
                self.cache, self.wait = 0xFF, self.wait - 1
            self.cache = self.low >> 24 & 0xFF
        self.wait += 1
        self.low = (self.low & 0x00FFFFFF) << 8

    def bit(self, shares: list, at: int, yes: bool) -> None:
        border = (self.range >> 11) * shares[at]
        if yes:
            self.low, self.range = self.low + border, self.range - border
            shares[at] -= shares[at] >> 5
        else:
            self.range = border
            shares[at] += 2048 - shares[at] >> 5
        while self.range < 1 << 24:
            self.range = self.range << 8 & 0xFFFFFFFF
            self.shift()

    def end(self) -> bytes:
        for _ in range(5):
            self.shift()
        return bytes(self.out)


def joined(data: bytes) -> tuple[bytes, bytes, bytes, bytes]:
    """BCJ2: программа без чисел, числа CALL, числа JMP и ответы, где число вынуто."""
    main, calls, jumps, answers, shares = bytearray(), bytearray(), bytearray(), Range(), [1024] * 258
    at = last = 0
    while at < len(data):
        byte = data[at]
        main.append(byte)
        at += 1
        if byte & 0xFE == 0xE8 or last == 0x0F and byte & 0xF0 == 0x80:
            which = last if byte == 0xE8 else 256 if byte == 0xE9 else 257
            number, = struct.unpack_from("<I", data, at) if at + 4 <= len(data) else (0x55000000,)
            yes = number >> 24 in (0, 255)
            answers.bit(shares, which, yes)
            if yes:
                (calls if byte == 0xE8 else jumps).extend((number + at + 4 & 0xFFFFFFFF).to_bytes(4, "big"))
                at += 4
                byte = data[at - 1]
        last = byte
    return bytes(main), bytes(calls), bytes(jumps), answers.end()


def squeezed(data: bytes, two: bool = False, before=(), **more) -> tuple[bytes, bytes]:
    """Сжатое и описание способа: байт длины с признаком настроек, номер, настройки."""
    how = {"dict_size": 1 << 20, "lc": 3, "lp": 0, "pb": 2} | more
    out = lzma.compress(data, lzma.FORMAT_RAW, filters=[*before, {"id": lzma.FILTER_LZMA2 if two else lzma.FILTER_LZMA1, **how}])
    if two:
        size = next(step for step in range(41) if (2 | step & 1) << step // 2 + 11 >= how["dict_size"])
        return out, b"\x21\x21" + bytes([1, size])
    return out, b"\x23\x03\x01\x01\x05" + bytes([(how["pb"] * 5 + how["lp"]) * 9 + how["lc"]]) + struct.pack("<I", how["dict_size"])


def bundle(data: bytes, way: str, **more) -> tuple[list[bytes], bytes, list[int]]:
    """Связка: её куски в файле, описание преобразований и размеры на выходе каждого."""
    size = len(data)
    if way == "copy":
        return [data], b"\x01\x01\x00", [size]
    if way in ("lzma", "lzma2"):
        out, how = squeezed(data, way == "lzma2", **more)
        return [out], b"\x01" + how, [size]
    if way in ("delta", "x86"):
        distance = more.pop("distance", 3)
        before, how = ([{"id": lzma.FILTER_DELTA, "dist": distance}], b"\x21\x03\x01" + bytes([distance - 1])) if way == "delta" else ([{"id": lzma.FILTER_X86}], b"\x04\x03\x03\x01\x03")
        out, inner = squeezed(data, before=before, **more)
        return [out], b"\x02" + how + inner + b"\x00\x01", [size, size]                 # вход первого берёт из второго
    if way == "joined":
        *parts, answers = joined(data)
        packed = [squeezed(part, **more) for part in parts]
        how = b"\x04" + b"\x14\x03\x03\x01\x1B\x04\x01" + b"".join(how for _, how in packed)
        return [out for out, _ in packed] + [answers], how + b"\x00\x01\x01\x02\x02\x03" + b"\x04\x05\x06\x03", [size, *map(len, parts)]
    if way == "locked":
        return [data], b"\x01\x24\x06\xF1\x07\x01\x01\x00", [size]
    return [data], b"\x01\x03\x04\x01\x08", [size]                                      # Deflate: модуль его не знает


def streams(start: int, bundles: list, parts: list | None) -> bytes:
    """Связки, каждая — ответ `bundle` и сумма; `parts` — содержимое файлов каждой."""
    packed = [piece for pieces, *_ in bundles for piece in pieces]
    out = b"\x06" + number(start) + number(len(packed)) + b"\x09" + b"".join(number(len(piece)) for piece in packed) + b"\x00"
    out += b"\x07\x0B" + number(len(bundles)) + b"\x00" + b"".join(how for _, how, *_ in bundles) + b"\x0C" + b"".join(number(size) for *_, sizes, _ in bundles for size in sizes)
    if parts is None:
        return out + b"\x0A\x01" + b"".join(struct.pack("<I", crc) for *_, crc in bundles) + b"\x00\x00"
    out += b"\x00\x08\x0D" + b"".join(number(len(files)) for files in parts)
    if any(len(files) > 1 for files in parts):
        out += b"\x09" + b"".join(number(len(data)) for files in parts for data in files[:-1])
    return out + b"\x0A\x01" + b"".join(struct.pack("<I", zlib.crc32(data)) for files in parts for data in files) + b"\x00\x00"


def sevened(files: dict, way: str = "lzma2", each: int = 0, plain: bool = False, when: int = 0, **more) -> bytes:
    """Архив. `each` — сколько файлов в связке, 0 — все вместе; `plain` — оглавление не сжато."""
    whole = {name: data[1].encode() if isinstance(data, tuple) else data for name, data in files.items()}
    full = [data for data in whole.values() if data and data is not FOLDER]
    parts = [full[at:at + each] for at in range(0, len(full), each)] if each else [full] if full else []
    bundles = [(*bundle(b"".join(part), way, **more), 0) for part in parts]
    body = b"".join(piece for pieces, *_ in bundles for piece in pieces)
    hollow = [data is FOLDER or not data for data in whole.values()]
    marks = [0x10 if data is FOLDER else 0o120777 << 16 | 0x8000 if isinstance(data, tuple) else 0x20 for data in files.values()]
    count, names = len(files), b"\x00" + b"".join(name.encode("utf-16-le") + b"\0\0" for name in files)
    piece = lambda kind, data: bytes([kind]) + number(len(data)) + data                  # noqa: E731
    head = b"\x01" + (b"\x04" + streams(0, bundles, parts) if bundles else b"") + b"\x05" + number(count)
    if any(hollow):
        head += piece(14, bits(hollow)) + piece(15, bits([data is not FOLDER for data, empty in zip(whole.values(), hollow) if empty]))
    head += piece(25, bytes(3)) + piece(17, names)
    if when:
        head += piece(20, b"\x01\x00" + struct.pack("<Q", (when + 11_644_473_600) * 10_000_000 + 1) * count)
    head += piece(21, b"\x01\x00" + b"".join(struct.pack("<I", mark) for mark in marks)) + b"\x00\x00"
    if not plain:
        packed = bundle(head, "lzma")
        head, body = b"\x17" + streams(len(body), [(*packed, zlib.crc32(head))], None), body + packed[0][0]
    start = struct.pack("<QQI", len(body), len(head), zlib.crc32(head))
    return b"7z\xBC\xAF\x27\x1C\x00\x04" + struct.pack("<I", zlib.crc32(start)) + start + body + head
