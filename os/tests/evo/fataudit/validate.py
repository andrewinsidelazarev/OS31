"""Контрольные суммы локальной копии файла. Имена из архивов не используются для открытия файлов."""
import struct
import zipfile
import zlib
from typing import BinaryIO

PART = 64 * 1024
MAX_INPUT = 64 << 20
MAX_OUTPUT = 128 << 20
MAX_ENTRIES = 8192
FORMATS = {"zip": "ZIP", "jar": "ZIP", "gz": "GZIP", "gzip": "GZIP", "tgz": "GZIP", "vgz": "GZIP", "png": "PNG"}


class _Skip(Exception):
    pass


def _format(name: str) -> str | None:
    return FORMATS.get(name.rsplit(".", 1)[1].lower()) if "." in name else None


def wanted(basename: str) -> bool:
    return _format(basename) is not None


def _limit(total: int) -> None:
    if total > MAX_OUTPUT:
        raise _Skip("распаковка больше 128 МиБ")


def _zip(stream: BinaryIO, size: int) -> str:
    # ZipFile сразу строит список всех записей. Сначала ограничим сам каталог по концевой записи.
    stream.seek(max(0, size - (65535 + 22 + 20)))
    tail = stream.read()
    pos = tail.rfind(b"PK\x05\x06")
    if pos < 0 or len(tail) < pos + 22:
        raise zipfile.BadZipFile()
    disk, start, here, count, length, _, comment = struct.unpack_from("<4H2IH", tail, pos + 4)
    if pos >= 20 and tail[pos - 20:pos - 16] == b"PK\x06\x07":
        raise _Skip("ZIP64")
    if disk or start or here != count:
        raise _Skip("многотомный ZIP")
    if pos + 22 + comment > len(tail):
        raise EOFError
    if count > MAX_ENTRIES or length > 2 << 20:
        raise _Skip("слишком большой каталог ZIP")
    with zipfile.ZipFile(stream) as archive:
        entries = archive.infolist()
        if len(entries) != count:
            raise zipfile.BadZipFile()
        if any(item.flag_bits & 0x2041 for item in entries):
            raise _Skip("зашифрованный ZIP")
        if any(item.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED) for item in entries):
            raise _Skip("неподдерживаемое сжатие ZIP")
        _limit(sum(item.file_size for item in entries))
        for item in entries:
            # ZipFile проверяет имя и пересечение записей. Сам поток сверяем до конца DEFLATE:
            # ZipExtFile останавливается по заявленной длине, даже если последний блок оборван.
            with archive.open(item):
                pass
            _member(stream, item)
    return f"ZIP, записей {count}, CRC32"


def _member(stream: BinaryIO, item: zipfile.ZipInfo) -> None:
    stream.seek(item.header_offset)
    flags, method, crc, packed, size, name, extra = struct.unpack("<6xHH4xIIIHH", stream.read(30))
    if flags & 0x2041:
        raise _Skip("зашифрованный ZIP")
    if method != item.compress_type or flags != item.flag_bits:
        raise zipfile.BadZipFile()
    if not flags & 8 and (crc != item.CRC or packed not in (item.compress_size, 0xFFFFFFFF) or size not in (item.file_size, 0xFFFFFFFF)):
        raise zipfile.BadZipFile()
    stream.seek(name + extra, 1)
    decoder = zlib.decompressobj(-zlib.MAX_WBITS) if method == zipfile.ZIP_DEFLATED else None
    left, actual, checksum = item.compress_size, 0, 0
    while left:
        data = stream.read(min(left, PART))
        if not data:
            raise EOFError
        left -= len(data)
        for block in _blocks(decoder, data) if decoder else (data,):
            actual += len(block)
            if actual > item.file_size:
                raise zipfile.BadZipFile()
            checksum = zlib.crc32(block, checksum)
        if decoder and decoder.eof and (left or decoder.unused_data):
            raise zipfile.BadZipFile()
    if actual != item.file_size or checksum != item.CRC or (decoder and not decoder.eof):
        raise zipfile.BadZipFile()


def _blocks(decoder, data: bytes):
    while data:
        yield decoder.decompress(data, PART)
        if decoder.eof:
            break
        data = decoder.unconsumed_tail


def _inflate(decoder, data: bytes, total: int) -> int:
    for block in _blocks(decoder, data):
        total += len(block)
        _limit(total)
    return total


def _gzip(stream: BinaryIO) -> str:
    decoder = None
    total = members = 0
    while data := stream.read(PART):
        while data:
            if decoder is None:
                if members:
                    data = data.lstrip(b"\0")  # допустимое заполнение после потока
                    if not data:
                        break
                members += 1
                if members > MAX_ENTRIES:
                    raise _Skip("слишком много потоков GZIP")
                decoder = zlib.decompressobj(16 + zlib.MAX_WBITS)  # проверяет CRC32 и размер
            total = _inflate(decoder, data, total)
            if not decoder.eof:
                break
            data, decoder = decoder.unused_data, None
    if decoder is not None or not members:
        raise EOFError
    return f"GZIP, потоков {members}, CRC32"


def _png(stream: BinaryIO) -> str:
    if stream.read(8) != b"\x89PNG\r\n\x1a\n":
        raise ValueError
    decoder = zlib.decompressobj()
    total = 0
    for index in range(65536):
        length, kind = struct.unpack(">I4s", stream.read(8))
        if (index == 0) != (kind == b"IHDR") or (kind == b"IHDR" and length != 13) or (kind == b"IEND" and length):
            raise ValueError
        crc = zlib.crc32(kind)
        while length:
            data = stream.read(min(length, PART))
            if not data:
                raise EOFError
            length -= len(data)
            crc = zlib.crc32(data, crc)
            if kind == b"IDAT" and not decoder.eof:
                total = _inflate(decoder, data, total)
        if stream.read(4) != struct.pack(">I", crc):
            raise ValueError
        if kind == b"IEND":
            if not decoder.eof or not total:
                raise EOFError
            return "PNG, CRC32 блоков и Adler-32 изображения"
    raise _Skip("слишком много блоков PNG")


def check(basename: str, stream: BinaryIO) -> tuple[str, str]:
    """Проверить с начала потока, не закрывая его. Сообщения не содержат имён и данных файла."""
    kind = _format(basename)
    if kind is None:
        return "skip", "формат без поддерживаемой проверки"
    try:
        size = stream.seek(0, 2)
        stream.seek(0)
        if size > MAX_INPUT:
            raise _Skip("файл больше 64 МиБ")
        if kind == "ZIP":
            return "ok", _zip(stream, size)
        return "ok", _gzip(stream) if kind == "GZIP" else _png(stream)
    except _Skip as why:
        return "skip", str(why)
    except (NotImplementedError, zipfile.LargeZipFile, UnicodeError):
        return "skip", f"{kind}, неподдерживаемый вариант формата"
    except (zipfile.BadZipFile, EOFError, ValueError, struct.error, zlib.error, OverflowError):
        return "bad", f"{kind}, нарушена структура или не совпала контрольная сумма"
    except OSError:
        return "skip", "ошибка чтения локальной копии"
