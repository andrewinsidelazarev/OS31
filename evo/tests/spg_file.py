"""Файлы SPG для проверок. Собирает их настоящий spgbld — тот же, которым собирают программы для Evo.

    file = build([Block(0xC000, 0x10, data), …], pack=MEGALZ, start=0x8000)
"""
import itertools
import msvcrt
import os
import random
import shutil
import subprocess
from dataclasses import dataclass
from pathlib import Path

HERE = Path(__file__).resolve().parent
# spgbld и mhmt лежат в репозитории VDAC4: https://github.com/andrewinsidelazarev/VDAC4
VDAC4 = Path(os.environ.get("VDAC4_DIR", r"E:\zx\Tang Nano 20k VDAC\VDAC4"))
SPGBLD = VDAC4 / "ESP32 S3 Zero N8R8" / "Network" / "ZiFi SPG" / "_spg"
WORK = Path(os.environ.get("SPG_TEST_DIR", r"E:\zx\cache\tmp\s31run\spg"))
PLAIN, MEGALZ, HRUST = range(3)
_number = itertools.count()


class _Tools:
    """Копия spgbld. Временные файлы он кладёт рядом с собой и под одними именами, поэтому копия — не в папке проекта, а
    работает в ней одна проверка за раз, даже если их запущено много."""

    def __enter__(self) -> Path:
        WORK.mkdir(parents=True, exist_ok=True)
        self.lock = open(WORK / "spgbld.lock", "w")
        while True:
            try:
                msvcrt.locking(self.lock.fileno(), msvcrt.LK_LOCK, 1)       # сам ждёт до десяти секунд
                break
            except OSError:
                pass
        if not (WORK / "spgbld" / "spgbld.exe").is_file():
            shutil.copytree(SPGBLD, WORK / "spgbld", dirs_exist_ok=True)
        return WORK / "spgbld"

    def __exit__(self, *_) -> None:
        self.lock.close()


@dataclass
class Block:
    address: int                        # в окне #C000, кратно 512
    page: int
    data: bytes


def code_like(seed: int, length: int) -> bytes:
    """Содержимое, похожее на программу: сжимается, но у каждого блока своё."""
    r = random.Random(seed * 7919 + length)
    words = [b"LD A,", b"CALL ", b"JR NZ,", b"#C000", b"PUSH HL", b"\0\0\0", b"\xFF\xFE", b"ORG "]
    out = bytearray()
    while len(out) < length:
        out += r.choice(words) + bytes([r.randrange(256)])
    return bytes(out[:length])


def build(blocks: list[Block], pack: int = PLAIN, start: int = 0x8000, stack: int = 0x5FFF, resident: int = 0x5B00,
          page3: int = 0, clock: int = 0, ei: bool = True) -> bytes:
    name = f"{os.getpid()}_{next(_number)}"
    WORK.mkdir(parents=True, exist_ok=True)
    lines = ["Desc = TEST", f"Start = #{start:04x}", f"Stack = #{stack:04x}", f"Resident = #{resident:04X}", f"Page3 = #{page3:02x}",
             f"Clock = {clock}", f"INT = {int(ei)}", "Pager = 0", ""]
    files = []
    for i, block in enumerate(blocks):
        path = WORK / f"{name}_{i}.bin"
        path.write_bytes(block.data)
        files.append(path)
        lines.append(f"Block = #{block.address:04x}, #{block.page:02x}, ../{path.name}")
    ini, out = WORK / f"{name}.ini", WORK / f"{name}.spg"
    ini.write_text("\n".join(lines) + "\n", encoding="ascii")
    with _Tools() as tools:
        env = dict(os.environ, PATH=f"{tools};{os.environ.get('PATH', '')}", TMP=str(tools), TEMP=str(tools))
        run = subprocess.run([str(tools / "spgbld.exe"), "-b", str(ini), str(out), "-c", str(pack)], cwd=tools, env=env, capture_output=True)
    if run.returncode or not out.exists():
        raise AssertionError((run.stdout + run.stderr).decode("cp866", errors="replace"))
    data = out.read_bytes()
    for path in (*files, ini, out):
        path.unlink()
    return data


def blocks_of(file: bytes) -> list[tuple[int, int, int, bytes]]:
    """Что лежит в файле: (адрес в странице, страница, упаковка, данные) — по порядку."""
    out, at = [], 1024
    for i in range(256):
        place, size, page = file[0x100 + 3 * i:0x103 + 3 * i]
        length = ((size & 31) + 1) * 512
        out.append(((place & 31) * 512, page, size >> 6, file[at:at + length]))
        at += length
        if place & 0x80:
            break
    return out
