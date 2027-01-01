"""Архив глазами того, кто его читает через службу formats (`abi/archive.h`), и готовые архивы для проверок."""
import io
import random
import struct
import zipfile

from host import ABI, OsError

ENTRY = struct.Struct("<IIIHH")                                                         # struct archive_entry
LINES = "".join(f"{n}: строка номер {n * n}\n" for n in range(9000)).encode()            # сжимается, но не до нуля
NOISE = random.Random(31).randbytes(150_000)                                            # не сжимается
FILES = {"readme.txt": b"Hello from the archive\n", "Музыка/Группа крови.txt": LINES, "Музыка/пусто": b"", "noise.bin": NOISE, "a/b/c.bin": bytes(100_000)}


def zipped(files: dict = FILES, method: int = 8, when=(2026, 12, 30, 22, 10, 4), change=None) -> bytes:
    """ZIP из этих файлов. Имя с чертой на конце — папка. change(info) — поправить описание файла."""
    box = io.BytesIO()
    with zipfile.ZipFile(box, "w") as pack:
        for name, data in files.items():
            info = zipfile.ZipInfo(name, when)
            info.compress_type = method
            if change:
                change(info)
            pack.writestr(info, data)
    return box.getvalue()


class Reader:
    """Открытый архив. app — программа с правом files, link — её связь с интерфейсом archive."""

    def __init__(self, app, link, path: str, timeout: int = 20000) -> None:
        self.app, self.link, self.timeout = app, link, timeout
        (self.number, self.count, size, self.marks), _ = app.call(link, ABI["ARCHIVE_OPEN"], data=path.encode(), timeout=timeout)
        raw = b""
        while len(raw) < size:
            part = app.call(link, ABI["ARCHIVE_LIST"], self.number, len(raw), room=5000)[1]
            assert part, "список оборвался"
            raw += part
        self.entries, at = [], 0
        while at < size:                                                                # путь, размер, время, признаки
            low, high, time, flags, name = ENTRY.unpack_from(raw, at)
            self.entries.append((raw[at + 16:at + 16 + name].decode(), low | high << 32, time, flags))
            at += (16 + name + 3) // 4 * 4
        assert len(self.entries) == self.count

    def names(self) -> list:
        return [name for name, *_ in self.entries]

    def part(self, name, at: int, room: int = 32768) -> bytes:
        number = name if isinstance(name, int) else self.names().index(name)
        ret, data = self.app.call(self.link, ABI["ARCHIVE_READ"], self.number, number, at & 0xFFFFFFFF, at >> 32, room=room, timeout=self.timeout)
        assert ret[0] == len(data)
        return data

    def whole(self, name, room: int = 32768) -> bytes:
        out = b""
        while data := self.part(name, len(out), room):
            out += data
        return out

    def close(self) -> None:
        self.app.call(self.link, ABI["ARCHIVE_CLOSE"], self.number)


__all__ = ["ENTRY", "FILES", "LINES", "NOISE", "OsError", "Reader", "zipped"]
