"""Упаковщик LHA для проверок: заголовки всех уровней и способы lh0, lh1, lh4–lh7. Сжимает хуже настоящего, зато по тому же договору:
его архивы читает 7-Zip."""
import heapq
import struct
from collections import Counter


def crc16(data: bytes) -> int:
    value = 0
    for byte in data:
        value ^= byte
        for _ in range(8):
            value = value >> 1 ^ 0xA001 if value & 1 else value >> 1
    return value


class Bits:
    def __init__(self) -> None:
        self.parts = []

    def put(self, value: int, count: int) -> None:
        if count:
            self.parts.append(format(value, f"0{count}b"))

    def done(self) -> bytes:
        text = "".join(self.parts)
        text += "0" * (-len(text) % 8)
        return bytes(int(text[i:i + 8], 2) for i in range(0, len(text), 8))


def repeats(data: bytes, window: int, longest: int) -> list:
    """Файл как знаки и повторы: байт или (сколько байтов назад, сколько повторить)."""
    out, seen, at = [], {}, 0
    while at < len(data):
        found = seen.get(data[at:at + 3], -1) if at + 3 <= len(data) else -1
        size = 0
        if found >= 0 and at - found <= window:
            while size < longest and at + size < len(data) and data[found + size] == data[at + size]:
                size += 1
        step = size if size >= 3 else 1
        out.append((at - found, size) if size >= 3 else data[at])
        for place in range(at, min(at + step, len(data) - 2)):
            seen[data[place:place + 3]] = place
        at += step
    return out


def lengths(count: Counter, most: int = 16) -> dict:
    """Длины кодов Хаффмана. Вышли длиннее предела — сглаживаем частоты и строим снова."""
    count = dict(count)
    while True:
        heap = [(n, i, [sign]) for i, (sign, n) in enumerate(sorted(count.items()))]
        heapq.heapify(heap)
        size, serial = Counter(), len(heap)
        while len(heap) > 1:
            a, b = heapq.heappop(heap), heapq.heappop(heap)
            for sign in a[2] + b[2]:
                size[sign] += 1
            heapq.heappush(heap, (a[0] + b[0], serial, a[2] + b[2]))
            serial += 1
        if max(size.values(), default=0) <= most:
            return dict(size)
        count = {sign: n // 2 + 1 for sign, n in count.items()}


def codes(size: dict) -> dict:
    out, value, before = {}, 0, 0
    for sign, n in sorted(size.items(), key=lambda pair: (pair[1], pair[0])):
        value <<= n - before
        out[sign] = value, n
        value, before = value + 1, n
    return out


def put_lengths(bits: Bits, size: dict, wide: int, gap: bool) -> None:
    count = max(size) + 1
    bits.put(count, wide)
    i = 0
    while i < count:
        n = size.get(i, 0)
        bits.put(n, 3) if n < 7 else bits.put((1 << (n - 3)) - 2, n - 3)
        i += 1
        if gap and i == 3:
            skip = 0
            while skip < 3 and i < count and not size.get(i):
                skip, i = skip + 1, i + 1
            bits.put(skip, 2)


def table(bits: Bits, count: Counter, wide: int, gap: bool = False) -> dict:
    """Записать коды знаков; единственный знак кода не занимает."""
    if len(count) < 2:
        only = next(iter(count), 0)
        bits.put(0, wide), bits.put(only, wide)
        return {only: (0, 0)}
    size = lengths(count)
    put_lengths(bits, size, wide, gap)
    return codes(size)


def fixed(data: bytes, dictionary: int, block: int = 5000) -> bytes:
    bits, wide = Bits(), 4 if dictionary <= 13 else 5
    items = repeats(data, (1 << dictionary) - 1 if dictionary < 16 else 65535, 256)
    way = lambda back: (back - 1).bit_length()                                          # noqa: E731
    for start in range(0, len(items), block):
        part = items[start:start + block]
        letters = Counter(item if isinstance(item, int) else item[1] + 253 for item in part)
        ways = Counter(way(item[0]) for item in part if not isinstance(item, int))
        bits.put(len(part), 16)
        if len(letters) < 2:
            bits.put(0, 5), bits.put(0, 5), bits.put(0, 9), bits.put(next(iter(letters)), 9)
            code = {next(iter(letters)): (0, 0)}
        else:
            size, short, i = lengths(letters), [], 0
            count = max(size) + 1
            while i < count:                                                            # длины кодов сами сжаты: нули — пачками
                if size.get(i):
                    short.append((size[i] + 2, 0, 0))
                    i += 1
                    continue
                run = next(n for n in range(count - i + 1) if i + n == count or size.get(i + n))
                step = min(run, 531)
                if step < 3:
                    short.append((0, 0, 0))
                    step = 1
                elif step < 20:
                    step = min(step, 18)
                    short.append((1, step - 3, 4))
                else:
                    short.append((2, step - 20, 9))
                i += step
            small = table(bits, Counter(sign for sign, _, _ in short), 5, gap=True)
            bits.put(count, 9)
            for sign, more, wide_ in short:
                bits.put(*small[sign]), bits.put(more, wide_)
            code = codes(size)
        far = table(bits, ways, wide)
        for item in part:
            if isinstance(item, int):
                bits.put(*code[item])
            else:
                bits.put(*code[item[1] + 253])
                n = way(item[0])
                bits.put(*far[n])
                if n > 1:
                    bits.put(item[0] - 1 - (1 << (n - 1)), n - 1)
    return bits.done()


SIGNS, NODES = 314, 627


def adaptive(data: bytes) -> bytes:
    """lh1: то же дерево, что строит распаковщик, — по описанию LZHUF."""
    weight, child, parent = [1] * SIGNS, [n + NODES for n in range(SIGNS)], [0] * (NODES + SIGNS)
    for sign in range(SIGNS):
        parent[sign + NODES] = sign
    for i in range(0, 2 * (SIGNS - 1), 2):
        weight.append(weight[i] + weight[i + 1]), child.append(i)
        parent[i] = parent[i + 1] = len(weight) - 1
    weight.append(0xFFFF)
    root = NODES - 1
    size, at, far = {}, 0, {}
    for n, count in ((3, 1), (4, 3), (5, 8), (6, 12), (7, 24), (8, 16)):
        size |= {at + i: n for i in range(count)}
        at += count
    far = codes(size)
    bits = Bits()

    def halve() -> None:
        nonlocal weight, child
        leaves = [((weight[n] + 1) // 2, child[n]) for n in range(NODES) if child[n] >= NODES]
        nodes = leaves[:]
        for i in range(0, 2 * (SIGNS - 1), 2):
            total = nodes[i][0] + nodes[i + 1][0]
            place = len(nodes)
            while total < nodes[place - 1][0]:
                place -= 1
            nodes.insert(place, (total, i))
        weight, child = [n for n, _ in nodes] + [0xFFFF], [c for _, c in nodes]
        for n, c in enumerate(child):
            parent[c] = n
            if c < NODES:
                parent[c + 1] = n

    def put(sign: int) -> None:
        path, node = [], parent[sign + NODES]
        while node != root:
            path.append(node & 1)
            node = parent[node]
        for bit in reversed(path):
            bits.put(bit, 1)
        if weight[root] == 0x8000:
            halve()
        node = parent[sign + NODES]
        while True:
            weight[node] += 1
            if weight[node] > weight[node + 1]:
                to = node + 1
                while weight[node] > weight[to + 1]:
                    to += 1
                weight[node], weight[to] = weight[to], weight[node]
                child[node], child[to] = child[to], child[node]
                for place in (node, to):
                    parent[child[place]] = place
                    if child[place] < NODES:
                        parent[child[place] + 1] = place
                node = to
            if node == root:
                return
            node = parent[node]

    for item in repeats(data, 4095, 60):
        if isinstance(item, int):
            put(item)
        else:
            put(item[1] + 253)
            bits.put(*far[item[0] - 1 >> 6]), bits.put(item[0] - 1 & 63, 6)
    return bits.done()


WINDOWS = {"lh4": 12, "lh5": 13, "lh6": 15, "lh7": 16}


def entry(name: bytes, data: bytes, method: str = "lh5", level: int = 0, time: int = 0, system: bytes = b"M", wide: str = "") -> bytes:
    """Один файл архива. name — с папками через «/»; имя на «/» — сама папка."""
    folder, file = name.rsplit(b"/", 1) if b"/" in name else (b"", name)
    if not file:
        method = "lhd"
    packed = b"" if method == "lhd" else data if method == "lh0" else adaptive(data) if method == "lh1" else fixed(data, WINDOWS[method])
    start = b"-" + method.encode() + b"-"
    crc = struct.pack("<H", crc16(data))
    if level == 0:
        body = start + struct.pack("<IIIBBB", len(packed), len(data), time, 32, 0, len(name)) + name.replace(b"/", b"\\") + crc
        return bytes((len(body), sum(body) & 255)) + body + packed
    size = 4 if level == 3 else 2
    parts = [b"\0" + bytes(2)] if level > 1 else []
    if file:
        parts.append(b"\1" + file)
    if folder:
        parts.append(b"\2" + folder.replace(b"/", b"\xff") + b"\xff")
    if wide:
        parts.append(b"\x44" + wide.encode("utf-16-le"))
    extra = b"".join(part + (len(parts[i + 1]) + size if i + 1 < len(parts) else 0).to_bytes(size, "little") for i, part in enumerate(parts))
    first = (len(parts[0]) + size if parts else 0).to_bytes(size, "little")
    if level == 1:
        body = start + struct.pack("<IIIBBB", len(packed) + len(extra), len(data), time, 32, 1, 0) + crc + system + first
        return bytes((len(body), sum(body) & 255)) + body + extra + packed
    body = start + struct.pack("<IIIBB", len(packed), len(data), time, 32, level) + crc + system
    if level == 2:
        whole = 2 + len(body) + 2 + len(extra)
        pad = b"\0" if whole % 256 == 0 else b""
        head = struct.pack("<H", whole + len(pad)) + body + first + extra + pad
        at = 26 + 1
    else:
        head = b"\4\0" + body + struct.pack("<I", 2 + len(body) + 4 + 4 + len(extra)) + first + extra
        at = 32 + 1
    head = head[:at] + struct.pack("<H", crc16(head)) + head[at + 2:]
    return head + packed


def archive(*entries: bytes) -> bytes:
    return b"".join(entries) + b"\0"
