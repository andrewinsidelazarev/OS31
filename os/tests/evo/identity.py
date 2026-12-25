"""Паспорта дисков Evo: что отвечают карта SD и диск IDE на вопрос «кто ты»."""
import struct

from evo_model import IdeDisk, SdCard


def sd_identity(card: SdCard, sectors: int, serial: int, name: bytes = b"SDTST") -> None:
    """CSD и CID карты, как их отдаёт настоящая."""
    csd = bytearray(16)
    if card.high_capacity:
        assert sectors % 1024 == 0
        csd[0] = 0x40
        size = sectors // 1024 - 1
        csd[7], csd[8], csd[9] = size >> 16 & 0x3F, size >> 8 & 0xFF, size & 0xFF
        csd[5] = 0x59
    else:                                       # 2^(7+2) блоков по 512 на единицу размера
        assert sectors % 512 == 0 and sectors // 512 <= 4096
        size = sectors // 512 - 1
        csd[5] = 0x59
        csd[6], csd[7], csd[8] = size >> 10 & 3, size >> 2 & 0xFF, (size & 3) << 6
        csd[9], csd[10] = 3, 0x80
    card.csd = bytes(csd)
    card.cid = b"\x03SD" + name + b"\x10" + struct.pack(">I", serial) + b"\x01\x8A\xFF"


def ide_text(text: str, length: int) -> bytes:
    raw = text.ljust(length).encode("ascii")
    return bytes(raw[i ^ 1] for i in range(length))


def ide_identity(disk: IdeDisk, sectors: int, serial: str, flush: bool = True) -> None:
    words = bytearray(512)
    words[20:40] = ide_text(serial, 20)
    words[54:94] = ide_text("TEST DISK 8GB", 40)
    struct.pack_into("<I", words, 120, sectors)
    struct.pack_into("<H", words, 166, 0x4000 | (0x1000 if flush else 0))
    disk.identity = bytes(words)
