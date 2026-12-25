"""Образы дисков FAT12, FAT16, FAT32 и exFAT: сделать и проверить.

Написано по описаниям Microsoft (fatgen103, exFAT specification) и ничего не берёт из FatFs: иначе ошибка FatFs
проверялась бы ею же самой.

make(вид, дерево, …) собирает том. Дерево — словарь: имя → bytes (файл), словарь (папка) или File с подробностями.
check(том) читает том и ищет всё, что нашла бы программа проверки диска: перекрёстные и рваные цепочки, неверные суммы,
потерянные кластеры, расхождение двух таблиц FAT.
"""
import random
import struct
from dataclasses import dataclass, field

READ_ONLY, HIDDEN, SYSTEM, LABEL, FOLDER, ARCHIVE = 1, 2, 4, 8, 16, 32
TIME = (2026, 10, 5, 12, 34, 56)                        # когда «изменены» файлы образов


@dataclass
class File:
    data: bytes = b""
    attributes: int = ARCHIVE
    short: bytes | None = None                          # только имя 8.3, без длинного: 11 байтов в CP866
    lower: int = 0                                      # признаки Windows NT: 8 — имя, 16 — расширение малыми буквами
    time: tuple = TIME
    valid: int | None = None                            # exFAT: сколько байтов записано на самом деле
    tree: dict | None = None                            # папка с подробностями
    size: int | None = None                             # exFAT: размер, если он больше data


@dataclass
class Found:
    folder: bool
    data: bytes
    attributes: int
    time: tuple
    short: bytes = b""
    clusters: list = field(default_factory=list)


@dataclass
class Report:
    kind: str
    tree: dict                                          # путь → Found
    errors: list
    lost: int                                           # занятых кластеров, которые никому не принадлежат
    free: int
    label: str = ""

    def files(self) -> dict:
        return {path: found.data for path, found in self.tree.items() if not found.folder}

    def paths(self) -> set:
        return set(self.tree)


def fat_time(t: tuple) -> tuple[int, int]:
    return (t[0] - 1980) << 9 | t[1] << 5 | t[2], t[3] << 11 | t[4] << 5 | t[5] // 2


def from_fat_time(date: int, time: int) -> tuple:
    return 1980 + (date >> 9), date >> 5 & 15, date & 31, time >> 11, time >> 5 & 63, (time & 31) * 2


def short_sum(name: bytes) -> int:
    total = 0
    for byte in name:
        total = ((total & 1) << 7 | total >> 1) + byte & 0xFF
    return total


class Space:
    """Выдача кластеров: подряд или вразброс."""

    def __init__(self, clusters: int, scatter: int | None) -> None:
        self.free = list(range(2, clusters + 2))
        if scatter is not None:
            random.Random(scatter).shuffle(self.free)
        self.at = 0

    def take(self, count: int) -> list[int]:
        out = self.free[self.at:self.at + count]
        if len(out) < count:
            raise ValueError("образ мал")
        self.at += count
        return out


# ---- Сборка FAT ----

def _entry(name: bytes, attributes: int, lower: int, time: tuple, cluster: int, size: int) -> bytes:
    date, clock = fat_time(time)
    return struct.pack("<11sBBBHHHHHHHI", name, attributes, lower, 0, clock, date, date, cluster >> 16, clock, date, cluster & 0xFFFF, size)


def _short_for(name: str, used: set) -> bytes:
    stem, _, extension = name.rpartition(".") if "." in name[1:] else (name, "", "")
    clean = lambda text: bytes(b for b in text.upper().encode("cp866", "replace") if b not in b' .+,;=[]*?<>|"/\\:')  # noqa: E731
    stem, extension = clean(stem) or b"X", clean(extension)[:3]
    for number in range(1, 1000000):
        tail = b"~%d" % number
        short = stem[:8 - len(tail)].ljust(0) + tail
        candidate = short.ljust(8) + extension.ljust(3)
        if candidate not in used:
            return candidate
    raise ValueError(name)


def _is_short(name: str) -> bool:
    import re
    return re.fullmatch(r"[A-Z0-9_\-!#$%&'()@^`{}~]{1,8}(\.[A-Z0-9_\-!#$%&'()@^`{}~]{1,3})?", name) is not None


def _fat_records(name: str, item: File, used: set, cluster: int) -> bytes:
    if item.short is not None:
        short, records = item.short, b""
    elif _is_short(name):
        stem, _, extension = name.partition(".")
        short, records = stem.encode().ljust(8) + extension.encode().ljust(3), b""
    else:
        short = _short_for(name, used)
        text = name.encode("utf-16-le")
        text += b"\0\0" if len(text) % 26 else b""
        text = text.ljust((len(text) + 25) // 26 * 26, b"\xff")
        parts = [text[i:i + 26] for i in range(0, len(text), 26)]
        records = b""
        for index in range(len(parts), 0, -1):
            p = parts[index - 1]
            records += struct.pack("<B10sBBB12sH4s", index | (0x40 if index == len(parts) else 0), p[:10], 15, 0, short_sum(short), p[10:22], 0, p[22:])
    used.add(short)
    folder = item.tree is not None
    return records + _entry(short, item.attributes | (FOLDER if folder else 0), item.lower, item.time, cluster, 0 if folder else len(item.data))


def _normal(tree: dict) -> dict:
    out = {}
    for name, item in tree.items():
        if isinstance(item, dict):
            item = File(tree=item, attributes=0)
        elif isinstance(item, (bytes, bytearray)):
            item = File(bytes(item))
        out[name] = item
    return out


def make(kind: str, tree: dict | None = None, blocks: int = 0, cluster: int = 0, block_size: int = 512, label: str = "", scatter: int | None = None,
         fats: int = 2, hidden: int = 0, dirty: bool = False, free_count: int | None = None, kept: int = 0, small_fat32: bool = False) -> bytes:
    """Том целиком. blocks — его размер, cluster — блоков в кластере, scatter — раскидать кластеры (число — вариант).
    kept — у exFAT вернуть только столько первых блоков: дальше одни нули."""
    if kind == "exfat":
        return _make_exfat(_normal(tree or {}), blocks or 32768, cluster or 8, block_size, label, scatter, hidden, dirty, kept)
    blocks = blocks or {"fat12": 2880, "fat16": 32768, "fat32": 80000}[kind]
    cluster = cluster or 1
    root_entries = {"fat12": 224, "fat16": 512, "fat32": 0}[kind]
    if root_entries:
        root_entries = -(-root_entries * 32 // block_size) * block_size // 32
    reserved, bits = (32, 32) if kind == "fat32" else (1, int(kind[3:]))
    root_blocks = root_entries * 32 // block_size
    fat_blocks = 1
    while True:
        clusters = (blocks - reserved - fats * fat_blocks - root_blocks) // cluster
        need = -(-((clusters + 2) * bits + 7 >> 3) // block_size)
        if need <= fat_blocks:
            break
        fat_blocks = need
    limits = {"fat12": (1, 4085), "fat16": (4085, 65525), "fat32": (65525, 0x0FFFFFF5)}[kind]
    if not (1 if small_fat32 else limits[0]) <= clusters < limits[1]:
        raise ValueError(f"{kind}: кластеров {clusters}")
    data_at = reserved + fats * fat_blocks + root_blocks
    size = cluster * block_size
    table = [0] * (clusters + 2)
    end = (1 << min(bits, 28)) - 1
    table[0], table[1] = end & ~0xFF | 0xF8, end
    if dirty and bits > 12:
        table[1] &= ~(0x08000000 if bits == 32 else 0x8000)
    space = Space(clusters, scatter)
    image = bytearray(blocks * block_size)

    def store(data: bytes, chain: list) -> int:
        for index, number in enumerate(chain):
            at = (data_at + (number - 2) * cluster) * block_size
            image[at:at + size] = data[index * size:(index + 1) * size].ljust(size, b"\0")
            table[number] = chain[index + 1] if index + 1 < len(chain) else end
        return chain[0] if chain else 0

    def folder(items: dict, parent: int | None, own: int) -> bytes:
        used, records = set(), b""
        if parent is not None:
            records = _entry(b".".ljust(11), FOLDER, 0, TIME, own, 0) + _entry(b"..".ljust(11), FOLDER, 0, TIME, parent, 0)
        elif label:
            records = _entry(label.upper().encode("cp866").ljust(11), LABEL, 0, TIME, 0, 0)
        for name, item in items.items():
            if item.tree is not None:
                inner = _normal(item.tree)
                first = space.take(1)[0]                # цепочку продолжим, когда узнаем длину
                body = folder(inner, 0 if own == root else own, first)
                store(body, [first] + space.take(max(-(-len(body) // size), 1) - 1))
            else:
                first = store(item.data, space.take(-(-len(item.data) // size)))
            records += _fat_records(name, item, used, first)
        return records

    root = 0
    if kind == "fat32":
        root = space.take(1)[0]
        body = folder(_normal(tree or {}), None, root)
        store(body, [root] + space.take(max(-(-len(body) // size), 1) - 1))
    else:
        body = folder(_normal(tree or {}), None, 0)
        if len(body) > root_blocks * block_size:
            raise ValueError("корень мал")
        at = (data_at - root_blocks) * block_size
        image[at:at + len(body)] = body
    boot = bytearray(block_size)
    small = blocks if blocks < 65536 and kind != "fat32" else 0
    boot[:36] = struct.pack("<3s8sHBHBHHBHHHII", b"\xEB\x58\x90", b"MSDOS5.0", block_size, cluster, reserved, fats, root_entries, small, 0xF8,
                            0 if kind == "fat32" else fat_blocks, 63, 255, hidden, 0 if small else blocks)
    text = (label or "NO NAME").upper().encode("cp866").ljust(11)
    if kind == "fat32":
        boot[36:90] = struct.pack("<IHHIHH12sBBBI11s8s", fat_blocks, 0, 0, root, 1, 6, b"", 0x80, 0, 0x29, 0x12345678, text, b"FAT32   ")
        info = bytearray(block_size)
        info[0:4], info[484:488], info[508:512] = b"RRaA", b"rrAa", b"\0\0\x55\xAA"
        free = table.count(0) if free_count is None else free_count
        info[488:496] = struct.pack("<II", free, 2)
        image[block_size:2 * block_size] = image[7 * block_size:8 * block_size] = info
    else:
        boot[36:62] = struct.pack("<BBBI11s8s", 0x80, 0, 0x29, 0x12345678, text, kind.upper().encode().ljust(8))
    boot[510:512] = b"\x55\xAA"
    image[:block_size] = boot
    if kind == "fat32":
        image[6 * block_size:7 * block_size] = boot
    raw = _pack_table(table, bits)
    for copy in range(fats):
        at = (reserved + copy * fat_blocks) * block_size
        image[at:at + len(raw)] = raw
    return bytes(image)


def _pack_table(table: list, bits: int) -> bytes:
    if bits == 32:
        return struct.pack(f"<{len(table)}I", *table)
    if bits == 16:
        return struct.pack(f"<{len(table)}H", *table)
    raw = bytearray((len(table) * 3 + 1) // 2)
    for index, value in enumerate(table):
        at = index * 3 // 2
        if index & 1:
            raw[at] |= (value & 15) << 4
            raw[at + 1] = value >> 4
        else:
            raw[at] = value & 255
            raw[at + 1] |= value >> 8
    return bytes(raw)


# ---- Сборка exFAT ----

def _upcase_table() -> bytes:
    """Таблица больших букв, сжатая: 0xFFFF и число — столько букв подряд сами себе большие."""
    import unicodedata
    out, index = [], 0
    up = []
    for code in range(0x10000):
        upper = chr(code).upper() if not 0xD800 <= code < 0xE000 else chr(code)
        up.append(ord(upper) if len(upper) == 1 and ord(upper) < 0x10000 and unicodedata.category(chr(code)) != "Cs" else code)
    while index < 0x10000:
        run = 0
        while index + run < 0x10000 and up[index + run] == index + run:
            run += 1
        if run > 2:
            run = min(run, 0xFFFF)
            out += [0xFFFF, run]
            index += run
        else:
            out.append(up[index])
            index += 1
    return struct.pack(f"<{len(out)}H", *out)


UPCASE = _upcase_table()


def sum32(data: bytes, skip=()) -> int:
    total = 0
    for index, byte in enumerate(data):
        if index not in skip:
            total = (((total & 1) << 31 | total >> 1) + byte) & 0xFFFFFFFF
    return total


def sum16(data: bytes) -> int:                          # сумма набора записей; байты 2 и 3 — сама сумма
    total = 0
    for index, byte in enumerate(data):
        if index not in (2, 3):
            total = (((total & 1) << 15 | total >> 1) + byte) & 0xFFFF
    return total


def name_hash(name: str) -> int:
    total = 0
    for byte in "".join(c.upper() if len(c.upper()) == 1 else c for c in name).encode("utf-16-le"):
        total = (((total & 1) << 15 | total >> 1) + byte) & 0xFFFF
    return total


def _exfat_set(name: str, item: File, first: int, contiguous: bool, size: int, valid: int) -> bytes:
    date, clock = fat_time(item.time)
    text = name.encode("utf-16-le")
    letters = len(text) // 2
    parts = [text[i:i + 30].ljust(30, b"\0") for i in range(0, len(text), 30)]
    stamp = clock | date << 16
    head = struct.pack("<BBHHHIIIBBBBB7s", 0x85, 1 + len(parts), 0, item.attributes | (FOLDER if item.tree is not None else 0), 0, stamp, stamp, stamp, 0, 0, 0x80, 0x80, 0x80, b"")
    flags = 1 | (2 if contiguous and size else 0)
    stream = struct.pack("<BBBBHHQIIQ", 0xC0, flags, 0, letters, name_hash(name), 0, valid, 0, first, size)
    records = bytearray(head + stream + b"".join(b"\xC1\0" + part for part in parts))
    records[2:4] = struct.pack("<H", sum16(records))
    return bytes(records)


def _make_exfat(tree: dict, blocks: int, cluster: int, block_size: int, label: str, scatter: int | None, hidden: int, dirty: bool, kept: int) -> bytes:
    size, fat_at = cluster * block_size, 128 * 512 // block_size if block_size == 512 else 24
    clusters = (blocks - fat_at) // cluster
    while True:
        fat_blocks = -(-(clusters + 2) * 4 // block_size)
        heap = -(-(fat_at + fat_blocks) // cluster) * cluster
        fitting = (blocks - heap) // cluster
        if fitting >= clusters:
            break
        clusters = fitting
    space = Space(clusters, scatter)
    table = [0] * (clusters + 2)
    table[0], table[1] = 0xFFFFFFF8, 0xFFFFFFFF
    used: set[int] = set()
    image = bytearray((kept or blocks) * block_size)

    def place(count: int) -> tuple[list, bool]:
        chain = space.take(count)
        used.update(chain)
        return chain, all(b == a + 1 for a, b in zip(chain, chain[1:]))

    def store(data: bytes, chain: list, linked: bool) -> int:
        for index, number in enumerate(chain):
            at = (heap + (number - 2) * cluster) * block_size
            if index * size < len(data):
                image[at:at + size] = data[index * size:(index + 1) * size].ljust(size, b"\0")
            if linked:
                table[number] = chain[index + 1] if index + 1 < len(chain) else 0xFFFFFFFF
        return chain[0] if chain else 0

    straight = Space(clusters, None)                    # битовую карту FatFs ждёт подряд — так её и пишет Windows
    bitmap_bytes = -(-clusters // 8)
    bitmap_chain = straight.take(max(-(-bitmap_bytes // size), 1))
    used.update(bitmap_chain)
    space.free = [c for c in space.free if c not in used]

    def folder(items: dict, top: bytes) -> bytes:
        records = top
        for name, item in items.items():
            if item.tree is not None:
                body = folder(_normal(item.tree), b"")
                length = max(-(-len(body) // size), 1) * size
                chain, contiguous = place(length // size)
                store(body, chain, not contiguous)
                records += _exfat_set(name, item, chain[0], contiguous, length, length)
            else:
                length = len(item.data) if item.size is None else item.size
                chain, contiguous = place(-(-length // size))
                first = store(item.data, chain, not contiguous)
                records += _exfat_set(name, item, first, contiguous, length, length if item.valid is None else item.valid)
        return records

    root_first = place(1)[0]                            # корень — раньше файлов: длинный файл мог бы отодвинуть его за kept
    upcase_chain, _ = place(-(-len(UPCASE) // size))
    text = label.encode("utf-16-le")
    top = struct.pack("<BB22s8s", 0x83 if label else 0x03, len(text) // 2, text, b"")
    top += struct.pack("<BB18sIQ", 0x81, 0, b"", bitmap_chain[0], bitmap_bytes)
    top += struct.pack("<BB2sI12sIQ", 0x82, 0, b"", sum32(UPCASE), b"", upcase_chain[0], len(UPCASE))
    body = folder(tree, top)
    root_chain = root_first + place(-(-(len(body) + 32) // size) - 1)[0]
    store(body, root_chain, True)
    store(UPCASE, upcase_chain, True)
    bitmap = bytearray(bitmap_bytes)
    for number in used:
        bitmap[number - 2 >> 3] |= 1 << (number - 2 & 7)
    store(bytes(bitmap), bitmap_chain, True)
    raw = struct.pack(f"<{len(table)}I", *table)
    image[fat_at * block_size:fat_at * block_size + len(raw)] = raw
    boot = bytearray(block_size)
    boot[:11] = b"\xEB\x76\x90EXFAT   "
    boot[64:120] = struct.pack("<QQIIIIIIHHBBBBB7s", hidden, blocks, fat_at, fat_blocks, heap, clusters, root_chain[0], 0x9ABCDEF0, 0x100, 2 if dirty else 0,
                               block_size.bit_length() - 1, cluster.bit_length() - 1, 1, 0x80, 0xFF, b"")
    boot[510:512] = b"\x55\xAA"
    region = bytearray(boot)
    for _ in range(8):
        region += bytes(block_size - 4) + b"\0\0\x55\xAA"
    region += bytes(2 * block_size)
    region += struct.pack("<I", sum32(region, (106, 107, 112))) * (block_size // 4)
    image[:len(region)] = region
    image[len(region):2 * len(region)] = region
    assert len(image) == (kept or blocks) * block_size
    return bytes(image)


# ---- Разметка диска ----

def mbr(blocks: int, parts: list, block_size: int = 512) -> bytearray:
    """Диск с таблицей MBR. parts — (тип, начало, том)."""
    image = bytearray(blocks * block_size)
    for index, (kind, start, volume) in enumerate(parts):
        image[446 + index * 16:462 + index * 16] = struct.pack("<B3sB3sII", 0x80 if not index else 0, b"\xFE\xFF\xFF", kind, b"\xFE\xFF\xFF", start, len(volume) // block_size)
        image[start * block_size:start * block_size + len(volume)] = volume
    image[510:512] = b"\x55\xAA"
    return image


def extended(blocks: int, primary: list, base: int, logical: list) -> bytearray:
    """MBR, где четвёртая запись — расширенный раздел с начала base; logical — (тип, начало на диске, том)."""
    image = mbr(blocks, primary)
    image[446 + 48:446 + 64] = struct.pack("<B3sB3sII", 0, b"\xFE\xFF\xFF", 0x0F, b"\xFE\xFF\xFF", base, blocks - base)
    link = base
    for index, (kind, start, volume) in enumerate(logical):
        block = bytearray(512)
        block[446:462] = struct.pack("<B3sB3sII", 0, b"", kind, b"", start - link, len(volume) // 512)
        if index + 1 < len(logical):
            following = logical[index + 1][1] - 63
            block[462:478] = struct.pack("<B3sB3sII", 0, b"", 5, b"", following - base, 63 + len(logical[index + 1][2]) // 512)
        block[510:512] = b"\x55\xAA"
        image[link * 512:link * 512 + 512] = block
        image[start * 512:start * 512 + len(volume)] = volume
        if index + 1 < len(logical):
            link = following
    return image


DATA_GUID = bytes.fromhex("A2A0D0EBE5B9334487C068B6B72699C7")
EFI_GUID = bytes.fromhex("28732AC11FF8D211BA4B00A0C93EC93B")


def gpt(blocks: int, parts: list, block_size: int = 512, spoil: str = "") -> bytearray:
    """Диск с таблицей GPT. parts — (вид, начало, том); spoil: "main" — основной заголовок испорчен, "both" — оба."""
    import zlib
    image = bytearray(blocks * block_size)
    image[446:462] = struct.pack("<B3sB3sII", 0, b"\0\x02\0", 0xEE, b"\xFF\xFF\xFF", 1, blocks - 1)
    image[510:512] = b"\x55\xAA"
    entries = bytearray(128 * 128)
    for index, (kind, start, volume) in enumerate(parts):
        entries[index * 128:index * 128 + 48] = struct.pack("<16s16sQQ", kind, bytes([index + 1]) * 16, start, start + len(volume) // block_size - 1)
        image[start * block_size:start * block_size + len(volume)] = volume
    table_blocks = len(entries) // block_size
    for own, other, table in ((1, blocks - 1, 2), (blocks - 1, 1, blocks - 1 - table_blocks)):
        head = bytearray(struct.pack("<8sIIIIQQQQ16sQIII", b"EFI PART", 0x10000, 92, 0, 0, own, other, 2 + table_blocks, blocks - 2 - table_blocks, b"D" * 16, table, 128, 128, zlib.crc32(entries)))
        head[16:20] = struct.pack("<I", zlib.crc32(head))
        if spoil == "both" or (spoil == "main" and own == 1):
            head[60] ^= 1
        image[own * block_size:own * block_size + 92] = head
        image[table * block_size:table * block_size + len(entries)] = entries
    return image


# ---- Проверка ----

def check(image: bytes) -> Report:
    return (_Exfat if image[3:11] == b"EXFAT   " else _Fat)(image).run()


class _Volume:
    def __init__(self, image: bytes) -> None:
        self.image, self.errors, self.tree = image, [], {}
        self.owner: dict[int, str] = {}

    def error(self, text: str) -> None:
        self.errors.append(text)

    def cluster(self, number: int) -> bytes:
        at = (self.data_at + (number - 2) * self.per_cluster) * self.block
        return self.image[at:at + self.size]

    def claim(self, chain: list, path: str) -> None:
        for number in chain:
            if number in self.owner:
                self.error(f"кластер {number} у двоих: {self.owner[number]} и {path}")
            self.owner[number] = path

    def chain(self, first: int, path: str) -> list:
        out, number = [], first
        while 2 <= number < self.clusters + 2:
            out.append(number)
            if len(out) > self.clusters:
                self.error(f"{path}: цепочка замкнута")
                break
            number = self.table[number]
            if number >= self.end_mark:
                return out
        self.error(f"{path}: цепочка рвётся на {number:#x}")
        return out


class _Fat(_Volume):
    def run(self) -> Report:
        i = self.image
        self.block, self.per_cluster, reserved, fats, root_entries, small = struct.unpack_from("<HBHBHH", i, 11)
        blocks = small or struct.unpack_from("<I", i, 32)[0]
        fat_blocks = struct.unpack_from("<H", i, 22)[0] or struct.unpack_from("<I", i, 36)[0]
        root_blocks = root_entries * 32 // self.block
        self.data_at = reserved + fats * fat_blocks + root_blocks
        self.clusters = (blocks - self.data_at) // self.per_cluster
        self.size = self.per_cluster * self.block
        self.bits = 32 if not struct.unpack_from("<H", i, 22)[0] else 12 if self.clusters < 4085 else 16
        tables = [i[(reserved + n * fat_blocks) * self.block:(reserved + (n + 1) * fat_blocks) * self.block] for n in range(fats)]
        if len(set(tables)) != 1:
            self.error("таблицы FAT разные")
        self.table = self._unpack(tables[0])
        self.end_mark = {12: 0xFF8, 16: 0xFFF8, 32: 0x0FFFFFF8}[self.bits]
        self.label = ""
        if self.bits == 32:
            root = struct.unpack_from("<I", i, 44)[0]
            chain = self.chain(root, "/")
            self.claim(chain, "/")
            body = b"".join(map(self.cluster, chain))
        else:
            root, at = 0, (self.data_at - root_blocks) * self.block
            body = i[at:at + root_blocks * self.block]
        self.folder(body, "", 0, None)
        lost = sum(1 for number in range(2, self.clusters + 2) if self.table[number] and self.table[number] != self.end_mark - 1 and number not in self.owner)
        free = self.table[2:self.clusters + 2].count(0)
        if self.bits == 32:
            info = i[self.block:2 * self.block]
            if info[:4] == b"RRaA":
                counted = struct.unpack_from("<I", info, 488)[0]
                self.told_free = counted
        return Report(f"fat{self.bits}", self.tree, self.errors, lost, free, self.label)

    def _unpack(self, raw: bytes) -> list:
        n = self.clusters + 2
        if self.bits == 32:
            return [v & 0x0FFFFFFF for v in struct.unpack_from(f"<{n}I", raw)]
        if self.bits == 16:
            return list(struct.unpack_from(f"<{n}H", raw))
        return [(raw[k * 3 // 2] | raw[k * 3 // 2 + 1] << 8) >> (4 if k & 1 else 0) & 0xFFF for k in range(n)]

    def folder(self, body: bytes, path: str, own: int, parent: int | None) -> None:
        long_parts, long_sum, names, shorts = [], None, set(), set()
        for at in range(0, len(body), 32):
            e = body[at:at + 32]
            if e[0] == 0:
                if any(body[k] for k in range(at, len(body), 32)):
                    self.error(f"{path}/: записи после конца папки")
                break
            if e[0] == 0xE5:
                if long_parts:
                    self.error(f"{path}/: длинное имя без файла")
                long_parts = []
                continue
            if e[11] & 0x3F == 15:
                order = e[0]
                if order & 0x40:
                    if long_parts:
                        self.error(f"{path}/: длинное имя без файла")
                    long_parts, long_sum, expected = [], e[13], order & 0x3F
                elif not long_parts or order != expected - 1 or e[13] != long_sum:
                    self.error(f"{path}/: длинное имя по частям не сходится")
                else:
                    expected = order
                long_parts.insert(0, e[1:11] + e[14:26] + e[28:32])
                continue
            short, attributes, lower = e[:11], e[11], e[12]
            clock, date = struct.unpack_from("<HH", e, 22)
            first = struct.unpack_from("<H", e, 26)[0] | struct.unpack_from("<H", e, 20)[0] << 16
            size = struct.unpack_from("<I", e, 28)[0]
            if attributes & LABEL:
                self.label = short.decode("cp866").rstrip()
                continue
            if short in (b".".ljust(11), b"..".ljust(11)):
                right = own if short[1:2] == b" " else parent
                if parent is None or first != right:
                    self.error(f"{path}/: запись {short!r} ведёт в {first}, а не {right}")
                continue
            if long_parts:
                if expected != 1 or short_sum(short) != long_sum:
                    self.error(f"{path}/: длинное имя не от этого файла: {short!r}")
                units = b"".join(long_parts)
                name = units.decode("utf-16-le", "replace").split("\0")[0].rstrip("\uffff")
                long_parts = []
            else:
                stem, extension = short[:8].decode("cp866").rstrip(), short[8:].decode("cp866").rstrip()
                name = (stem.lower() if lower & 8 else stem) + ("." + (extension.lower() if lower & 16 else extension) if extension else "")
            if name.upper() in names or short in shorts:
                self.error(f"{path}/: два одинаковых имени {name}")
            names.add(name.upper())
            shorts.add(short)
            full = f"{path}/{name}"
            if attributes & FOLDER:
                chain = self.chain(first, full)
                self.claim(chain, full)
                self.tree[full] = Found(True, b"", attributes, from_fat_time(date, clock), short, chain)
                if size:
                    self.error(f"{full}: у папки размер {size}")
                self.folder(b"".join(map(self.cluster, chain)), full, first, own if path else 0)
                continue
            chain = self.chain(first, full) if first else []
            self.claim(chain, full)
            if len(chain) != -(-size // self.size):
                self.error(f"{full}: байтов {size}, а кластеров {len(chain)}")
            self.tree[full] = Found(False, b"".join(map(self.cluster, chain))[:size], attributes, from_fat_time(date, clock), short, chain)
        if long_parts:
            self.error(f"{path}/: длинное имя без файла")


class _Exfat(_Volume):
    def run(self) -> Report:
        i = self.image
        self.block, self.per_cluster = 1 << i[108], 1 << i[109]
        blocks, fat_at, fat_blocks, self.data_at, self.clusters, root = struct.unpack_from("<QIIIII", i, 72)
        self.size = self.per_cluster * self.block
        region = i[:11 * self.block]
        if struct.unpack_from("<I", i, 11 * self.block)[0] != sum32(region, (106, 107, 112)):
            self.error("сумма загрузочной области не сходится")
        self.table = struct.unpack_from(f"<{self.clusters + 2}I", i, fat_at * self.block)
        self.end_mark = 0xFFFFFFF8
        self.label, self.bitmap = "", b""
        chain = self.chain(root, "/")
        self.claim(chain, "/")
        self.folder(b"".join(map(self.cluster, chain)), "")
        marked = {n for n in range(2, self.clusters + 2) if self.bitmap[n - 2 >> 3] >> (n - 2 & 7) & 1}
        for number in sorted(set(self.owner) - marked)[:5]:
            self.error(f"кластер {number} занят ({self.owner[number]}), а в карте свободен")
        return Report("exfat", self.tree, self.errors, len(marked - set(self.owner)), self.clusters - len(marked), self.label)

    def body(self, first: int, size: int, contiguous: bool, path: str) -> tuple[bytes, list]:
        count = -(-size // self.size)
        if not count:
            if first:
                self.error(f"{path}: пустой, а кластер {first}")
            return b"", []
        if contiguous:
            chain = list(range(first, first + count))
            if first < 2 or chain[-1] >= self.clusters + 2:
                self.error(f"{path}: лежит за концом тома")
                return b"", []
        else:
            chain = self.chain(first, path)
            if len(chain) != count:
                self.error(f"{path}: байтов {size}, а кластеров {len(chain)}")
        self.claim(chain, path)
        return b"".join(map(self.cluster, chain))[:size], chain

    def folder(self, body: bytes, path: str) -> None:
        at, names, ended = 0, set(), False
        while at < len(body):
            kind = body[at]
            if kind == 0:
                ended = True
                at += 32
                continue
            if ended:
                self.error(f"{path}/: записи после конца папки")
                break
            if kind == 0x83:
                self.label = body[at + 2:at + 2 + 2 * body[at + 1]].decode("utf-16-le")
            elif kind == 0x81:
                first, size = struct.unpack_from("<IQ", body, at + 20)
                self.bitmap, _ = self.body(first, size, False, "карта")
            elif kind == 0x82:
                total = struct.unpack_from("<I", body, at + 4)[0]
                first, size = struct.unpack_from("<IQ", body, at + 20)
                if sum32(self.body(first, size, False, "таблица букв")[0]) != total:
                    self.error("сумма таблицы букв не сходится")
            elif kind == 0x85:
                at += self.file(body[at:at + 32 * (1 + body[at + 1])], path, names)
                continue
            elif kind & 0x80:
                self.error(f"{path}/: незнакомая запись {kind:#x}")
            at += 32

    def file(self, records: bytes, path: str, names: set) -> int:
        if len(records) < 96 or records[32] != 0xC0 or any(records[k] != 0xC1 for k in range(64, len(records), 32)):
            self.error(f"{path}/: набор записей рваный")
            return 32
        if struct.unpack_from("<H", records, 2)[0] != sum16(records):
            self.error(f"{path}/: сумма набора записей не сходится")
        attributes, clock, date = struct.unpack_from("<H", records, 4)[0], *struct.unpack_from("<HH", records, 12)
        flags, letters, digest = records[33], records[35], struct.unpack_from("<H", records, 36)[0]
        valid, first, size = struct.unpack_from("<Q4xIQ", records, 40)
        name = b"".join(records[k + 2:k + 32] for k in range(64, len(records), 32))[:letters * 2].decode("utf-16-le", "replace")
        full = f"{path}/{name}"
        if records[1] != 1 + -(-letters // 15) or name_hash(name) != digest:
            self.error(f"{full}: длина или сумма имени не сходится")
        if name.upper() in names:
            self.error(f"{path}/: два одинаковых имени {name}")
        names.add(name.upper())
        if valid > size:
            self.error(f"{full}: записано больше размера")
        data, chain = self.body(first, size, bool(flags & 2), full)
        if attributes & FOLDER:
            if not size or size % self.size:
                self.error(f"{full}: размер папки {size}")
            self.tree[full] = Found(True, b"", attributes, from_fat_time(date, clock), b"", chain)
            self.folder(data, full)
        else:
            self.tree[full] = Found(False, data[:valid] + bytes(max(size - valid, 0)), attributes, from_fat_time(date, clock), b"", chain)
        return len(records)


if __name__ == "__main__":                              # сам себе: что собрано, то и прочитано
    tree = {"boot.$C": b"\x11" * 5000, "Папка с длинным именем": {"Файл.txt": "привет".encode(), "ПУСТО": b"", "sub": {"a.b": bytes(range(256)) * 40}}}
    for kind in ("fat12", "fat16", "fat32", "exfat"):
        for scatter in (None, 1):
            report = check(make(kind, tree, scatter=scatter, label="TEST"))
            wanted = {"/boot.$C": b"\x11" * 5000, "/Папка с длинным именем/Файл.txt": "привет".encode(), "/Папка с длинным именем/ПУСТО": b"",
                      "/Папка с длинным именем/sub/a.b": bytes(range(256)) * 40}
            print(report.kind, report.errors, report.lost, report.free, report.label, report.files() == wanted)
