"""Файлы программ Evo для проверок: SPG, hobeta, TRD и SCL. Написано по описаниям форматов, без кода службы."""
import random
import struct

PAGE = 16384


def noise(size: int, seed: int = 1) -> bytes:
    return random.Random(seed * 1000003 + size).randbytes(size)


def spg(blocks, title: bytes = b"TEST", start: int = 0x8000, stack: int = 0x5FFF, resident: int = 0x5B00, page3: int = 0, clock: int = 1, version: int = 0x10,
        last: bool = True) -> bytes:
    """blocks — (страница, место в ней, данные[, упаковка])."""
    head = bytearray(1024)
    head[:32] = title.ljust(32)
    head[0x20:0x2C] = b"SpectrumProg"
    head[0x2C] = version
    struct.pack_into("<HHBB", head, 0x30, start, stack, page3, clock | 4)
    struct.pack_into("<H", head, 0x38, resident)
    body = b""
    for i, (page, offset, data, *pack) in enumerate(blocks):
        sectors = -(-len(data) // 512)
        head[0x100 + 3 * i:0x103 + 3 * i] = bytes([offset // 512 | (0x80 if last and i == len(blocks) - 1 else 0), sectors - 1 | (pack[0] if pack else 0) << 6, page])
        body += data.ljust(sectors * 512, b"\0")
    return bytes(head) + body


def hobeta(start: int, code: bytes, length: int | None = None, name: bytes = b"game    ") -> bytes:
    length = len(code) if length is None else length
    head = name + b"C" + struct.pack("<HH", start, length) + bytes([0, (len(code) + 255) // 256 & 0xFF])
    return head + struct.pack("<H", (105 + 257 * sum(head)) & 0xFFFF) + code


def trd(size: int = 640 * 1024, label: bytes = b"MYGAME", seed: int = 1) -> bytes:
    """Дискета: каталог пустой, остальное — узнаваемые байты."""
    disk = bytearray(noise(size, seed))
    disk[:0x900] = bytes(0x900)
    info = 0x800
    disk[info + 0xE1:info + 0xE5] = bytes([0, 1, 0x16, 0])
    disk[info + 0xE7] = 0x10
    disk[info + 0xF5:info + 0xFD] = label.ljust(8)
    return bytes(disk)


def scl(files, seed: int = 1, count: int | None = None) -> bytes:
    """files — (имя 8 байтов, секторов по 256)."""
    heads = b"".join(name + b"C" + struct.pack("<HH", 0x6000 + i, max(sectors * 256 - 7, 0)) + bytes([sectors]) for i, (name, sectors) in enumerate(files))
    body = b"SINCLAIR" + bytes([len(files) if count is None else count]) + heads + noise(sum(s for _, s in files) * 256, seed)
    return body + struct.pack("<I", sum(body) & 0xFFFFFFFF)


def catalog(file: bytes) -> bytes:
    """Дорожка 0 дискеты из SCL — по описанию TR-DOS и поведению WC: файлы друг за другом с дорожки 1; за последним — 0, а на месте его первого
    сектора WC успевает записать начало свободного места."""
    files, out = file[8], bytearray(0x900)
    free, used, deleted = 16, 0, 0
    for i in range(files):
        head = file[9 + 14 * i:23 + 14 * i]
        out[16 * i:16 * i + 16] = head + bytes([free % 16, free // 16])
        free += head[13]
        used += head[13]
        deleted += head[0] == 1
    out[16 * files + 14:16 * files + 16] = bytes([free % 16, free // 16])
    out[16 * files] = 0
    info = 0x800
    out[info + 0xE1:info + 0xE3] = bytes([free % 16, free // 16])
    out[info + 0xE4] = files
    if used <= 2544:
        out[info + 0xE5:info + 0xE7] = struct.pack("<H", 2544 - used)
    out[info + 0xE7] = 0x10
    out[info + 0xEA:info + 0xF3] = b" " * 9
    out[info + 0xF4] = deleted
    return bytes(out)
