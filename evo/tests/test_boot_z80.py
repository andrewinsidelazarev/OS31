"""Проверка загрузчика ОС boot.$C (evo/z80/boot.asm) вместе с настоящим TS-BIOS.

Как на плате: «включаем» компьютер, TS-BIOS читает NVRAM, находит на выбранном устройстве boot.$C и
передаёт ему управление; тот находит /ZIFI/OS.SPG и запускает, а если его нет — сам загружает Wild
Commander из /WC/BOOT.$C. Устройства, память и диски — модели из
evo_model.py, а код — настоящий: ПЗУ TS-BIOS, boot.$C из build.py, программа SPG из spgbld.

Программа SPG — та же, что в стенде коммандера (spg_sample.py): пять блоков, среди
них страницы 2 и 5, где лежат сам загрузчик и экран, без упаковки, MegaLZ и Hrust.

ПЗУ TS-BIOS и WC в репозитории нет: пути — переменные TS_BIOS_ROM и WC_BOOT или обычные места на этой
машине.
Запуск: E:\\zx\\esp\\pio-venv\\Scripts\\python.exe -m unittest test_boot_z80
"""
import os
import random
import shutil
import struct
import subprocess
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE)]

import spg_sample as spg                                                                # noqa: E402
from evo_model import PAGE, Blocks, Evo, Fat32, IdeDisk, SdCard, mbr, nvram_for, record  # noqa: E402
from fat32_disk import symbols                                                          # noqa: E402

WORK = Path(os.environ.get("BOOT_TEST_DIR", r"E:\zx\cache\tmp\osboot\test_boot"))
ROM = Path(os.environ.get("TS_BIOS_ROM", r"E:\zx\esp\unreal-fat32test\run_vdac4\rom\ts-bios.rom"))
WC_BOOT = Path(os.environ.get("WC_BOOT", r"E:\zx\Tang Nano 20k VDAC\esp32\zx-evo-esp32-netdisk-r140g-more-name"
                                         r"\pentevo\soft\WC\exe\boot.$C"))
SD1, NEMO_M, NEMO_S, RS232, SMUC_M, SMUC_S, SD2 = range(7)
DISKS = (SD1, NEMO_M, NEMO_S, SMUC_M, SMUC_S, SD2)
NAMES = {SD1: "SD card", NEMO_M: "IDE Nemo Master", NEMO_S: "IDE Nemo Slave", RS232: "RS-232",
         SMUC_M: "IDE Smuc Master", SMUC_S: "IDE Smuc Slave", SD2: "SD card 2"}
SHADOWS = (0xF4, 0xF5, 0xF6, 0xF7, 0x12)        # рабочие страницы загрузки SPG и копия участка TS-BIOS (sysvars.asm)
DIR, LABEL, LFN = 0x10, 0x08, 0x0F
MISSING, DAMAGED = "/zifi/OS.SPG NOT FOUND!", "/zifi/OS.SPG IS DAMAGED!"
WC_MISSING, WC_DAMAGED = "/wc/boot.$C NOT FOUND!", "/wc/boot.$C IS DAMAGED!"
NOT_READY, NO_FAT = "DEVICE NOT READY!", "FAT32 NOT FOUND!"


class BootTest(unittest.TestCase):
    MACHINE = Evo

    @classmethod
    def setUpClass(cls) -> None:
        if not ROM.is_file():
            raise unittest.SkipTest(f"нет ПЗУ TS-BIOS: {ROM}")
        cls.rom = ROM.read_bytes()
        WORK.mkdir(parents=True, exist_ok=True)
        spg.SPG_WORK = WORK / "spg"
        tools = WORK / "spgbld"                 # своя копия: spgbld кладёт временные файлы рядом с собой,
        if not tools.is_dir():                  # и две проверки сразу мешали бы друг другу
            shutil.copytree(spg.SPGBLD_DIR, tools)
        spg.SPGBLD_DIR = tools
        source = Path(os.environ.get("BOOT_SOURCE", HERE.parent / "z80"))
        run = subprocess.run([sys.executable, str(source / "build.py"), "--out", str(WORK)], capture_output=True,
                             env=dict(os.environ, TMP=str(WORK), TEMP=str(WORK), PYTHONIOENCODING="utf-8"))
        if run.returncode:
            raise AssertionError((run.stdout + run.stderr).decode("utf-8", errors="replace"))
        cls.boot = (WORK / "boot.$C").read_bytes()
        cls.symbols = symbols(WORK / "boot.sym")
        cls.spg = {pack: spg.build_spg(f"b{pack}", pack) for pack in (0, 1, 2)}

    # --- подготовка ---

    def volume(self, blocks: Blocks | None = None, start: int = 2048, table=None, **options) -> Fat32:
        """Диск с одним томом; в его корне — boot.$C (кластеры 10 и дальше)."""
        blocks = blocks or Blocks(1 << 27)
        if table is not False:
            mbr(blocks, table or [(0x0C, start)])
        fat = Fat32(blocks, start, **options)
        count = -(-len(self.boot) // (fat.spc * 512))
        fat.put(list(range(10, 10 + count)), self.boot)
        fat.root_records = [record("EVO        ", 0, attr=LABEL), record("BOOT    $C ", 10, len(self.boot))]
        self.root(fat)
        return fat

    def install(self, fat: Fat32, data: bytes, clusters: list[int] | None = None, zifi: int = 0x5000) -> list[int]:
        """/ZIFI/OS.SPG: папка — кластер zifi, файл — clusters (если не названы — вразброс)."""
        if clusters is None:
            count = -(-len(data) // (fat.spc * 512))
            clusters = [0x6000 + i + i // 3 * 5 for i in range(count)]      # по три кластера подряд
        fat.high = 0xA0000000
        lbas = fat.put(clusters, data)
        fat.directory([zifi], [record(".          ", zifi, attr=DIR), record("..         ", 0, attr=DIR),
                               record("ZIFI    INI", 9, 100), record("OS      SPG", clusters[0], len(data))])
        fat.high = 0
        self.root(fat, record("ZIFI       ", zifi, attr=DIR))
        return lbas

    def root(self, fat: Fat32, *more: bytes) -> None:
        fat.directory([fat.root], fat.root_records + list(more))

    def evo(self, blocks: Blocks, device: int = SD1, high_capacity: bool = True, busy: int = 3) -> Evo:
        e = self.MACHINE(self.rom)
        e.nvram[:] = nvram_for(device)
        if device in (SD1, SD2):
            e.sd[device == SD2] = SdCard(blocks, high_capacity)
        elif device in (NEMO_M, NEMO_S):
            e.nemo.disks[device - NEMO_M] = IdeDisk(blocks, busy)
        elif device in (SMUC_M, SMUC_S):
            e.smuc.disks[device - SMUC_M] = IdeDisk(blocks, busy)
        return e

    def bios(self, e: Evo, blocks: Blocks) -> None:
        """TS-BIOS: от включения до первой команды boot.$C."""
        e.go([0x8000], 100_000_000)
        self.assertEqual(bytes(e.memory[0x8000:0x8000 + len(self.boot) - 17]), self.boot[17:])
        self.assertEqual((e.map[1:], e.memconfig), ([5, 2, 0], 1))
        blocks.reads.clear()
        e.outs.clear()
        e.border.clear()

    # --- исходы ---

    def started(self, e: Evo, blocks: Blocks, data: bytes, lbas: list[int], limit: int = 200_000_000) -> None:
        """Довести до первой команды программы SPG и сверить всё: память, окна, порты, регистры."""
        before = bytes(e.ram)
        page5 = e.page(5)
        e.go([spg.RESIDENT, self.symbols["Halt"]], limit)
        if e.machine.pc != spg.RESIDENT:
            self.fail("вместо запуска — сообщение: " + " | ".join(self.screen(e)))
        for _ in range(16):                     # 15 байтов последнего шага — семь команд
            if e.step() == spg.START:
                break
        m = e.machine
        self.assertEqual((m.pc, m.sp, m.iy, m.alt_hl, m.i), (spg.START, spg.STACK, 0x5C3A, 0x2758, 0x3F))
        self.assertTrue(m.iff1)
        expected = {5: bytearray(PAGE), 2: bytearray(before[0xF6 * PAGE:0xF7 * PAGE])}
        for i, (address, page, length) in enumerate(spg.BLOCKS):
            image = expected.setdefault(page, bytearray(before[page * PAGE:(page + 1) * PAGE]))
            image[address - 0xC000:address - 0xC000 + length] = spg.block_data(i, length)
        expected[5][spg.RESIDENT - 0x4000:spg.RESIDENT - 0x4000 + 15] = spg.STUB_DI[:-2] + b"\xFB\xE9"
        self.assertNotEqual(page5, bytes(expected[5]))
        for page in range(256):
            if page not in SHADOWS:
                want = expected.get(page, before[page * PAGE:(page + 1) * PAGE])
                self.assertTrue(e.page(page) == want, f"страница #{page:02X}")
        self.assertEqual((e.map, e.memconfig), ([3, 5, 2, spg.PAGE3_AT_START], 1))
        last = {port: values[-1] for port, values in e.outs.items()}
        for port, value in ((spg.VPAGE, 5), (spg.SYSCONFIG, spg.CLOCK), (spg.CACHECONF, 0), (0x00AF, 0),
                            (spg.DMANUM, 0), (0xEFF7, 0)):
            self.assertEqual(last[port], value, f"порт #{port:04X}")
        self.assertEqual(set(e.border), {0}, "загрузка — с чёрным бордюром")
        self.assertFalse(e.nv_open, "порты часов остались открыты")
        need = 2 + sum(spg.block_sectors(data))
        self.assertEqual(blocks.reads[-need:], lbas[:need], "секторы файла — все и по порядку")

    def screen(self, e: Evo) -> list[str]:
        """Текст экрана Evo: буквы узнаются по точкам шрифта Бейсика 48."""
        pixels, font = e.page(5), self.rom[3 * PAGE + 0x3D00:3 * PAGE + 0x4000]
        letters = {font[i * 8:i * 8 + 8]: chr(32 + i) for i in range(95)}
        out = []
        for row in range(24):
            line = "".join(letters.get(bytes(pixels[(row & 24) << 8 | (row & 7) << 5 | col | y << 8] for y in range(8)),
                                       "?") for col in range(32))
            if line.strip():
                out.append(line.strip())
        return out

    def stopped(self, e: Evo, message: str, device: int | str = SD1, limit: int = 400_000_000) -> None:
        """Загрузчик остановился с сообщением message: экран, цвета, бордюр."""
        e.go([self.symbols["Halt"], spg.RESIDENT], limit)
        self.assertEqual(e.machine.pc, self.symbols["Halt"], "программа запущена, а не должна")
        name = device if isinstance(device, str) else NAMES[device]
        lines = [MISSING, message] if message.startswith("/wc/") else [message]
        self.assertEqual(self.screen(e), ["OS31 loader", "Boot device: " + name, *lines, "Fix it and press RESET"])
        attributes = e.page(5)[0x1800:0x1B00]
        self.assertEqual(attributes, b"\x07" * 192 + b"\x42" * 64 + b"\x07" * 512)
        self.assertEqual(e.border[-1], 2)
        self.assertEqual((e.map[1], e.map[2], e.memconfig), (5, 2, 1))
        self.assertEqual((e.outs[spg.VPAGE][-1], e.outs[0x00AF][-1]), (5, 0))
        self.assertFalse(e.machine.iff1)
        self.assertFalse(e.nv_open, "порты часов остались открыты")

    def pieces(self, e: Evo) -> list[tuple[int, int]]:
        """Список кусков, который загрузчик построил: [(первый сектор, секторов)…]."""
        e.go([self.symbols["SpgLoad"], self.symbols["Halt"]], 400_000_000)
        self.assertEqual(e.machine.pc, self.symbols["SpgLoad"])
        at, count = self.symbols["RunTable"], e.memory[self.symbols["RunsLeft"]]
        return [struct.unpack_from("<IH", e.memory, at + 6 * i) for i in range(count)]

    def boot_ok(self, fat: Fat32, data: bytes, lbas: list[int], device: int = SD1, **options) -> Evo:
        e = self.evo(fat.blocks, device, **options)
        self.bios(e, fat.blocks)
        self.started(e, fat.blocks, data, lbas)
        return e

    def boot_stops(self, fat: Fat32, message: str, device: int = SD1, **options) -> Evo:
        e = self.evo(fat.blocks, device, **options)
        self.bios(e, fat.blocks)
        self.stopped(e, message, device)
        return e


class DeviceTest(BootTest):
    """Каждое устройство из NVRAM."""

    def test_every_device_and_every_packing(self) -> None:
        for number, device in enumerate(DISKS):
            data = self.spg[number % 3]
            with self.subTest(NAMES[device], pack=number % 3):
                fat = self.volume()
                self.boot_ok(fat, data, self.install(fat, data), device)

    def test_other_disks_present_are_not_touched(self) -> None:
        """Стоят все шесть дисков, на каждом своя ОС: берётся только с выбранного."""
        for device in DISKS:
            with self.subTest(NAMES[device]):
                e = self.evo(Blocks(), RS232)
                e.nvram[:] = nvram_for(device)
                disks = {}
                for other in DISKS:
                    fat = self.volume()
                    disks[other] = fat, self.install(fat, self.spg[1])
                    place = self.evo(fat.blocks, other)
                    for mine, theirs in ((e.sd, place.sd), (e.nemo.disks, place.nemo.disks), (e.smuc.disks, place.smuc.disks)):
                        for i, disk in enumerate(theirs):
                            mine[i] = disk or mine[i]
                fat, lbas = disks[device]
                self.bios(e, fat.blocks)
                self.started(e, fat.blocks, self.spg[1], lbas)
                for other in DISKS:
                    if other != device:
                        self.assertEqual(disks[other][0].blocks.reads, [], f"читали и {NAMES[other]}")

    def test_old_sd_card_with_byte_addresses(self) -> None:
        for device in (SD1, SD2):
            fat = self.volume(Blocks(1 << 22), fat_sectors=1024)
            self.boot_ok(fat, self.spg[1], self.install(fat, self.spg[1]), device, high_capacity=False)

    def test_slow_ide_disk(self) -> None:
        for device in (NEMO_S, SMUC_M):
            fat = self.volume()
            lbas = self.install(fat, self.spg[1])
            e = self.evo(fat.blocks, device)
            self.bios(e, fat.blocks)            # TS-BIOS ждёт меньше: «занят» дольше — только нам
            for disk in filter(None, e.nemo.disks + e.smuc.disks):
                disk.busy, disk.busy_polls = 200_000, 3000
            self.started(e, fat.blocks, self.spg[1], lbas, 2_000_000_000)

    def test_far_end_of_a_big_disk(self) -> None:
        """Раздел у края: номер сектора — все 28 разрядов IDE; у карты SD — все 32."""
        for device, start in ((NEMO_M, 0x0F6A_5C3B), (SMUC_S, 0x0E97_1234), (SD1, 0xEDCB_A987)):
            with self.subTest(NAMES[device]):
                fat = self.volume(Blocks(1 << 32), start)
                self.boot_ok(fat, self.spg[1], self.install(fat, self.spg[1]), device)

    def test_no_disk_device_in_nvram(self) -> None:
        for value, name in ((RS232, "RS-232"), (7, "unknown"), (0xFF, "unknown")):
            with self.subTest(value):
                fat = self.volume()
                e = self.evo(fat.blocks)
                self.bios(e, fat.blocks)
                e.nvram[0xB2] = value               # сам TS-BIOS с таким значением boot.$C не грузит
                self.stopped(e, "NOT A DISK DEVICE!", name)
                self.assertEqual(fat.blocks.reads, [])

    def test_device_gone_after_bios(self) -> None:
        for device in DISKS:
            with self.subTest(NAMES[device]):
                fat = self.volume()
                e = self.evo(fat.blocks, device)
                self.bios(e, fat.blocks)
                e.sd = [None, None]
                e.nemo.disks, e.smuc.disks = [None, None], [None, None]
                at = e.ticks
                self.stopped(e, NOT_READY, device)
                self.assertLess((e.ticks - at) / 14e6, 20, "секунд до сообщения")


class VolumeTest(BootTest):
    """Как размечен диск и как лежит файл."""

    def check(self, fat: Fat32, clusters: list[int] | None = None, pack: int = 1, **options) -> Evo:
        return self.boot_ok(fat, self.spg[pack], self.install(fat, self.spg[pack], clusters, **options))

    def test_disk_without_partition_table(self) -> None:
        self.check(self.volume(start=0, table=False))

    def test_no_table_and_boot_code_in_its_place(self) -> None:
        """Там, где у таблицы разделов строки, — код и текст загрузчика; «разделы» из них — за краем
        диска, а один «начинается» внутри него, где FAT32 нет."""
        fat = self.volume(Blocks(1 << 24), start=0, table=False)
        sector = bytearray(fat.blocks.data[0])
        sector[446:510] = random.Random(3).randbytes(64)
        sector[446 + 4] = 0x0C
        sector[446 + 8:446 + 12] = b"\x00\x00\x10\x00"
        sector[446 + 16 + 4] = 0x0B
        sector[446 + 16 + 8:446 + 16 + 12] = b"Disk"
        sector[446 + 32:446 + 48] = bytes(16)
        fat.blocks.data[0] = bytes(sector)
        lbas = self.install(fat, self.spg[1])
        e = self.evo(fat.blocks)
        self.enter(e, fat)
        self.started(e, fat.blocks, self.spg[1], lbas)

    def enter(self, e: Evo, fat: Fat32) -> None:
        """Без TS-BIOS: код — на место, управление — на #8000 (такой диск он сам не прочитает)."""
        e.sync()
        e.map[:] = [0, 5, 2, 0]
        e.memconfig = 1
        e._fill()
        e.memory[0x8000:0x8000 + len(self.boot) - 17] = self.boot[17:]
        e.machine.pc, e.machine.sp = 0x8000, 0x6000
        fat.blocks.reads.clear()

    def test_second_partition_after_ntfs_or_exfat(self) -> None:
        fat = self.volume(start=70000, table=[(0x07, 2048), (0x0B, 70000)])
        self.check(fat)

    def test_partition_with_unusual_type(self) -> None:
        """Вид раздела — не FAT32, а внутри FAT32: TS-BIOS такой первый раздел берёт."""
        self.check(self.volume(table=[(0x83, 2048)]))

    def test_os_on_the_second_fat32_partition(self) -> None:
        fat = self.volume(table=[(0x0C, 2048), (0x0C, 0x500000)])
        self.root(fat)
        second = Fat32(fat.blocks, 0x500000, spc=16)
        self.boot_ok(fat, self.spg[1], self.install(second, self.spg[1]))

    def test_cluster_sizes_and_one_fat(self) -> None:
        for spc, fats in ((1, 2), (2, 1), (16, 2), (32, 2), (64, 1), (128, 2)):
            with self.subTest(spc=spc, fats=fats):
                self.check(self.volume(spc=spc, fats=fats, reserved=38, fat_sectors=8191))

    def test_file_in_one_piece(self) -> None:
        """Кластеры подряд — один кусок, даже если номер сектора переходит через 16 разрядов."""
        data = self.spg[0]
        count = -(-len(data) // 4096)
        fat = self.volume()
        first = (0x50000 - fat.data_lba) // 8 + 2 - 3
        clusters = list(range(first, first + count))
        self.assertTrue(fat.lba(first) < 0x50000 < fat.lba(clusters[-1]))
        lbas = self.install(fat, data, clusters)
        self.boot_ok(fat, data, lbas)
        e = self.evo(fat.blocks)
        self.bios(e, fat.blocks)
        self.assertEqual(self.pieces(e), [(lbas[0], len(lbas))])

    def test_file_of_16_megabytes(self) -> None:
        """Длина — больше 24 разрядов: куски — на весь файл."""
        fat = self.volume(spc=64)
        size = 0x0101_0203
        clusters = list(range(0x6000, 0x6000 + 300)) + list(range(0x7000, 0x7000 + 300))
        self.install(fat, self.spg[1])
        fat.directory([0x5000], [record("OS      SPG", 0x6000, size)])
        fat.chain(clusters)
        e = self.evo(fat.blocks)
        self.bios(e, fat.blocks)
        sectors = (size + 511) // 512
        self.assertEqual(self.pieces(e), [(fat.lba(0x6000), 300 * 64), (fat.lba(0x7000), sectors - 300 * 64)])

    def test_size_not_a_whole_sector(self) -> None:
        """Последний сектор файла заполнен не весь: он тоже нужен."""
        data = self.spg[0]
        for less in (1, 255, 511):
            fat = self.volume(spc=1)
            lbas = self.install(fat, data, list(range(0x6000, 0x6000 + len(data) // 512)))
            fat.directory([0x5000], [record("OS      SPG", 0x6000, len(data) - less)])
            self.boot_ok(fat, data, lbas)

    def test_directory_cluster_across_16_bits(self) -> None:
        """Запись — в последнем секторе кластера папки, а номер сектора по дороге переходит через
        16 разрядов."""
        fat = self.volume(start=2044, spc=8)            # начало данных — не на границе кластера
        zifi = next(c for c in range(3, 0x5000) if fat.lba(c) & 0xFFFF in range(0xFFF9, 0x10000))
        lbas = self.install(fat, self.spg[1], zifi=zifi)
        fat.directory([zifi], [record(f"FILE{i:04}TXT", 9, 5) for i in range(127)] +
                      [record("OS      SPG", 0x6000, len(self.spg[1]))])
        self.boot_ok(fat, self.spg[1], lbas)

    def test_file_backwards(self) -> None:
        """Кластеры идут от конца к началу: каждый — отдельный кусок."""
        count = -(-len(self.spg[0]) // 4096)
        self.check(self.volume(), list(range(0x6100, 0x6100 - count, -1)), pack=0)

    def test_high_cluster_numbers(self) -> None:
        """Номера кластеров — больше 16 разрядов; кусок переходит через границу секторов FAT."""
        fat = self.volume(Blocks(1 << 32), spc=8, fat_sectors=0x100000)
        count = -(-len(self.spg[1]) // 4096)
        self.check(fat, [0x0600_007F + i for i in range(count)], zifi=0x0123_4567)

    def test_all_end_marks(self) -> None:
        for end in (0x0FFFFFF8, 0x0FFFFFFB, 0x0FFFFFFF):
            fat = self.volume()
            data = self.spg[1]
            count = -(-len(data) // 4096)
            lbas = self.install(fat, data, list(range(0x6000, 0x6000 + count)))
            fat.high = 0xF0000000
            fat.set_next(0x6000 + count - 1, end)
            self.boot_ok(fat, data, lbas)

    def test_long_directories(self) -> None:
        """Папки в несколько кластеров вразброс; длинные имена, удалённые записи, похожие имена."""
        fat = self.volume(spc=1)
        data = self.spg[1]
        lbas = self.install(fat, data)
        first = 0x6000
        junk = [record(f"FILE{i:04}TXT", 100 + i, 5) for i in range(60)]
        fake = [record("ZIFI       ", 0x700, attr=LABEL), record("ZIFI       ", 0x700, 77),    # метка и файл
                record("ZIFI    OLD", 0x700, attr=DIR), b"\xE5" + record("ZIFI       ", 0x700, attr=DIR)[1:],
                record("AZ.IFI     ", 0x700, attr=LFN)]
        roots = [2, 0x300, 0x301, 0x200, 0x400, 0x401, 0x402]
        fat.directory(roots, fat.root_records + junk + fake + [record("ZIFI       ", 0x5000, attr=DIR | 0x27)])
        zifi = [0x5000, 0x4FFF, 0x5100, 0x5101, 0x5102]
        fake = [record("OS      SPG", 0x700, attr=DIR), record("OS      SPG", 0x700, 9, attr=LFN),
                b"\xE5" + record("OS      SPG", 0x700, 99999)[1:], record("OS      SP ", 0x700, 99999)]
        fat.directory(zifi, junk + fake + [record("OS      SPG", first, len(data), attr=0x27)])
        self.boot_ok(fat, data, lbas)

    def test_170_pieces_run_and_171_do_not(self) -> None:
        data = self.spg[0] + bytes(171 * 512 - len(self.spg[0]))       # хвост SPG загрузчик не читает
        fat = self.volume(spc=1)
        lbas = self.install(fat, data[:170 * 512], [0x6000 + 2 * i for i in range(170)])
        self.boot_ok(fat, data, lbas)
        fat = self.volume(spc=1)
        self.install(fat, data, [0x6000 + 2 * i for i in range(171)])
        self.boot_stops(fat, "/zifi/OS.SPG: TOO MANY PIECES!")


class FaultTest(BootTest):
    """Чего-то нет или что-то испорчено: сообщение на экране, а не зависание."""

    def test_no_directory_or_file(self) -> None:
        cases = {"нет папки": ([], None), "ZIFI — файл": ([record("ZIFI       ", 0x5000, 5)], []),
                 "папка пустая": ([record("ZIFI       ", 0x5000, attr=DIR)], []),
                 "OS.SPG — папка": ([record("ZIFI       ", 0x5000, attr=DIR)], [record("OS      SPG", 9, attr=DIR)]),
                 "OS.SPG удалён": ([record("ZIFI       ", 0x5000, attr=DIR)],
                                   [b"\xE5" + record("OS      SPG", 9, 99999)[1:]])}
        for name, (root, zifi) in cases.items():
            with self.subTest(name):
                fat = self.volume()
                self.root(fat, *root)
                if zifi is not None:
                    fat.directory([0x5000], zifi)
                self.boot_stops(fat, WC_MISSING, NEMO_M)

    def test_file_in_the_root_does_not_count(self) -> None:
        fat = self.volume()
        self.install(fat, self.spg[1])
        self.root(fat, record("OS      SPG", 0x6000, len(self.spg[1])))
        self.boot_stops(fat, WC_MISSING)

    def test_directory_chain_in_a_ring(self) -> None:
        fat = self.volume(spc=1)
        self.root(fat, record("ZIFI       ", 0x5000, attr=DIR))
        fat.directory([0x5000, 0x5001, 0x5002], [record(f"FILE{i:04}TXT", 9, 5) for i in range(48)])
        fat.set_next(0x5002, 0x5000)
        self.boot_stops(fat, WC_MISSING)

    def test_full_directory_ends_with_its_chain(self) -> None:
        """Папка занята до конца: нулевой записи нет, конец — только в таблице FAT."""
        for end in (0x0FFFFFF8, 0x0FFFFFFF):
            fat = self.volume(spc=1)
            self.root(fat, record("ZIFI       ", 0x5000, attr=DIR))
            fat.directory([0x5000, 0x5001], [record(f"FILE{i:04}TXT", 9, 5) for i in range(32)])
            fat.set_next(0x5001, end)
            self.boot_stops(fat, WC_MISSING)

    def test_card_that_falls_off_after_a_fault(self) -> None:
        """После сбоя карта ждёт включения заново: одного повтора чтения мало."""
        fat = self.volume()
        lbas = self.install(fat, self.spg[1])
        for name, lba in self.places(fat, lbas).items():
            with self.subTest(name):
                e = self.evo(fat.blocks)
                self.bios(e, fat.blocks)
                e.sd[0].falls_off = True
                fat.blocks.fail[lba] = 1
                self.started(e, fat.blocks, self.spg[1], lbas)

    def test_bad_size_or_chain(self) -> None:
        data = self.spg[1]
        count = -(-len(data) // 4096)

        def size(value: int, cluster: int = 0x6000):
            return lambda fat: fat.directory([0x5000], [record("OS      SPG", cluster, value)])

        def link(at: int, value: int):
            return lambda fat: fat.set_next(0x6000 + at, value)
        cases = {"0 байтов": size(0), "0 байтов, кластер 0": size(0, 0), "только заголовок": size(1024),
                 "кластер 0": size(len(data), 0), "кластер 1": size(len(data), 1), "32 МБ": size(0x0200_0000),
                 "32 МБ без байта": size(0x01FF_FFFF), "4 ГБ": size(0xFFFF_FFFF),
                 "цепочка короче размера": link(count - 2, 0x0FFFFFFF), "негодный кластер": link(1, 0x0FFFFFF7),
                 "оборвана нулём": link(1, 0), "оборвана единицей": link(1, 1)}
        for name, spoil in cases.items():
            with self.subTest(name):
                fat = self.volume()
                self.install(fat, data, list(range(0x6000, 0x6000 + count)))
                fat.high = 0xA0000000
                spoil(fat)
                self.boot_stops(fat, DAMAGED)

    def test_not_an_spg(self) -> None:
        data = bytearray(self.spg[1])
        for name, at, value in (("подпись", 0x20, 0), ("версия", 0x2C, 0x01), ("упаковка 3", 0x101, 0xC0),
                                ("страница #E0", 0x102, 0xE0)):
            with self.subTest(name):
                fat = self.volume()
                bad = bytearray(data)
                bad[at] = value
                self.install(fat, bytes(bad))
                self.boot_stops(fat, DAMAGED)

    def test_no_fat32_any_more(self) -> None:
        """TS-BIOS тома FAT32 требует и сам, поэтому портим том после него."""
        for name, at, value in (("сектор 1024", 11, b"\x00\x04"), ("FAT16", 17, b"\x00\x02"), ("длина FAT16", 22, b"\x01"),
                                ("кластер 3 сектора", 13, b"\x03"), ("кластер 0", 13, b"\x00"), ("таблиц 0", 16, b"\x00"),
                                ("запасных 0", 14, b"\x00\x00")):
            with self.subTest(name):
                fat = self.volume()
                self.install(fat, self.spg[1])
                e = self.evo(fat.blocks)
                self.bios(e, fat.blocks)
                sector = bytearray(fat.blocks.data[2048])
                sector[at:at + len(value)] = value
                fat.blocks.data[2048] = bytes(sector)
                self.stopped(e, NO_FAT)

    def places(self, fat: Fat32, lbas: list[int]) -> dict[str, int]:
        return {"таблица разделов": 0, "начало раздела": 2048, "корень": fat.lba(2), "папка": fat.lba(0x5000),
                "FAT": fat.fat_lba + 0x6000 // 128, "заголовок SPG": lbas[0], "блок SPG": lbas[5]}

    def test_sector_read_from_the_second_or_third_try(self) -> None:
        for device in (SD1, SMUC_S):
            fat = self.volume()
            lbas = self.install(fat, self.spg[1])
            for name, lba in self.places(fat, lbas).items():
                for times in (1, 2):
                    with self.subTest(name, device=NAMES[device], times=times):
                        e = self.evo(fat.blocks, device)
                        self.bios(e, fat.blocks)
                        fat.blocks.fail[lba] = times
                        self.started(e, fat.blocks, self.spg[1], lbas)
                        self.assertEqual(fat.blocks.fail[lba], 0)

    def test_sector_never_read(self) -> None:
        for device in (SD1, NEMO_M):
            fat = self.volume()
            lbas = self.install(fat, self.spg[1])
            for name, lba in self.places(fat, lbas).items():
                with self.subTest(name, device=NAMES[device]):
                    e = self.evo(fat.blocks, device)
                    self.bios(e, fat.blocks)
                    fat.blocks.fail = {lba: 10 ** 9}
                    self.stopped(e, DAMAGED if name.endswith("SPG") else NOT_READY, device)
                    fat.blocks.fail = {}


def hobeta(start: int, code: bytes, length: int | None = None) -> bytes:
    """Файл hobeta; length — длина в заголовке, если она не та, что у кода."""
    return b"WC      C" + struct.pack("<HHBBH", start, len(code) if length is None else length, 0, 0, 0) + code


class CommanderTest(BootTest):
    """Нет /ZIFI/OS.SPG — загрузчик сам грузит /WC/BOOT.$C."""

    @classmethod
    def setUpClass(cls) -> None:
        super().setUpClass()
        if not WC_BOOT.is_file():
            raise unittest.SkipTest(f"нет Wild Commander: {WC_BOOT}")
        cls.wc = WC_BOOT.read_bytes()

    def commander(self, fat: Fat32, data: bytes, clusters: list[int] | None = None) -> list[int]:
        """/WC/BOOT.$C рядом с тем, что в корне уже есть."""
        count = -(-len(data) // (fat.spc * 512))
        clusters = clusters or [0x7000 + 2 * i for i in range(count)]
        lbas = fat.put(clusters, data)
        fat.directory([0x5800], [record(".          ", 0x5800, attr=DIR), record("..         ", 0, attr=DIR),
                                 record("WC      INI", 9, 100), record("BOOT    $C ", clusters[0], len(data))])
        fat.root_records.append(record("WC         ", 0x5800, attr=DIR))
        self.root(fat)
        return lbas

    def runs(self, e: Evo, start: int) -> None:
        """До первой команды WC. Сначала — до последнего шага: до него по этому адресу мог бы лежать и сам
        загрузчик."""
        e.go([self.symbols["WcFinal"], self.symbols["Halt"]], 200_000_000)
        if e.machine.pc != self.symbols["WcFinal"]:
            self.fail("вместо WC — сообщение: " + " | ".join(self.screen(e)))
        e.go([start], 10_000_000)

    def state(self, e: Evo) -> dict:
        """Всё, что застаёт программа: регистры, окна, порты TS-Conf."""
        m = e.machine
        return {"SP": m.sp, "IY": m.iy, "HL'": m.alt_hl, "I": m.i, "IM": m._Z80State__int_mode[0], "окна": list(e.map),
                "MEMCONFIG": e.memconfig, "часы": e.nv_open, "палитра": e.fmaddr,
                **{f"#{port:04X}": e.outs[port][-1] for port in (0x00AF, 0x01AF, 0x20AF, 0x24AF, 0x29AF) if port in e.outs}}

    def test_commander_gets_the_same_as_from_bios(self) -> None:
        """Настоящий WC: запущенный прямо из TS-BIOS (как сейчас, из корня) и через наш загрузчик."""
        start, length = struct.unpack_from("<HH", self.wc, 9)
        for number, device in enumerate(DISKS):
            for clock, cache, lock in ((2, 1, 0), (0, 0, 1), (1, 1, 2)) if number < 2 else ((number % 3, 1, 0),):
                with self.subTest(NAMES[device], clock=clock, cache=cache, lock=lock):
                    ours, theirs = self.volume(), Fat32(Blocks(1 << 27))
                    self.commander(ours, self.wc)
                    mbr(theirs.blocks, [(0x0C, 2048)])
                    theirs.put(list(range(10, 19)), self.wc)
                    theirs.directory([2], [record("BOOT    $C ", 10, len(self.wc))])
                    e, bios = self.evo(ours.blocks, device), self.evo(theirs.blocks, device)
                    for machine in (e, bios):
                        machine.nvram[:] = nvram_for(device, clock, cache, lock)
                    bios.go([start], 100_000_000)
                    e.go([0x8000], 100_000_000)
                    ram = bytes(e.ram)
                    self.runs(e, start)
                    self.assertEqual(self.state(e), self.state(bios))
                    self.assertFalse(e.machine.iff1)
                    e.sync(), bios.sync()
                    logical = [b"".join(x.page(p) for p in (5, 2, 0)) for x in (e, bios)]
                    at = start - 0x4000
                    self.assertEqual(logical[0][at:at + length], self.wc[17:17 + length])
                    self.assertEqual(logical[1][at:at + length], self.wc[17:17 + length])
                    variables = slice(0x1C00, 0x1CC0)           # системные переменные Бейсика, #5C00…
                    self.assertEqual(logical[0][variables], logical[1][variables])
                    for page in range(256):                     # чужих страниц не трогали
                        if page not in (0, 2, 5, 0xF6):
                            self.assertTrue(e.page(page) == ram[page * PAGE:(page + 1) * PAGE], f"страница #{page:02X}")

    def test_commander_runs_whenever_os_is_missing(self) -> None:
        cases = {"нет папки ZIFI": (None, None), "ZIFI — файл": (record("ZIFI       ", 0x5000, 5), []),
                 "ZIFI пустая": (record("ZIFI       ", 0x5000, attr=DIR), []),
                 "OS.SPG — папка": (record("ZIFI       ", 0x5000, attr=DIR), [record("OS      SPG", 9, attr=DIR)]),
                 "OS.SPG удалён": (record("ZIFI       ", 0x5000, attr=DIR),
                                   [b"\xE5" + record("OS      SPG", 9, 99999)[1:]])}
        for name, (root, zifi) in cases.items():
            with self.subTest(name):
                fat = self.volume()
                if root:
                    fat.root_records.append(root)
                    fat.directory([0x5000], zifi)
                self.commander(fat, self.wc)
                e = self.evo(fat.blocks)
                self.bios(e, fat.blocks)
                self.runs(e, 0x6011)

    def test_os_goes_first(self) -> None:
        """Есть и ОС, и WC — запускается ОС."""
        fat = self.volume()
        self.commander(fat, self.wc)
        self.boot_ok(fat, self.spg[1], self.install(fat, self.spg[1]))

    def test_damaged_os_is_reported(self) -> None:
        """OS.SPG есть, но испорчен: сообщение о нём, а не WC."""
        fat = self.volume()
        self.commander(fat, self.wc)
        self.install(fat, self.spg[1][:0x20] + b"\0" + self.spg[1][0x21:])
        self.boot_stops(fat, DAMAGED)

    def test_any_address_and_length(self) -> None:
        """Код ложится, куда сказано в заголовке, — в том числе на место самого загрузчика."""
        for start, length in ((0x6000, 0x9FFF), (0x7FF0, 1500), (0x8000, 0x4000), (0xBFFF, 3000), (0xC000, 0x4000),
                              (0xF000, 5000), (0xF000, 0x9FFF)):
            with self.subTest(f"#{start:04X}", length=length):
                code = random.Random(start).randbytes(length)
                fat = self.volume(spc=4)
                lbas = self.commander(fat, hobeta(start, code))
                e = self.evo(fat.blocks, SMUC_S)
                self.bios(e, fat.blocks)
                e.sync()
                before = e.page(5) + bytes(PAGE) + e.page(0)
                self.runs(e, start)
                after = e.page(5) + e.page(2) + e.page(0)
                at, fits = start - 0x4000, min(length, 0x10000 - start)
                self.assertTrue(after[at:at + fits] == code[:fits])
                self.assertTrue(after[0x2000:at] == before[0x2000:at], "ниже кода")
                end = at + fits + 512                   # за кодом — остаток последнего сектора
                self.assertTrue(after[end:] == before[end:], "выше кода")
                read = [lba for lba in fat.blocks.reads if lba in set(lbas)]
                self.assertEqual(read, lbas[:len(read)])

    def test_commander_on_another_partition(self) -> None:
        fat = self.volume(table=[(0x0C, 2048), (0x0C, 0x500000)])
        self.commander(Fat32(fat.blocks, 0x500000, spc=16), self.wc)
        e = self.evo(fat.blocks, NEMO_S)
        self.bios(e, fat.blocks)
        self.runs(e, 0x6011)

    def test_bad_commander_file(self) -> None:
        good = random.Random(5).randbytes(6000)
        cases = {"адрес ниже #6000": (hobeta(0x5FFF, good), None), "длина #A000": (hobeta(0x6000, good, 0xA000), None),
                 "0 байтов": (hobeta(0x6011, good), 0), "короткий": (hobeta(0x6011, good), 700),
                 "цепочка кончилась": (hobeta(0x6011, good), 60000)}
        for name, (data, size) in cases.items():
            with self.subTest(name):
                fat = self.volume()
                self.commander(fat, data)
                if size is not None:
                    fat.directory([0x5800], [record("BOOT    $C ", 0x7000, size)])
                self.boot_stops(fat, WC_DAMAGED, SD2)

    def test_commander_sector_faults(self) -> None:
        for device in (SD1, NEMO_S):
            for number in (0, 1, 40, (len(self.wc) - 1) // 512):      # последний — конец файла
                for times in (2, 10 ** 9):
                    with self.subTest(NAMES[device], number=number, times=times):
                        fat = self.volume()
                        lbas = self.commander(fat, self.wc)
                        e = self.evo(fat.blocks, device)
                        self.bios(e, fat.blocks)
                        fat.blocks.fail[lbas[number]] = times
                        if times == 2:
                            self.runs(e, 0x6011)
                            code = (e.page(5) + e.page(2) + e.page(0))[0x2011:0x2011 + len(self.wc) - 17]
                            self.assertTrue(code == self.wc[17:])
                        else:
                            self.stopped(e, WC_DAMAGED, device)


class MenuTest(CommanderTest):
    """Держат при загрузке пробел — загрузчик спрашивает, что запустить."""
    ITEMS = ["OS31 loader", "Boot device: SD card", "1 OS31", "2 Wild Commander", "Arrows and Enter, or 1, 2"]

    def both(self, wc: bool = True) -> tuple[Fat32, list[int]]:
        fat = self.volume()
        if wc:
            self.commander(fat, self.wc)
        return fat, self.install(fat, self.spg[1])

    def menu(self, e: Evo, device: int = SD1, chosen: int = 0) -> None:
        """Выбор на экране, выбрана строка chosen; никто ещё ничего не запустил."""
        e.go([self.symbols["Menu.keys"], self.symbols["Halt"], self.symbols["SpgLoad"], self.symbols["WcLoad"]], 400_000_000)
        self.assertEqual(e.machine.pc, self.symbols["Menu.keys"])
        lines = list(self.ITEMS)
        lines[1] = "Boot device: " + NAMES[device]
        self.assertEqual(self.screen(e), lines)
        rows = [b"\x07" * 32, b"\x07" * 32]
        rows[chosen] = b"\x28" * 32
        self.assertEqual(e.page(5)[0x1800:0x1B00], b"\x07" * 192 + b"".join(rows) + b"\x07" * 512)
        self.assertEqual((e.outs[spg.VPAGE][-1], e.outs[0x00AF][-1]), (5, 0))

    def press(self, e: Evo, *names: str, hold: int = 30_000) -> None:
        """Нажать клавиши, подержать, отпустить."""
        e.keys = set(names)
        for _ in range(hold):
            e.step()
        e.keys = set()

    def test_os_from_the_menu(self) -> None:
        for number, device in enumerate(DISKS):
            for keys in ([("1",)], [("ENTER",)]) if number == 0 else ([("CS", "6"), ("CS", "7"), ("ENTER",)],):
                with self.subTest(NAMES[device], keys=keys):
                    fat, lbas = self.both()
                    e = self.evo(fat.blocks, device)
                    self.bios(e, fat.blocks)
                    e.keys = {"SPACE"}
                    self.menu(e, device)
                    for names in keys[:-1]:
                        self.press(e, *names)
                    self.press(e, *keys[-1], hold=200)
                    self.started(e, fat.blocks, self.spg[1], lbas)

    def test_commander_from_the_menu(self) -> None:
        """WC застаёт то же, что и прямо из TS-BIOS; только картинки TS-BIOS на экране уже нет."""
        start, length = struct.unpack_from("<HH", self.wc, 9)
        for number, (device, lock, keys) in enumerate(((SD1, 0, [("2",)]), (NEMO_S, 1, [("CS", "6"), ("ENTER",)]), (SMUC_M, 2, [("CS", "6"), ("CS", "7"), ("6",), ("ENTER",)]))):
            with self.subTest(NAMES[device], keys=keys):
                (ours, _), theirs = self.both(), Fat32(Blocks(1 << 27))
                mbr(theirs.blocks, [(0x0C, 2048)])
                theirs.put(list(range(10, 19)), self.wc)
                theirs.directory([2], [record("BOOT    $C ", 10, len(self.wc))])
                e, bios = self.evo(ours.blocks, device), self.evo(theirs.blocks, device)
                for machine in (e, bios):
                    machine.nvram[:] = nvram_for(device, number, 1, lock)
                bios.go([start], 100_000_000)
                e.go([0x8000], 100_000_000)
                e.keys = {"SPACE"}
                self.menu(e, device)
                for names in keys[:-1]:
                    self.press(e, *names)
                e.keys = set(keys[-1])
                for _ in range(100_000):
                    e.step()
                self.assertFalse(self.symbols["FindFile"] <= e.machine.pc < self.symbols["CodeEnd"], "клавишу ещё держат, а загрузка пошла")
                e.keys = set()
                self.runs(e, start)
                self.assertEqual(self.state(e), self.state(bios))
                self.assertFalse(e.machine.iff1)
                e.sync(), bios.sync()
                self.assertEqual(e.page(5)[:0x1B00], bytes(0x1B00), "экран погашен")
                self.assertEqual(e.page(5)[0x1C00:0x1CC0], bios.page(5)[0x1C00:0x1CC0], "системные переменные")
                logical = b"".join(e.page(p) for p in (5, 2, 0))
                self.assertEqual(logical[start - 0x4000:start - 0x4000 + length], self.wc[17:17 + length])

    def test_moment_of_the_press(self) -> None:
        """Пробел нажали и отпустили, пока загрузчик искал ОС, — выбор будет; позже или вовсе не нажимали — нет."""
        fat, lbas = self.both()
        e = self.evo(fat.blocks)
        self.bios(e, fat.blocks)
        e.go([self.symbols["RunOs"]], 100_000_000)
        whole = len(fat.blocks.reads)                       # столько секторов читает поиск
        self.assertGreater(whole, 3)
        for sector in range(whole):
            with self.subTest(sector=sector):
                fat.blocks.reads.clear()
                e = self.evo(fat.blocks)
                self.bios(e, fat.blocks)
                e.keys = lambda _, at=sector: {"SPACE"} if len(fat.blocks.reads) == at else set()
                self.menu(e)
        for names in ({"SS"}, {"CS"}, {"ENTER"}, {"M"}, {"1", "2", "6"}):
            with self.subTest(names=names):
                e = self.evo(fat.blocks)
                self.bios(e, fat.blocks)
                e.keys = names
                self.started(e, fat.blocks, self.spg[1], lbas)

    def test_space_and_no_choice(self) -> None:
        fat = self.volume()                                 # ОС нет — выбирать не из чего
        self.commander(fat, self.wc)
        e = self.evo(fat.blocks)
        self.bios(e, fat.blocks)
        e.keys = {"SPACE"}
        self.runs(e, 0x6011)
        fat, _ = self.both(wc=False)                        # выбрали WC, а его нет
        e = self.evo(fat.blocks)
        self.bios(e, fat.blocks)
        e.keys = {"SPACE"}
        self.menu(e)
        self.press(e, "2")
        e.go([self.symbols["Halt"]], 400_000_000)
        self.assertEqual(self.screen(e), ["OS31 loader", "Boot device: SD card", "/wc/boot.$C NOT FOUND!", "Fix it and press RESET"])

    def test_damaged_os_does_not_close_the_way_to_commander(self) -> None:
        fat = self.volume()
        self.commander(fat, self.wc)
        self.install(fat, self.spg[1][:0x20] + b"\0" + self.spg[1][0x21:])
        e = self.evo(fat.blocks)
        self.bios(e, fat.blocks)
        e.keys = {"SPACE"}
        self.menu(e)
        self.press(e, "2")
        self.runs(e, 0x6011)
        for choice, message in (("2", ""), ("1", DAMAGED)):                 # цепочка файла ОС обрывается: это видно ещё до выбора
            with self.subTest(choice):
                fat = self.volume()
                self.commander(fat, self.wc)
                self.install(fat, self.spg[1], list(range(0x6000, 0x6000 - (-len(self.spg[1]) // 4096))))
                fat.set_next(0x6001, 0)
                e = self.evo(fat.blocks)
                self.bios(e, fat.blocks)
                e.keys = {"SPACE"}
                self.menu(e)
                self.press(e, choice)
                self.stopped(e, message) if message else self.runs(e, 0x6011)


for inherited in [name for name in dir(CommanderTest) if name.startswith("test_") and name not in vars(MenuTest)]:
    setattr(MenuTest, inherited, None)      # проверки родителя второй раз не нужны

del BootTest            # общая часть: сама проверок не содержит

if __name__ == "__main__":
    unittest.main()
