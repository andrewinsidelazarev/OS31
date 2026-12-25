"""Программа SPG из пяти блоков, на которой проверяется загрузчик; такая же — в проверках коммандера VDAC4."""
import os
import random
import subprocess
from pathlib import Path

from spg_file import SPGBLD as SPGBLD_DIR

SPG_WORK = Path(os.environ.get("SPG_TEST_DIR", r"E:\zx\cache\tmp\s31run\spg"))
SYSCONFIG, CACHECONF, VPAGE, DMANUM = 0x20AF, 0x2BAF, 0x01AF, 0x28AF
STUB_DI = bytes([0x01, 0xAF, 0x21, 0x3E, 0x01, 0xED, 0x79, 0x06, 0x10, 0x3E, 0x03, 0xED, 0x79, 0xF3, 0xE9])

START, STACK, RESIDENT, PAGE3_AT_START, CLOCK = 0x8000, 0x5FFF, 0x5B00, 0x10, 1
# (адрес в окне #C000, страница, длина) — блоки тестовой программы
BLOCKS = [(0xC000, 0x02, 8192), (0xC000, 0x05, 6912), (0xE000, 0x00, 4096),
          (0xC000, 0x10, 16384), (0xFE00, 0xDF, 512)]


def block_data(index: int, length: int) -> bytes:
    """Содержимое блока: похоже на код (сжимается), но у каждого блока своё."""
    r = random.Random(index * 7919 + length)
    words = [b"LD A,", b"CALL ", b"JR NZ,", b"#C000", b"PUSH HL", b"\0\0\0", b"\xFF\xFE", b"ORG "]
    out = bytearray()
    while len(out) < length:
        out += r.choice(words) + bytes([r.randrange(256)])
    return bytes(out[:length])


def build_spg(name: str, pack: int, ei: bool = True) -> bytes:
    """SPG из BLOCKS настоящим spgbld; pack — его ключ -c (0 — нет, 1 — MegaLZ, 2 — Hrust)."""
    SPG_WORK.mkdir(parents=True, exist_ok=True)
    lines = ["Desc = TEST", f"Start = #{START:04x}", f"Stack = #{STACK:04x}", f"Resident = #{RESIDENT:04X}",
             f"Page3 = #{PAGE3_AT_START:02x}", f"Clock = {CLOCK}", f"INT = {1 if ei else 0}", "Pager = 0", ""]
    for i, (addr, page, length) in enumerate(BLOCKS):
        path = SPG_WORK / f"{name}_b{i}.bin"
        path.write_bytes(block_data(i, length))
        rel = os.path.relpath(path, SPGBLD_DIR).replace(os.sep, "/")
        lines.append(f"Block = #{addr:04x}, #{page:02x}, {rel}")
    ini = SPG_WORK / f"{name}.ini"
    ini.write_text("\n".join(lines) + "\n", encoding="ascii")
    out = SPG_WORK / f"{name}.spg"
    env = dict(os.environ, PATH=f"{SPGBLD_DIR};{os.environ.get('PATH', '')}",
               TMP=str(SPG_WORK), TEMP=str(SPG_WORK))
    run = subprocess.run([str(SPGBLD_DIR / "spgbld.exe"), "-b", str(ini), str(out), "-c", str(pack)],
                         cwd=SPGBLD_DIR, env=env, capture_output=True)
    if run.returncode or not out.exists():
        raise AssertionError((run.stdout + run.stderr).decode("cp866", errors="replace"))
    return out.read_bytes()


def block_sectors(data: bytes) -> list[int]:
    out = []
    for i in range(256):
        b0, b1 = data[0x100 + 3 * i], data[0x101 + 3 * i]
        out.append((b1 & 0x1F) + 1)
        if b0 & 0x80:
            break
    return out
