"""Запуск программ Evo целиком: служба evorun → настоящая OS.SPG в эмуляторе Z80 → код последнего шага → программа.

Служба evo здесь — на Python: передаёт приказы OS.SPG как есть (сама она проверена в test_link.py), а диски Evo читают настоящие службы evodisk
и files. Проверка доходит до первой команды программы и сверяет всё, что та увидит: память, окна, порты и регистры. Чего ждать — известно по
запуску тех же файлов в коммандере, который проверен на плате (Commander/tests/test_*_run_z80.py).
"""
import os
import struct
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
TESTS, BOARD = HERE.parent, HERE.parents[2]
sys.path[:0] = [str(TESTS / name) for name in ("evorun", "wc", "files", "host")] + [str(BOARD / "evo" / "tests"), str(HERE)]

import spg_file                                                                         # noqa: E402
import test_os_z80 as base                                                              # noqa: E402
import test_wc                                                                          # noqa: E402
from evo_model import PAGE, Blocks                                                      # noqa: E402
from host import ABI, Module                                                            # noqa: E402
from identity import ide_identity, sd_identity                                          # noqa: E402
from images import make                                                                 # noqa: E402
from os_model import EvoOs                                                              # noqa: E402
from programs import catalog, hobeta, noise, scl, trd                                   # noqa: E402
from test_evorun import BLOBS, O, Player                                                # noqa: E402
from test_os_z80 import NEMO_M, NEMO_S, SD1, SD2, SMUC_M                                # noqa: E402

VCONFIG, VPAGE, SYSCONFIG, MEMCONFIG, CACHECONF, PAGE0, PAGE3, FDD_VIRT = (0x00AF, 0x01AF, 0x20AF, 0x21AF, 0x2BAF, 0x10AF, 0x13AF, 0x29AF)
OWN = (2, *range(0xE8, 0xF0))                                                           # здесь живёт сама OS.SPG
VARIABLES = noise(1024, 77)                                                              # системные переменные Бейсика
SPARE = (0xF4, 0xF5, 0xF6, 0xF7)                                                        # а здесь — то, чем загружают


class Machine(EvoOs):
    """У TS-Conf порт #7FFD выбирает и страницу окна #C000."""

    def write_port(self, port: int, value: int) -> None:
        super().write_port(port, value)
        if port == 0x7FFD:
            self.map[3] = value & 7
            self._remap()


class Image(Blocks):
    """Диск с содержимым из файла."""

    def __init__(self, image: bytes, sectors: int) -> None:
        super().__init__(sectors)
        self.image = image

    def read(self, lba: int) -> bytes | None:
        if lba not in self.data and lba < len(self.image) // 512:
            self.data[lba] = self.image[lba * 512:lba * 512 + 512]
        return super().read(lba)


class Evo(test_wc.Evo):
    """Служба evo: вопросы и приказы уходят настоящей OS.SPG."""

    machine: Machine | None = None

    def answer(self, r, data) -> tuple:
        code, arg = r.code, list(r.arg)
        if code == ABI["EVO_STATE"]:
            return 0, (self.number, self.boot, 0x0003, 60000), b""
        if code == ABI["EVO_WATCH"]:
            return super().answer(r, data)
        bad = lambda why: (test_wc.E["IO"], (why,), b"")                                # noqa: E731
        wanted = arg[1] if code == ABI["EVO_ORDER"] else arg[3]
        if not self.number or wanted not in (0, self.number):
            return bad(ABI["EVO_E_SESSION"])
        e = self.machine
        if code == ABI["EVO_READ"]:
            result, out = e.read(*arg[:3], seconds=20)
        elif code in (ABI["EVO_WRITE"], ABI["EVO_STORE"]):
            result, out = e.write(arg[0], arg[1], data, 20), b""
        elif arg[0] == O["START"]:                                                      # ответ уходит до запуска; остановиться на первой команде последнего шага
            e.watch_ints = False
            e.app.done.clear()
            e.send(O["START"], b"\xFE" + data)
            e.go([0], 20_000_000)
            (_, result, out), = e.app.done
            self.end()
        else:
            e.watch_ints = arg[0] != O["CALL"]                                          # на время вызова прерывания запрещены нарочно
            result, out = e.order(arg[0], data, 20)
            e.watch_ints = True
        return bad(result) if result else (0, (), out)


class ProgramsTest(test_wc.EvoFilesTest):
    MACHINE = Machine
    computer = base.OsTest.disks

    @classmethod
    def setUpClass(cls) -> None:
        base.OsTest.setUpClass.__func__(cls)

    def setUp(self) -> None:
        real, test_wc.Evo = test_wc.Evo, Evo                                            # стенд дисков создаёт Evo сам
        try:
            super().setUp()
        finally:
            test_wc.Evo = real
        self.service = Module("evorun")
        self.player = Player()
        self.processes.append(self.player)

    def tearDown(self) -> None:
        self.assertEqual(self.service.faults(), 0)
        self.service.stop()
        super().tearDown()

    def begin_with(self, device: int, tree: dict, kind: str = "fat16", **options) -> Machine:
        """Включить Evo с таким диском и дождаться его в ОС."""
        if self.evo.number:
            self.evo.end()
        self.wait(lambda: list(self.app.volumes()) == ["sys"])
        e = self.computer(device)
        image = make(kind, tree, **options)
        blocks = e.disk[device] = Image(image, 1 << 17)
        if device in (SD1, SD2):
            card = e.sd[device == SD2]
            card.blocks = blocks
            sd_identity(card, blocks.sectors, 1000 + device)
        else:
            disk = (e.nemo if device in (NEMO_M, NEMO_S) else e.smuc).disks[(device - 1) % 3 & 1]
            disk.blocks = blocks
            ide_identity(disk, blocks.sectors, f"SN{device}")
        e.ram[0x12 * PAGE:0x12 * PAGE + 1036] = VARIABLES + b"TS-BIOS vars"             # их копию оставляет загрузчик ОС
        e.start_agent(self.code)
        e.until(lambda: e.app.alives)
        self.memory = [e.page(page) for page in range(256)]                             # что лежало в памяти до запуска
        self.evo.machine = e
        self.evo.boot = device
        self.evo.count = getattr(self.evo, "count", 0) + 1
        self.evo.number = self.evo.count - 1
        self.begin(device)
        return e

    def finish(self, e: Machine, address: int, last: int = 0xF7) -> None:
        """Дойти до первой команды программы."""
        self.assertEqual((e.machine.pc, e._wanted(0)), (0, ("ram", last)))
        e.step()                                                                        # Бейсик 128 начинается с того же адреса 0
        e.go([address], 20_000_000)
        self.assertEqual(e._wanted(0)[0], "rom")

    def pages(self, e: Machine, want: dict) -> None:
        """Эти страницы — такие, а остальные такие же, какими были до запуска."""
        for page in range(256):
            if page in want or page not in (*OWN, *SPARE):
                got, wanted = e.page(page), bytes(want.get(page, self.memory[page]))
                if got != wanted:
                    bad = next(i for i in range(PAGE) if got[i] != wanted[i])
                    self.fail(f"страница #{page:02X}, байт #{bad:04X}: #{got[bad]:02X} вместо #{wanted[bad]:02X}")

    def registers(self, e: Machine, pc: int, sp: int | None, i: int, ei: bool = False) -> None:
        m = e.machine
        self.assertEqual((m.pc, m.iy, m.alt_hl, m.i, m._Z80State__int_mode[0], bool(m.iff1)), (pc, 0x5C3A, 0x2758, i, 1, ei))
        if sp is not None:
            self.assertEqual(m.sp, sp)

    def ports(self, e: Machine, **want) -> None:
        got = {name: e.outs.get(globals()[name], [None])[-1] for name in want}
        self.assertEqual(got, want)
        self.assertEqual((e.hsint, e.vsint), (0, 0))

    # ---- SPG ----

    def check_spg(self, device: int, pack: int, ei: bool, **options) -> None:
        blocks = [spg_file.Block(0xC000, 2, spg_file.code_like(1, 8192)), spg_file.Block(0xC000, 5, spg_file.code_like(2, 6912)), spg_file.Block(0xE000, 0, spg_file.code_like(3, 4096)),
                  spg_file.Block(0xC000, 0x10, spg_file.code_like(4, 16384)), spg_file.Block(0xFA00, 0xDF, spg_file.code_like(5, 1536))]
        file = spg_file.build(blocks, pack, start=0x8000, stack=0x5FFF, resident=0x5B00, page3=0x10, clock=1, ei=ei)
        e = self.begin_with(device, {"Папка": {"игра.spg": file}}, **options)
        self.player.start("/evo/Папка/игра.spg")
        self.finish(e, 0x8000)
        self.registers(e, 0x8000, 0x5FFF, 0x3F, ei)
        self.assertEqual((e.map, e.memconfig), ([3, 5, 2, 0x10], 1))
        self.ports(e, VCONFIG=0, VPAGE=5, SYSCONFIG=1, CACHECONF=0, MEMCONFIG=1)
        want = {page: bytearray(PAGE) if page in (2, 5) else bytearray(self.memory[page]) for page in (0, 2, 5, 0x10, 0xDF)}
        for block in blocks:
            place = want[block.page]
            place[block.address - 0xC000:block.address - 0xC000 + len(block.data)] = block.data
        stub = bytes([0x01, 0xAF, 0x21, 0x3E, 0x01, 0xED, 0x79, 0x06, 0x10, 0x3E, 0x03, 0xED, 0x79, 0xFB if ei else 0xF3, 0xE9])
        want[5][0x1B00:0x1B00 + len(stub)] = stub
        self.pages(e, want)

    def test_spg_plain(self) -> None:
        self.check_spg(SD1, spg_file.PLAIN, True, scatter=1)

    def test_spg_megalz(self) -> None:
        self.check_spg(NEMO_M, spg_file.MEGALZ, False)

    def test_spg_hrust(self) -> None:
        self.check_spg(SMUC_M, spg_file.HRUST, True, scatter=2)

    def test_spg_in_any_page(self) -> None:
        """Turtles, HMM2 и другие большие игры занимают и страницы OS.SPG, и те, где обычно стоит загрузчик."""
        for pack, high in ((spg_file.PLAIN, (*range(0xE6, 0xF1), 0xF4, 0xF5, 0xF6, 0xF7)), (spg_file.MEGALZ, (0xE8, 0xEF, 0xF5)), (spg_file.HRUST, (0xE9, 0xEE, 0xF7, 0xFF))):
            with self.subTest(pack=pack):
                pages = (2, 5, 0, *high)
                data = {page: spg_file.code_like(page, PAGE if page != 5 else 8192) for page in pages}
                file = bytearray(spg_file.build([spg_file.Block(0xC000, 0x10 + i, data[page]) for i, page in enumerate(pages)], pack, start=0x8000, resident=0x7F00, page3=high[0]))
                for i, page in enumerate(pages):                                        # spgbld такие страницы ставить отказывается
                    self.assertEqual(file[0x102 + 3 * i], 0x10 + i)
                    file[0x102 + 3 * i] = page
                e = self.begin_with(SD1, {"игра.spg": bytes(file)}, scatter=5)
                self.player.start("/evo/игра.spg")
                last = 0xF7 if 0xF7 not in pages else 0xFF if 0xFF not in pages else 0xFE
                self.finish(e, 0x8000, last)
                self.registers(e, 0x8000, 0x5FFF, 0x3F, True)
                self.assertEqual((e.map, e.memconfig), ([3, 5, 2, high[0]], 1))
                for page in pages:
                    got, want = e.page(page), bytes(data[page]).ljust(PAGE, b"\0")
                    if page == 5:
                        got, want = got[:0x3F00], want[:0x3F00]                         # выше — последние 15 байтов загрузчика
                    self.assertEqual(got == want, True, hex(page))
                free = range(0xE0, 0x100)                                               # здесь служба выбирает место для своего
                for page in range(256):
                    if page not in pages and page not in free:
                        self.assertEqual(e.page(page) == self.memory[page], True, hex(page))

    # ---- hobeta ----

    def test_hobeta(self) -> None:
        tail = None
        for start, size in ((0x6000, 0x9FFF), (0x7FF0, 40), (0xBFFF, 700), (0xF000, 0x2000)):
            with self.subTest(hex(start)):
                code = noise(size, start)
                e = self.begin_with(SD2, {"GAME.$C": hobeta(start, code)}, scatter=size)
                self.player.start("/evo/GAME.$C")
                self.finish(e, start)
                self.registers(e, start, 0x6000, 63)
                self.assertEqual((e.map[1:], e.memconfig, e._wanted(0)), ([5, 2, 0], 1, ("rom", 3)))
                self.ports(e, VCONFIG=0, VPAGE=5, SYSCONFIG=0, CACHECONF=0, MEMCONFIG=1, PAGE0=0)
                self.assertEqual((e.outs[0xFD][-1], e.outs[0xEFF7][-1], e.border[-1]), (16, 0, 0))
                memory = bytearray(bytes(2 * PAGE) + self.memory[0])
                memory[start - 0x4000:start - 0x4000 + size] = code[:0x10000 - start]
                got = e.page(5)
                self.assertEqual(got[0x1800:0x1B00], bytes(0x300))                      # атрибуты — чёрные
                self.assertEqual(got[0x1C00:0x1FF0], VARIABLES[:0x3F0])
                self.assertEqual(got[0x1FFE:0x2000], struct.pack("<H", start))          # адрес запуска — на стеке
                tail = tail or got[0x1B00:0x1B80]
                self.assertEqual(got[0x1B00:0x1B80], tail)
                self.pages(e, {5: got, 2: memory[PAGE:2 * PAGE], 0: memory[2 * PAGE:]})
                if start < 0x8000:
                    self.assertEqual(got[start - 0x4000:start - 0x4000 + size], code[:0x8000 - start])

    # ---- Дискеты ----

    def check_disk(self, e: Machine, choice: tuple, drive: int, name: bytes, more: dict, by_blocks: int = 1) -> None:
        way, clock, cache, memory = choice
        address = (0xC000, 0x3D2F, 0)[way]
        self.finish(e, address)
        self.registers(e, address, None, 63)
        self.assertEqual((e.map[1:], e._wanted(0)), ([5, 2, 7 if way == 0 else 0], ("rom", 2)))
        color = 0 if way == 0 else 7
        self.ports(e, VCONFIG=0, VPAGE=5, SYSCONFIG=clock | cache << 2, MEMCONFIG=memory << 6, PAGE0=0, FDD_VIRT=1, PAGE3=0)
        self.assertEqual((e.border[-1], e.nvram[0xB0], e.outs[0xEFF7][-1]), (color, 1, 0))
        if way == 0:
            self.assertEqual(e.nvram[0x10], 0)
        if way == 1:                                                                    # RET в ПЗУ TR-DOS уходит на 0
            self.assertEqual(e.page(5)[e.machine.sp - 0x4000:][:2] if e.machine.sp < 0x8000 else e.page(2)[e.machine.sp - 0x8000:][:2], b"\0\0")
        module = bytearray(BLOBS["mod"].ljust(8192, b"\0"))
        module[8:14] = bytes([drive, 0xFF, 0xFF, 0xFF, by_blocks, by_blocks])
        module[0x20:0x60] = name.ljust(16) + b"\xFF" * 48
        screen = e.page(5)
        self.assertEqual(screen[0x1800:0x1B00], bytes([color * 9]) * 0x300)
        self.assertEqual(screen[0x1C00:0x1FF0], VARIABLES[:0x3F0])
        want = {5: screen, 0xFF: e.page(0xFF), 0xFE: bytes(module) + self.memory[0xFE][8192:]}
        self.assertEqual(e.page(0xFF)[:0x3000], BLOBS["emu"][:0x3000])                  # дальше у эмулятора свои переменные: он уже настроен
        self.assertEqual(e.outs[0xEF][:1], [0x83])
        if way == 0:
            want[7] = BLOBS["qc"].ljust(PAGE, b"\0")
        self.pages(e, want | more)

    def test_trd(self) -> None:
        file = trd(200 * 1024)
        for device, drive, choice in ((SD1, 3, (0, 0, 0, 1)), (NEMO_S, 2, (1, 2, 1, 0)), (SD2, 8, (2, 3, 0, 3))):
            with self.subTest(device=device):
                e = self.begin_with(device, {"Elite 1.trd": file}, scatter=device + 7)
                reader = self.program("files disk")
                pieces, _ = reader.where(reader.open_file("/evo/Elite 1.trd")[0])
                sectors = [first + i for first, count in pieces for i in range(count)]
                self.player.start("/evo/Elite 1.trd", int.from_bytes(bytes(choice), "little"))
                table = struct.pack(f"<{len(sectors)}I", *sectors).ljust(8192, b"\xFF") + self.memory[0xFC][8192:]
                self.check_disk(e, choice, drive, b"Elite 1.trd", {0xFC: table})

    def test_scl(self) -> None:
        file = scl([(b"boot    ", 20), (b"level1  ", 200), (b"level2  ", 255)])
        e = self.begin_with(NEMO_M, {"pack.scl": file}, scatter=3)
        self.player.start("/evo/pack.scl")
        disk = bytearray(b"".join(self.memory[0xC0:0xE8]))
        disk[:0x900] = catalog(file)
        data = file[9 + 14 * 3:]
        disk[4096:4096 + len(data)] = data
        self.check_disk(e, (0, 0, 0, 1), 5, b"pack.scl", {0xC0 + i: disk[i * PAGE:(i + 1) * PAGE] for i in range(40)})

    def test_trd_from_a_disk_of_the_os(self) -> None:
        """Файл не на Evo: дискета целиком едет по каналу в её память."""
        file = trd(100 * 1024)
        self.app.put("/sys/a.trd", file)
        e = self.begin_with(SD1, {"a": b""})
        self.player.start("/sys/a.trd")
        disk = bytearray(b"".join(self.memory[0xC0:0xE8]))
        disk[:len(file)] = file
        self.check_disk(e, (0, 0, 0, 1), 5, b"a.trd", {0xC0 + i: disk[i * PAGE:(i + 1) * PAGE] for i in range(40)})

    # ---- Готовый код ----

    def test_code_is_built_from_these_sources(self) -> None:
        """Куски в папке службы — те самые, что собираются из исходников Z80."""
        work = base.WORK / f"{type(self).__name__}_{os.getpid()}"
        self.assertEqual({name: (work / f"{name}.bin").read_bytes() for name in BLOBS}, BLOBS)
        self.assertEqual(len(BLOBS), 6)


if __name__ == "__main__":
    unittest.main()
