"""Независимая проверка метаданных FAT32 без записи на диск.

check() получает поток тома (смещение 0 — BPB, не MBR). Все смещения и
размеры чтения кратны 512. Читаются загрузочные записи, FSInfo, таблицы и
каталоги. По умолчанию для файлов проверяются цепочки и длина. С ключом
--manifest после обхода сравниваются и SHA-256 по данным из цепочек FAT.
Пока идёт проверка, том не должен меняться.
"""

from array import array
from collections import Counter, deque
import hashlib
import json
import struct
import sys
import time
from typing import BinaryIO


SECTOR = 512
MASK, BAD, END = 0x0FFFFFFF, 0x0FFFFFF7, 0x0FFFFFF8
UNKNOWN = 0xFFFFFFFF
FREE, OWNED, ACTIVE, LOST = range(4)  # FREE здесь означает «пока не встретили при обходе»
DOT, DOTDOT = b".".ljust(11), b"..".ljust(11)


def _word(data: bytes, at: int) -> int:
    return struct.unpack_from("<H", data, at)[0]


def _long(data: bytes, at: int) -> int:
    return struct.unpack_from("<I", data, at)[0]


def _checksum(short: bytes) -> int:
    value = 0
    for byte in short:
        value = (((value & 1) << 7) + (value >> 1) + byte) & 255
    return value


class _Incomplete(Exception):
    """Дальше нельзя проверить таблицу или доверять адресам из BPB."""


class _Audit:
    def __init__(self, stream: BinaryIO, size: int, expected=None):
        self.stream = stream
        self.limit = size // SECTOR
        self.expected = expected
        self.payloads = []
        self.report = dict(
            ok=False, complete=False, files=0, dirs=0, bytes=0, clusters=0, cluster_bytes=0,
            free=0, bad=0, lost=0, cross_links=0, cycles=0, fat_copies=0, fat_mismatch_sectors=0,
            error_count=0, warning_count=0, metadata_bytes=0, errors=[], warnings=[],
            dirty=None, io_error=None, backup_bpb_ok=None, fsinfo_free=None,
        )
        self.fat = array("I")
        self.pending = deque()
        self.parents = {}

    def error(self, text: str) -> None:
        self.report["error_count"] += 1
        if len(self.report["errors"]) < 64:
            self.report["errors"].append(text)

    def warn(self, text: str) -> None:
        self.report["warning_count"] += 1
        if len(self.report["warnings"]) < 32:
            self.report["warnings"].append(text)

    def read(self, sector: int, count: int = 1, *, payload: bool = False) -> bytes:
        if sector < 0 or count <= 0 or sector + count > self.limit:
            raise _Incomplete(f"Read outside volume at sector {sector}, count {count}")
        try:
            self.stream.seek(sector * SECTOR)
            data = self.stream.read(count * SECTOR)
        except OSError as exc:
            raise _Incomplete(f"Read failed at sector {sector}, count {count}, errno {exc.errno}") from exc
        if not payload:
            self.report["metadata_bytes"] += len(data)
        if len(data) != count * SECTOR:
            raise _Incomplete(f"Short read at sector {sector}, got {len(data)} of {count * SECTOR} bytes")
        return data

    def valid(self, cluster: int) -> bool:
        return 2 <= cluster < self.end

    def geometry(self) -> None:
        p = self.read(0)
        if p[510:] != b"\x55\xaa" or not (p[0] == 0xE9 or (p[0] == 0xEB and p[2] == 0x90)):
            raise _Incomplete("Invalid FAT boot sector signature or jump at sector 0")
        bps, spc, reserved, copies, entries, small, media, fat16 = struct.unpack_from("<HBHBHHBH", p, 11)
        total, length, flags, version, root, info, backup = struct.unpack_from("<IIHHIHH", p, 32)
        if bps != SECTOR or not spc or spc > 128 or spc & (spc - 1):
            raise _Incomplete(f"Invalid or unsupported FAT32 sector/cluster size {bps} x {spc}")
        if entries or small or fat16 or version or (media < 0xF8 and media != 0xF0):
            raise _Incomplete("Invalid FAT32 BPB fields (root entries, TotSec16, FATSz16, version or media)")
        data = reserved + copies * length
        if not reserved or copies not in (1, 2) or not length or not data < total <= self.limit:
            raise _Incomplete(f"Invalid BPB bounds: reserved={reserved}, FAT={copies} x {length}, total={total}, limit={self.limit}")
        clusters = (total - data) // spc
        if not 65525 <= clusters <= 0x0FFFFFEE or length * SECTOR < 4 * (clusters + 2):
            raise _Incomplete(f"Invalid FAT32 capacity: {clusters} clusters, FAT {length} sectors")
        self.end = clusters + 2
        self.mirror = not flags & 0x80
        self.selected = 0 if self.mirror else flags & 15
        if self.selected >= copies or not self.valid(root):
            raise _Incomplete(f"Invalid active FAT {self.selected} or root cluster {root}")
        if flags & 0xFF70:
            self.warn(f"Reserved BPB_ExtFlags set: {flags:#06x}")
        if copies == 1 or not self.mirror:
            self.warn(f"No FAT mirroring: copies={copies}, active={self.selected}")
        self.limit, self.spc, self.root, self.data = total, spc, root, data
        self.media, self.reserved, self.length, self.copies = media, reserved, length, copies
        self.report.update(clusters=clusters, cluster_bytes=spc * SECTOR, fat_copies=copies,
                           volume_sectors=total, data_sector=data, root_cluster=root, fat_sectors=length)
        if info in (0, 0xFFFF):
            self.warn("No FSInfo sector specified")
        elif info >= reserved:
            self.error(f"FSInfo sector {info} outside reserved area")
        else:
            self.report["fsinfo_free"] = self.fsinfo(info)
        if backup in (0, 0xFFFF):
            self.warn("No backup BPB specified")
        elif backup >= reserved or backup == info:
            self.error(f"Invalid backup BPB sector {backup}")
            self.report["backup_bpb_ok"] = False
        else:
            other = self.read(backup)
            # Сравниваем BPB и расширенный BPB. Загрузочный код может отличаться.
            matches = p[11:90] == other[11:90] and other[510:] == b"\x55\xaa"
            self.report["backup_bpb_ok"] = matches
            if not matches:
                self.error(f"Backup BPB at sector {backup} differs from primary")
            if info and backup + info < reserved:
                # Резервный счётчик может не обновляться после форматирования.
                self.report["backup_fsinfo_free"] = self.fsinfo(backup + info, backup=True)

    def fsinfo(self, sector: int, backup: bool = False) -> int | None:
        p = self.read(sector)
        if p[:4] != b"RRaA" or p[484:488] != b"rrAa" or p[508:] != b"\0\0\x55\xaa":
            (self.warn if backup else self.error)(f"Invalid FSInfo signatures at sector {sector}")
            return None
        count, hint = struct.unpack_from("<II", p, 488)
        if hint != UNKNOWN and not self.valid(hint):
            self.warn(f"FSInfo at sector {sector} suggests invalid next cluster {hint}")
        return None if count == UNKNOWN else count

    def tables(self) -> None:
        # Учитываем и хвост таблицы, но храним в памяти только используемые записи.
        first = self.reserved + self.selected * self.length
        second = self.reserved + (1 - self.selected) * self.length
        for offset in range(0, self.length, 2048):
            count = min(self.length - offset, 2048)
            data = self.read(first + offset, count)
            if self.copies == 2:
                other = self.read(second + offset, count)
                if data != other:
                    for at in range(0, len(data), SECTOR):
                        if data[at:at + SECTOR] == other[at:at + SECTOR]:
                            continue
                        self.report["fat_mismatch_sectors"] += 1
                        if self.report["fat_mismatch_sectors"] == 1:
                            byte = next(i for i in range(at, at + SECTOR) if data[i] != other[i])
                            index = (offset * SECTOR + byte) // 4
                            (self.error if self.mirror else self.warn)(
                                f"FAT copies differ at entry {index}, sectors {first + index // 128} and {second + index // 128}")
            if len(self.fat) < self.end:
                self.fat.frombytes(data[:4 * (self.end - len(self.fat))])
        if sys.byteorder == "big":
            self.fat.byteswap()
        if (self.fat[0] & MASK) != (0x0FFFFF00 | self.media):
            self.error(f"Invalid FAT[0] media marker {self.fat[0]:#x}")
        flags = self.fat[1]
        if (flags & 0x03FFFFFF) < 0x03FFFFF8:
            self.error(f"Invalid FAT[1] reserved bits {flags:#x}")
        self.report["dirty"] = not flags & 0x08000000
        self.report["io_error"] = not flags & 0x04000000
        if self.report["dirty"]:
            self.error("Dirty volume flag in FAT[1]")
        if self.report["io_error"]:
            self.error("I/O error flag in FAT[1]")
        self.state = bytearray(self.end)

    def chain(self, first: int, where: str, orphan: bool = False) -> int:
        """Отмечаем кластеры по ходу цепочки. При повторе не идём в чужой хвост."""
        n, cluster = 0, first
        while True:
            if not self.valid(cluster):
                self.error(f"{where}: invalid cluster {cluster:#x} after {n} clusters")
                break
            state = self.state[cluster]
            if state == ACTIVE:
                self.report["cycles"] += 1
                self.error(f"{where}: cycle at cluster {cluster}")
                break
            if state != FREE:
                if state == OWNED:
                    self.report["cross_links"] += 1
                    self.error(f"{where}: cross-link at cluster {cluster}")
                break
            following = self.fat[cluster] & MASK
            if following in (0, BAD):
                kind = "free" if not following else "bad"
                self.error(f"{where}: chain points to {kind} cluster {cluster}")
                break
            self.state[cluster] = ACTIVE
            n += 1
            if following >= END:
                break
            cluster = following
        # Повторный проход по уже загруженной FAT экономит список кластеров на каждый файл.
        cluster = first
        for _ in range(n):
            self.state[cluster] = LOST if orphan else OWNED
            cluster = self.fat[cluster] & MASK
        return n

    def directory(self, first: int, parent: int, where: str) -> None:
        length = self.chain(first, where)
        if length:
            self.parents[first] = parent
            self.pending.append((first, parent, length))
        elif first in self.parents:
            # Ссылка на предка замыкает дерево, даже если в самой FAT нет цикла.
            ancestor = parent
            while ancestor and ancestor != first:
                ancestor = self.parents[ancestor]
            if ancestor:
                self.report["cycles"] += 1
                self.error(f"{where}: directory cycle to cluster {first}")
        self.report["dirs"] += 1

    def entries(self, first: int, length: int):
        """Только каталоги. LFN и обычная запись могут попасть в разные кластеры."""
        cluster = first
        for _ in range(length):
            body = self.read(self.data + (cluster - 2) * self.spc, self.spc)
            for at in range(0, len(body), 32):
                yield body[at:at + 32]
            cluster = self.fat[cluster] & MASK

    def scan(self, first: int, parent: int, length: int) -> None:
        parts, expected, checksum = [], 0, 0
        names, shorts = set(), set()
        for index, entry in enumerate(self.entries(first, length)):
            where = f"dir {first}, entry {index}"
            short, attr = entry[:11], entry[11]
            if parent and index < 2 and (short != (DOT, DOTDOT)[index] or not attr & 0x10):
                self.error(f"{where}: missing or misplaced dot entry")
            if entry[0] in (0, 0xE5):
                if parts:
                    self.error(f"{where}: orphan LFN before empty or deleted entry")
                    parts = []
                if not entry[0]:
                    break
                continue
            if attr == 0x0F:
                order = entry[0] & 0x3F
                if entry[0] & 0x40:
                    if parts:
                        self.error(f"{where}: incomplete LFN before new LFN")
                    parts, expected, checksum = [], order, entry[13]
                elif not parts:
                    self.error(f"{where}: LFN missing last-fragment flag")
                    continue
                if (order != expected or not 1 <= order <= 20 or entry[0] & 0x80 or
                        checksum != entry[13] or entry[12] or _word(entry, 26)):
                    self.error(f"{where}: invalid LFN order, fields or checksum")
                    parts = []
                    continue
                parts.append(entry[1:11] + entry[14:26] + entry[28:32])
                expected -= 1
                continue
            if parts:
                if expected or _checksum(short) != checksum or attr & 8 or short in (DOT, DOTDOT):
                    self.error(f"{where}: LFN does not match short entry")
                else:
                    self.long_name(parts, names, where)
                parts = []
            if attr & 0xC0 or attr & 0x18 == 0x18:
                self.error(f"{where}: invalid attributes {attr:#x}")
            cluster = (_word(entry, 20) << 16) | _word(entry, 26)
            size = _long(entry, 28)
            if short in (DOT, DOTDOT):
                wanted = first if short == DOT else (0 if parent == self.root else parent)
                if not parent or index != int(short == DOTDOT) or not attr & 0x10 or cluster != wanted or size:
                    self.error(f"{where}: invalid dot entry cluster {cluster}, expected {wanted}")
                continue
            if attr & 8:
                if parent or cluster or size:
                    self.error(f"{where}: invalid volume label")
                continue
            if short in shorts:
                self.error(f"{where}: duplicate short name")
            shorts.add(short)
            if attr & 0x10:
                if size:
                    self.error(f"{where}: nonzero directory size {size}")
                self.directory(cluster, first, where)
            else:
                self.report["files"] += 1
                self.report["bytes"] += size
                actual = self.chain(cluster, where) if cluster else 0
                wanted = (size + self.spc * SECTOR - 1) // (self.spc * SECTOR)
                if actual != wanted:
                    self.error(f"{where}: file size {size} needs {wanted} clusters, got {actual}, first {cluster}")
                elif self.expected is not None:
                    self.payloads.append((cluster, size))
        if parts:
            self.error(f"dir {first}: dangling LFN at end of chain")

    def long_name(self, parts: list[bytes], names: set, where: str) -> None:
        raw = b"".join(reversed(parts))
        try:
            text = raw.decode("utf-16-le")
        except UnicodeDecodeError:
            self.error(f"{where}: invalid UTF-16 LFN")
            return
        name, nul, pad = text.partition("\0")
        units = len(raw) // 2 - len(nul) - len(pad)
        if (not name or units > 255 or (nul and (len(pad) > 12 or pad.strip("\uffff"))) or
                any(ord(c) < 32 or c in '"*/:<>?\\|\uffff' for c in name)):
            self.error(f"{where}: invalid LFN length, characters or padding")
        if name in names:
            self.error(f"{where}: duplicate long name")
        names.add(name)

    def totals(self) -> None:
        free = bad = lost = 0
        for cluster in range(2, self.end):
            value = self.fat[cluster] & MASK
            if not value:
                free += 1
            elif value == BAD:
                if not bad:
                    self.warn(f"Bad cluster marker, first at cluster {cluster}")
                bad += 1
            elif self.state[cluster] == FREE:
                if not lost:
                    self.error(f"Lost clusters, first at cluster {cluster}")
                lost += self.chain(cluster, f"orphan {cluster}", orphan=True)
        self.report.update(free=free, bad=bad, lost=lost)
        hint = self.report["fsinfo_free"]
        if hint is not None and hint != free:
            self.warn(f"Stale FSInfo free count {hint}, actual {free} clusters")

    def verify_payloads(self) -> None:
        # Учитываем кратность одинаковых копий. Пути независимо сверяются
        # между проходами readfiles.py, здесь важны сами цепочки кластеров.
        started = last = time.monotonic()
        seen = Counter()
        cb = self.spc * SECTOR
        total = 0
        for cluster, size in sorted(self.payloads):
            left = size
            sha = hashlib.sha256()
            while left:
                # Последовательные серии до 1 МиБ, без чтения соседнего файла.
                length = 1
                while (length * cb < left and (length + 1) * cb <= 1 << 20 and
                       self.fat[cluster + length - 1] & MASK == cluster + length):
                    length += 1
                sector = self.data + (cluster - 2) * self.spc
                chunk = self.read(sector, self.spc * length, payload=True)
                take = min(left, len(chunk))
                sha.update(chunk[:take])
                total += take
                left -= take
                cluster = self.fat[cluster + length - 1] & MASK
                now = time.monotonic()
                if now - last >= 20:
                    print(f"{now-started:.0f} с, прочитано {total / 2**20:.1f} из "
                          f"{self.report['bytes'] / 2**20:.1f} МиБ по цепочкам FAT", flush=True)
                    last = now
            seen[size, sha.hexdigest()] += 1
        match = sum((seen & self.expected).values())
        missing = sum((self.expected - seen).values())
        extra = sum((seen - self.expected).values())
        self.report.update(files_matching=match, files_different=missing, files_extra=extra,
                           direct_bytes=total, direct_seconds=round(time.monotonic()-started, 3))
        if missing or extra:
            self.error(f"Manifest mismatch: {missing} missing, {extra} unexpected")

    def run(self) -> dict:
        try:
            self.geometry()
            self.tables()
            self.directory(self.root, 0, "root")
            while self.pending:
                self.scan(*self.pending.popleft())
            self.totals()
            if self.expected is not None and not self.report["error_count"]:
                self.verify_payloads()
            self.report["complete"] = True
            self.report["ok"] = self.report["error_count"] == 0
        except _Incomplete as exc:
            self.error(str(exc))
        return self.report


def check(stream: BinaryIO, volume_size_bytes: int) -> dict:
    """Вернуть JSON-совместимый отчёт. Поток остаётся открытым.

    complete — удалось закончить обход, ok — обход закончен и ошибок нет.
    dirs учитывает корень. free, bad, lost и fsinfo_free измеряются в кластерах.
    Список примеров ограничен, полные счётчики — error_count и warning_count.
    """
    return _Audit(stream, volume_size_bytes).run()


def _windows_check(drive: str, partition_bytes: int, serial: int, expected=None) -> dict:
    """Читать только указанный том. Проверить его номер до обхода и после него."""
    import ctypes as ct
    from ctypes import wintypes as wt
    import mmap

    if len(drive) != 2 or drive[0] not in "ABCDEFGHIJKLMNOPQRSTUVWXYZ" or drive[1] != ":":
        raise ValueError("Ожидается буква диска с двоеточием")
    if partition_bytes < SECTOR or partition_bytes % SECTOR:
        raise ValueError("Укажите размер раздела в байтах")
    win = ct.WinDLL("kernel32", use_last_error=True)
    win.CreateFileW.argtypes = [wt.LPCWSTR, wt.DWORD, wt.DWORD, wt.LPVOID, wt.DWORD, wt.DWORD, wt.HANDLE]
    win.CreateFileW.restype = wt.HANDLE
    win.SetFilePointerEx.argtypes = [wt.HANDLE, ct.c_int64, ct.POINTER(ct.c_int64), wt.DWORD]
    win.ReadFile.argtypes = [wt.HANDLE, wt.LPVOID, wt.DWORD, ct.POINTER(wt.DWORD), wt.LPVOID]
    win.CloseHandle.argtypes = [wt.HANDLE]

    class Reader:
        def seek(self, pos):
            if pos < 0 or pos >= partition_bytes or pos % SECTOR:
                raise ValueError("Недопустимое смещение")
            if not win.SetFilePointerEx(handle, pos, None, 0):
                raise ct.WinError(ct.get_last_error())

        def read(self, size):
            if size <= 0 or size > len(buf) or size % SECTOR:
                raise ValueError("Недопустимый размер чтения")
            got = wt.DWORD()
            if not win.ReadFile(handle, ct.addressof(ct.c_char.from_buffer(buf)), size, ct.byref(got), None):
                raise ct.WinError(ct.get_last_error())
            return buf[:got.value]

        def verify(self):
            self.seek(0)
            boot = self.read(SECTOR)
            if (len(boot) != SECTOR or _long(boot, 67) != serial or _word(boot, 22)
                    or _word(boot, 11) != SECTOR or boot[510:] != b"\x55\xaa"):
                raise ValueError("Том не соответствует ожидаемому FAT32")
            return boot

    # GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, OPEN_EXISTING.
    # Нет блокировки, размонтирования, записи или управляющих команд к устройству.
    with mmap.mmap(-1, 1 << 20) as buf:
        handle = win.CreateFileW("\\\\.\\" + drive, 0x80000000, 3, None, 3, 0, None)
        if handle == wt.HANDLE(-1).value:
            raise ct.WinError(ct.get_last_error())
        try:
            reader = Reader()
            boot = reader.verify()
            result = _Audit(reader, partition_bytes, expected).run()
            if reader.verify() != boot:
                raise RuntimeError("Загрузочный сектор изменился за время проверки")
            result.update(drive=drive, serial=f"{serial:08X}", partition_bytes=partition_bytes)
            return result
        finally:
            win.CloseHandle(handle)


def _main() -> int:
    import argparse
    from pathlib import Path

    parser = argparse.ArgumentParser(description="Аудит FAT32 на ПК без исправлений")
    parser.add_argument("drive", help="буква с двоеточием, например I:")
    parser.add_argument("partition_bytes", type=int, help="размер раздела Get-Partition, в байтах")
    parser.add_argument("serial", help="VolumeSerialNumber тома, 8 шестнадцатеричных цифр")
    parser.add_argument("report", type=Path, help="новый JSON на другом диске")
    parser.add_argument("--manifest", type=Path, help="сверить размеры и SHA-256 с files.jsonl от readfiles.py")
    args = parser.parse_args()
    drive = args.drive.upper()
    dest = args.report.resolve()
    if dest.drive.upper() == drive or not dest.parent.is_dir():
        parser.error("Нужен существующий каталог на другом диске")
    try:
        expected = None
        if args.manifest:
            expected = Counter()
            with args.manifest.open(encoding="utf-8") as file:
                for entry in map(json.loads, file):
                    if entry["state"] == "file":
                        expected[entry["size"], entry["sha256"]] += 1
                    elif entry["state"] != "dir":
                        raise ValueError("Неполный журнал чтения файлов")
        data = _windows_check(drive, args.partition_bytes, int(args.serial, 16), expected)
    except (OSError, ValueError, RuntimeError) as err:
        data = dict(ok=False, complete=False, failure=str(err))
    text = json.dumps(data, ensure_ascii=False, indent=2)
    with dest.open("x", encoding="utf-8") as file:
        file.write(text + "\n")
    print(text)
    return 0 if data["ok"] else 1 if data["complete"] else 2


if __name__ == "__main__":
    raise SystemExit(_main())
