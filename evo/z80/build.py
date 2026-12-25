#!/usr/bin/env python3
"""Сборка программ Z80 OS31 для ZX Evolution.

    python build.py [--out ПАПКА]

Что собирает (ассемблером sjasmplus) и куда это кладут на загрузочном устройстве Evo:

    boot.$C — загрузчик ОС (boot.asm), в корень диска: его запускает TS-BIOS;
    OS.SPG  — агент ОС (os.asm), в папку /zifi/: его запускает загрузчик.

И готовые куски для службы evorun — она запускает программы Evo и кладёт эти куски в память Evo сама:

    spg.bin — страница окна #0000 для SPG: последний шаг (#0000), перенос страниц (#0C00), распаковщики MegaLZ (#0D00)
              и Hrust (#0E00);
    hob.bin — последний шаг hobeta (fin_hob.asm);
    img.bin — последний шаг дискеты (fin_img.asm);
    emu.bin, mod.bin, qc.bin — виртуальный дисковод плагина WC «TR-DOS Mounter», без изменений: эмулятор
              контроллера, модуль 2 и загрузчик QC (откуда они — shared/wc/README.md).

Без --out куски ложатся сразу в службу: os/modules/evorun/blobs.

Общие файлы Z80 (загрузчик SPG, драйвер карты SD, канал до ESP) лежат в shared: такие же стоят в коммандере
VDAC4 для ESP32-S3. Результат — в evo/build (или в папке --out).

ЗАГОЛОВОК HOBETA (boot.$C), 17 байтов: имя (8 букв), вид (1 буква), адрес загрузки (2 байта), длина (2),
ноль, длина в секторах TR-DOS по 256 байтов, контрольная сумма (2). TS-BIOS смотрит только на адрес: длину он
берёт из FAT. Остальное заполняем правильно — файл откроют и другие программы.

ФАЙЛ SPG (OS.SPG): заголовок 1024 байта и блоки памяти. Формат описан в shared/z80/spg_load.asm. У агента
блок один, без упаковки: страница 2 с адреса #8000.

На диск C: ничего не пишется.
"""
import os
import struct
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
SHARED_Z80 = HERE / "shared"
LOAD = 0x8000                           # адрес из boot.asm и os.asm (org)
SPG_STACK = 0xC000                      # стек агента (os.asm, STACK_TOP)
SPG_RESIDENT = 0x5B00                   # сюда загрузка SPG кладёт 15 байтов последнего шага
MOUNTER = SHARED_Z80 / "wc"
BLOBS = HERE.parents[1] / "os" / "modules" / "evorun" / "blobs"


def find_sjasm() -> str:
    """Ассемблер: переменная SJASMPLUS или обычное место на этой машине."""
    for cand in (os.environ.get("SJASMPLUS"), r"E:\zx\z80\zuma\sjasmplus.exe"):
        if cand and Path(cand).is_file():
            return cand
    raise SystemExit("sjasmplus.exe не найден (переменная SJASMPLUS)")


def hobeta(name: str, kind: str, start: int, code: bytes) -> bytes:
    """Файл hobeta: заголовок и код, дополненный нулями до целого сектора TR-DOS."""
    sectors = (len(code) + 255) // 256
    head = name.ljust(8).encode("ascii") + kind.encode("ascii") + struct.pack("<HHBB", start, len(code), 0, sectors)
    total = sum(byte * 257 + i for i, byte in enumerate(head)) & 0xFFFF
    return head + struct.pack("<H", total) + code.ljust(sectors * 256, b"\0")


def spg(name: str, code: bytes) -> bytes:
    """Файл SPG 1.0 из одного блока: страница 2, адрес #8000. Дата в заголовке — нулевая: одинаковые
    исходники дают одинаковый файл, и ESP может сверять его по SHA-256."""
    blocks = -(-len(code) // 512)
    assert blocks <= 32, "блок SPG — не длиннее страницы"
    head = bytearray(1024)
    head[0x00:0x20] = name.encode("ascii").ljust(32, b"\0")
    head[0x20:0x2C] = b"SpectrumProg"
    head[0x2C] = 0x10                                                   # версия 1.0
    struct.pack_into("<HHBB", head, 0x30, LOAD, SPG_STACK, 0, 2)        # запуск, стек, страница окна #C000;
    struct.pack_into("<H", head, 0x38, SPG_RESIDENT)                    # 2 — 14 МГц, прерывания запрещены
    struct.pack_into("<H", head, 0x3A, 1)                               # блоков (так пишет и spgbld)
    head[0x100:0x103] = bytes([0x80, blocks - 1, 2])                    # последний блок, адрес #C000 страницы 2
    return bytes(head) + code.ljust(blocks * 512, b"\0")


def assemble(source: str, out: Path, *options: str) -> bytes | None:
    """Собрать source; рядом с двоичным файлом — таблица символов и листинг. None — ошибка."""
    name = Path(source).stem
    code_file = out / f"{name}.bin"
    run = subprocess.run([find_sjasm(), "--nologo", *options, f"--inc={SHARED_Z80}", f"--raw={code_file}",
                          f"--sym={out / f'{name}.sym'}", f"--lst={out / f'{name}.lst'}", str(HERE / source)],
                         cwd=HERE, capture_output=True)
    text = (run.stdout + run.stderr).decode("utf-8", errors="replace")
    (out / f"{name}.log").write_text(text, encoding="utf-8")
    if run.returncode or "warning[" in text:
        print(text)
        return None
    return code_file.read_bytes()


def symbols(path: Path) -> dict[str, int]:
    """Таблица символов sjasmplus: «Имя: EQU 0x0000ABCD»."""
    out = {}
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        name, _, value = line.partition(": EQU ")
        if value:
            out[name] = int(value, 16)
    return out


def blobs(out: Path) -> dict[str, bytes] | None:
    """Куски для службы evorun. None — ошибка."""
    # предупреждение rdlow — «чтение по адресу ниже #0100»: у последних шагов там свои ячейки, они и живут с адреса 0
    code = {name: assemble(f"fin_{name}.asm", out, "-Wno-rdlow") for name in ("spg", "hob", "img")}
    if None in code.values():
        return None
    # из загрузчика SPG нужны четыре куска — на тех местах страницы, где их ждут
    s = symbols(out / "fin_spg.sym")
    page = bytearray(s["LDR_HDR"])                                      # дальше — место заголовка SPG
    for first, end, place in (("LdrCode", "LdrCodeEnd", 0), ("MlzCode", "MlzCodeEnd", s["LDR_MLZ"]),
                              ("HrustCode", "HrustCodeEnd", s["LDR_HRUST"]), ("SpreadCode", "SpreadCodeEnd", s["SPREAD_AT"])):
        piece = code["spg"][s[first] - LOAD:s[end] - LOAD]
        page[place:place + len(piece)] = piece
    result = {"spg.bin": bytes(page), "hob.bin": code["hob"], "img.bin": code["img"]}
    for name, file in (("emu.bin", "EMU.CCB"), ("mod.bin", "MN3O.CCB"), ("qc.bin", "QC311.CCB")):
        result[name] = (MOUNTER / file).read_bytes()
    return result


def main() -> int:
    args = sys.argv[1:]
    out, pieces_to = HERE.parent / "build", BLOBS
    if args[:1] == ["--out"] and len(args) == 2:
        out = pieces_to = Path(args[1]).resolve()
    elif args:
        print(__doc__)
        return 1
    out.mkdir(parents=True, exist_ok=True)
    boot, agent = assemble("boot.asm", out), assemble("os.asm", out)
    pieces = blobs(out)
    if boot is None or agent is None or pieces is None:
        return 1
    (out / "boot.$C").write_bytes(hobeta("boot", "C", LOAD, boot))
    (out / "OS.SPG").write_bytes(spg("OS31", agent))
    pieces_to.mkdir(parents=True, exist_ok=True)
    for name, data in pieces.items():
        (pieces_to / name).write_bytes(data)
    print(f"boot.$C: код {len(boot)} байт с #{LOAD:04X}")
    print(f"OS.SPG: код {len(agent)} байт с #{LOAD:04X}")
    print("куски evorun: " + ", ".join(f"{name} {len(data)}" for name, data in pieces.items()))
    return 0


if __name__ == "__main__":
    sys.exit(main())
