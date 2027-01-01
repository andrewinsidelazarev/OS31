"""Синтетические ролики для стенда. У AVI параметры FTViewConvert в режиме VDAC4."""
import struct
import tempfile
import sys
from pathlib import Path

from ffmpeg import FFMPEG, ffmpeg

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
import v31


def stream(still=False, audio=True, wide=False) -> bytes:
    with tempfile.TemporaryDirectory() as folder:
        source = Path(folder) / "in.mkv"
        target = source.with_suffix(".v31")
        picture = "color=navy:" if still else "testsrc2="
        sound = ["-f", "lavfi", "-i", "sine=frequency=731:sample_rate=48000", "-c:a", "flac"] if audio else []
        size = "320x180" if wide else "160x120"
        ffmpeg("-f", "lavfi", "-i", f"{picture}size={size}:rate=24", *sound,
               "-t", 2, "-c:v", "ffv1", source)
        v31.convert(source, target, width=None if wide else 160, ffmpeg=FFMPEG)
        return target.read_bytes()


def avi(seconds=2, size="640x360", audio=True, pcm=False) -> bytes:
    # Индекс записывается только в файл, через stdout FFmpeg не может вернуться к заголовку AVI.
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "VDAC4.avi"
        sound = "-c:a libmp3lame -q:a 2 -ar 44100 -ac 2 -sample_fmt s16p" if audio else "-an"
        if pcm:
            sound = "-c:a pcm_u8 -ar 32000 -ac 1"
        ffmpeg("-f", "lavfi", "-i", f"testsrc2=size={size}:rate=24", "-f", "lavfi", "-i", "sine=frequency=700:sample_rate=44100",
               "-t", seconds, "-vf", f"fps=24,scale={size}:flags=lanczos,setsar=1,format=yuvj420p",
               *"-fps_mode cfr -avoid_negative_ts disabled -c:v mjpeg -huffman optimal -b:v 2800k -maxrate 3600k -bufsize 2800k".split(),
               *sound.split(), "-f", "avi", path)
        return path.read_bytes()


def opendml(clip: bytes) -> bytes:
    """Два тома AVI с настоящими таблицами OpenDML на маленьком файле. Обычно FFmpeg начинает AVIX за первым гигабайтом."""
    movi = clip.index(b"movi")
    head = bytearray(clip[:movi - 8])
    index = list(struct.iter_unpack("<4sIII", clip[clip.rindex(b"idx1") + 8:]))
    result = head
    tables = {b"00dc": [], b"01wb": []}
    for part in (index[:len(index) // 2], index[len(index) // 2:]):
        riff = 0
        if len(result) > movi:
            riff = len(result)
            result.extend(b"RIFF....AVIX")
        base = len(result) + 8
        result.extend(b"LIST....movi")
        pieces = {key: [] for key in tables}
        for tag, _, offset, size in part:
            pieces[tag].append(struct.pack("<II", len(result) - base + 8, size))
            start = movi + offset
            result.extend(clip[start:start + 8 + size + size % 2])
        for key, entries in pieces.items():
            body = struct.pack("<HBBI4sQI", 2, 0, 1, len(entries), key, base, 0) + b"".join(entries)
            tables[key].append(struct.pack("<QII", len(result), len(body) + 8, len(entries)))
            result.extend(b"ix" + key[:2] + struct.pack("<I", len(body)) + body)
        struct.pack_into("<I", result, base - 4, len(result) - base)
        struct.pack_into("<I", result, riff + 4, len(result) - riff - 8)
    at = 0
    for key, entries in tables.items():
        at = result.index(b"JUNK", result.index(b"strf", at))
        result[at:at + 4] = b"indx"
        body = struct.pack("<HBBI4s12x", 4, 0, 0, len(entries), key) + b"".join(entries)
        result[at + 8:at + 8 + len(body)] = body
    return bytes(result)


def tgv(frames=36, lines=126, audio=True) -> bytes:
    sound = ffmpeg("-f", "lavfi", "-i", "sine=frequency=440:sample_rate=32000", "-t", frames * 0.08192,
                   *"-ac 1 -c:a libmp3lame -b:a 64k -write_xing 0 -f mp3 pipe:1".split()) if audio else b""
    result = bytearray(512)
    result[:16] = b"TGA Video v0.2  "
    sectors = (len(sound) + 511) // 512
    struct.pack_into("<H", result, 16, sectors)
    struct.pack_into("<H", result, 32, lines)
    result.extend(sound.ljust(sectors * 512, b"\0"))
    for n in range(frames):
        result.extend(struct.pack("<HH", 0, (n % 32 << 10) | 31).ljust(512, b"\0"))
        result.extend(b"\1" * (lines * 256))
    return bytes(result)
