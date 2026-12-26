"""Игры Evo с настоящей платы S31: служба evorun на плате → настоящая линия SPI → OS.SPG в эмуляторе Z80 на ПК.

Память, окна, порты и регистры у первой команды игры сверяются так же, как в test_run.py.

  tools/build.ps1 -Extra <копия tests/evo/modules, путь без пробелов> -Without console,tang,tangdisk,evocheck -Flash
  python gameboard.py [--port COM15] [--lose 0.05] [--noise 0.00001] [проверка…]
"""
import argparse
import struct
import sys
import time
import unittest
from pathlib import Path

from evoboard import Board, BoardWire

sys.modules.pop("bench")                                                                # test_run нужен другой bench, из tests/files

import test_run                                                                         # noqa: E402
from identity import ide_identity, sd_identity                                          # noqa: E402
from images import make                                                                 # noqa: E402
from os_model import SECOND                                                             # noqa: E402
from test_run import NEMO_M, NEMO_S, PAGE, SD1, SD2, SMUC_M, VARIABLES, Image, trd      # noqa: E402
from test_evorun import BLOBS, R                                                        # noqa: E402

BOARD: Board
OPTIONS: argparse.Namespace


def sectors_of(image: bytes, size: int) -> list:
    """Сектора файла такого размера из корня тома FAT16."""
    each, reserved, fats, entries, fat = image[13], *struct.unpack_from("<HBH", image, 14), struct.unpack_from("<H", image, 22)[0]
    root = reserved + fats * fat
    data = root + entries * 32 // 512
    records = (image[root * 512 + at:][:32] for at in range(0, entries * 32, 32))
    cluster, = [struct.unpack_from("<H", r, 26)[0] for r in records if r[0] not in (0, 0xE5) and r[11] != 0x0F and struct.unpack_from("<I", r, 28)[0] == size]
    found = []
    while cluster < 0xFFF8:
        found += [data + (cluster - 2) * each + i for i in range(each)]
        cluster, = struct.unpack_from("<H", image, reserved * 512 + cluster * 2)
    return found[:-(-size // 512)]


LAST_STEPS = {BLOBS[name][:2] for name in ("spg", "hob", "img")}                         # с чего начинается последний шаг запуска
assert BLOBS["emu"][:2] not in LAST_STEPS


def at_last_step(e) -> bool:
    """Стоит ли в окне #0000 последний шаг. В какой странице он лежит, решает служба."""
    kind, page = e._wanted(0)
    return kind == "ram" and e.page(page)[:2] in LAST_STEPS


class Player:
    """Вместо службы evorun на ПК — та, что на плате."""

    def __init__(self, test) -> None:
        self.test = test

    def start(self, path: str, choice: int = R["USUAL"]) -> None:
        self.test.launch(path, choice)


class GameTest(test_run.ProgramsTest):
    def setUp(self) -> None:
        self.player = Player(self)

    def tearDown(self) -> None:
        pass

    def begin_with(self, device: int, tree: dict, kind: str = "fat16", **options):
        self.how = device, tree, kind, options                                          # что запускать, скажет launch
        self.last = self.computer(device)
        return self.last

    def image(self, path: str, choice: int) -> bytes:
        _, tree, kind, options = self.how
        return make(kind, tree | {"RUN.TXT": f"{path}\n{choice:08x}".encode()}, **options)

    def launch(self, path: str, choice: int) -> None:
        device, image = self.how[0], self.image(path, choice)
        e, before = self.last, len(BOARD.lines)
        blocks = e.disk[device] = Image(image, 1 << 17)
        if device in (SD1, SD2):
            card = e.sd[device == SD2]
            card.blocks = blocks
            sd_identity(card, blocks.sectors, 1000 + device)
        else:
            disk = (e.nemo if device in (NEMO_M, NEMO_S) else e.smuc).disks[(device - 1) % 3 & 1]
            disk.blocks = blocks
            ide_identity(disk, blocks.sectors, f"SN{device}")
        e.nvram[0xB2] = device
        e.ram[0x12 * PAGE:0x12 * PAGE + 1036] = VARIABLES + b"TS-BIOS vars"
        wire = e.slave = BoardWire(BOARD, e, OPTIONS.lose, OPTIONS.noise)
        e.start_agent(self.code)
        e.watch_ints = False                                                            # на время вызовов прерывания запрещены нарочно
        self.memory = [e.page(page) for page in range(256)]
        e.machine.set_breakpoint(0)                                                     # последний шаг запуска начинается с адреса 0
        end = time.time() + 40
        while (at := e.advance(e.now + SECOND // 500, (0,))) is None or not at_last_step(e):
            if at is not None:
                e.machine.clear_breakpoint(0)                                           # в другой странице с 0 начинается вызов: идти дальше
                e.step()
                e.machine.set_breakpoint(0)
            BOARD.read_log()
            lines = BOARD.lines[before:]
            self.assertFalse(any("=== failed" in line for line in lines), lines[-8:])
            self.assertLess(time.time(), end, lines[-12:])
        e.machine.clear_breakpoint(0)
        time.sleep(0.3)
        BOARD.read_log()
        lines = BOARD.lines[before:]
        self.assertTrue(any("=== started" in line for line in lines), lines[-12:])
        for line in lines:
            if any(word in line for word in ("=== ", "loading", "loaded", "trying again")):
                print("   ", line)
        if wire.lost or wire.spoiled:
            print(f"    не дошло концов блоков {wire.lost}, испорчено посылок {wire.spoiled}")

    def test_trd(self) -> None:
        self.program = lambda *_: Late(self)
        super().test_trd()

    test_trd_from_a_disk_of_the_os = test_code_is_built_from_these_sources = None       # это — на ПК

    def test_trd_in_memory(self) -> None:
        """SMUC виртуальному дисководу недоступен: дискета — в памяти."""
        file = trd(100 * 1024)
        e = self.begin_with(SMUC_M, {"a.trd": file}, scatter=5)
        self.player.start("/evo/a.trd")
        disk = bytearray(b"".join(self.memory[0xC0:0xE8]))
        disk[:len(file)] = file
        self.check_disk(e, (0, 0, 0, 1), 5, b"a.trd", {0xC0 + i: disk[i * PAGE:(i + 1) * PAGE] for i in range(40)})


class Late:
    """test_run спрашивает, где файл, до запуска, а образ диска готовится в launch: собрать такой же заранее."""

    def __init__(self, test) -> None:
        self.test = test

    def open_file(self, path: str) -> tuple:
        return path, 0

    def where(self, path: str) -> tuple:
        return [(sector, 1) for sector in sectors_of(self.test.image(path, 0), len(self.test.how[1][path.rsplit("/", 1)[1]]))], 0


def main() -> int:
    global BOARD, OPTIONS
    options = argparse.ArgumentParser()
    options.add_argument("--port", default="COM15")
    options.add_argument("--log", type=Path, default=Path(r"E:\zx\cache\tmp\s31os\gameboard.log"))
    options.add_argument("--lose", type=float, default=0)
    options.add_argument("--noise", type=float, default=0)
    options.add_argument("names", nargs="*")
    OPTIONS = options.parse_args()
    BOARD = Board(OPTIONS.port, OPTIONS.log)
    BOARD.restart()
    names = [f"GameTest.{name}" for name in OPTIONS.names] or None
    loader = unittest.defaultTestLoader
    suite = loader.loadTestsFromNames(names, sys.modules[__name__]) if names else loader.loadTestsFromTestCase(GameTest)
    result = unittest.TextTestRunner(verbosity=2, stream=sys.stdout).run(suite)
    print(f"обменов {BOARD.turns}, переспрошено у моста {BOARD.again}")
    return not result.wasSuccessful()


if __name__ == "__main__":
    sys.exit(main())
