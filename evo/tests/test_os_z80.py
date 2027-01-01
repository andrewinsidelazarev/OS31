"""Проверка агента ОС — OS.SPG (evo/z80/os.asm).

Код — настоящий: OS.SPG из build.py, а в цепочке (ChainTest) — ещё и ПЗУ TS-BIOS, загрузчик boot.$C и Wild
Commander. Вокруг — модели: evo_model.py (компьютер и диски), os_model.py (время, прерывания, звук, канал до
ESP и её прошивка).

Классы независимы, их можно запускать разом:
  ConnectTest — связь: ESP молчит, пропала, перезапустилась, без ОС, другой версии;
  DiskTest    — чтение, запись, SYNC и INFO на всех устройствах, ошибки;
  PortsTest   — часы и NVRAM, сценарии портов, клавиатура и мышь, экран;
  RunTest     — запуск программ: байты и сектора в память, вызов распаковщиков, передача управления;
  MusicTest   — музыка: буфер, пауза, остановка, ошибки;
  EdgeTest    — музыка: кусок до самого конца буфера, самые длинные приказы;
  TickTest    — музыка: точность тиков, долгие тики;
  StreamTest  — музыка: случайные записи против образца, вместе с дисками;
  ChainTest   — включение → TS-BIOS → загрузчик → OS.SPG → приказы → Wild Commander, на каждом диске.

Запуск: E:\\zx\\esp\\pio-venv\\Scripts\\python.exe -m unittest test_os_z80
"""
import os
import random
import struct
import subprocess
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE)]

import spg_file                                                                         # noqa: E402
import test_boot_z80 as boot                                                            # noqa: E402
from evo_model import PAGE, Blocks, Fat32, IdeDisk, SdCard, mbr, nvram_for, record      # noqa: E402
from fat32_disk import symbols                                                          # noqa: E402
from os_model import (AY_DATA, AY_REG, ASK, BAD, CALL, CELLS_GET, CELLS_SET, CLOSED, FETCH, FINISHED, FRAME, INFO, LINE, PAUSE,  # noqa: E402
                      PAUSED, PLAY, PLAYING, PORTS, PUT, READ, R_ALIVE, R_HELLO, RUN_WC, SAA_DATA, SAA_REG, SCREEN, TEXT,
                      FORGET, SECOND, SND_CTL, SND_OPEN, SND_PUT, START, STOP, STORE, SYNC, WRITE, EvoOs, GeneralSound, OsEsp, frame, midi_bytes)

WORK = Path(os.environ.get("OS_TEST_DIR", r"E:\zx\cache\tmp\osboot\test_os"))
VERSION = 16                                                                            # OS.SPG 0.16: так она называет себя и на экране, и ESP
SD1, NEMO_M, NEMO_S, RS232, SMUC_M, SMUC_S, SD2 = range(7)
DISKS = boot.DISKS
IDE = (NEMO_M, NEMO_S, SMUC_M, SMUC_S)
VCONFIG = 0x00AF


class OsTest(boot.CommanderTest.__base__):         # BootTest: диски, экран, запуск с TS-BIOS
    MACHINE = EvoOs

    @classmethod
    def setUpClass(cls) -> None:
        if not boot.ROM.is_file():
            raise unittest.SkipTest(f"нет ПЗУ TS-BIOS: {boot.ROM}")
        cls.rom = boot.ROM.read_bytes()
        work = WORK / f"{cls.__name__}_{os.getpid()}"        # классы и их проверки идут и порознь, и разом
        work.mkdir(parents=True, exist_ok=True)
        source = Path(os.environ.get("OS_SOURCE", HERE.parent / "z80"))
        run = subprocess.run([sys.executable, str(source / "build.py"), "--out", str(work)], capture_output=True,
                             env=dict(os.environ, TMP=str(work), TEMP=str(work), PYTHONIOENCODING="utf-8"))
        if run.returncode:
            raise AssertionError((run.stdout + run.stderr).decode("utf-8", errors="replace"))
        cls.boot = (work / "boot.$C").read_bytes()
        cls.spg_file = (work / "OS.SPG").read_bytes()
        cls.code = (work / "os.bin").read_bytes()
        cls.symbols = symbols(work / "boot.sym")
        cls.os = symbols(work / "os.sym")

    def disks(self, *numbers: int, **options) -> EvoOs:
        """Evo, где стоят названные диски; e.disk[номер] — их содержимое."""
        e = self.MACHINE(self.rom)
        e.nvram[:] = nvram_for(numbers[0] if numbers else SD1)
        e.disk = {}
        for number in numbers:
            blocks = e.disk[number] = Blocks(1 << 27)
            if number in (SD1, SD2):
                e.sd[number == SD2] = SdCard(blocks, options.get("high_capacity", True))
            elif number in (NEMO_M, NEMO_S):
                e.nemo.disks[number - NEMO_M] = IdeDisk(blocks)
            else:
                e.smuc.disks[number - SMUC_M] = IdeDisk(blocks)
        return e

    def agent(self, *numbers: int, **options) -> EvoOs:
        """То же, и агент уже поздоровался с ESP."""
        e = self.disks(*numbers, **options)
        e.start_agent(self.code)
        e.until(lambda: e.app.hellos)
        e.until(lambda: e.app.alives)
        return e

    def tearDown(self) -> None:
        """Агент не должен терять прерывания: это пропавшие тики музыки."""
        e = getattr(self, "last", None)
        if e is not None:
            self.assertEqual(e.lost, [], "пропали прерывания")

    def cell(self, e: EvoOs, name: str) -> int:
        return e.memory[self.os[name]]

    def word(self, e: EvoOs, name: str) -> int:
        return e.memory[self.os[name]] | e.memory[self.os[name] + 1] << 8


class ConnectTest(OsTest):
    TITLE, WAIT, HINT = f"OS31: OS.SPG 0.{VERSION}", "Trying again...", "To run WC: RESET, hold SPACE"

    def message(self, e: EvoOs, text: str) -> None:
        self.assertEqual(self.screen(e), [self.TITLE, text, self.WAIT, self.HINT])
        attributes = e.page(5)[0x1800:0x1B00]
        self.assertEqual(attributes, b"\x07" * 128 + b"\x42" * 32 + b"\x07" * 608)
        self.assertEqual((e.outs[VCONFIG][-1], e.outs[0x01AF][-1]), (0, 5))

    def test_hello_says_who_we_are(self) -> None:
        for device, cache in ((SD1, 0), (SMUC_S, 1), (0xFF, 1)):
            with self.subTest(device):
                e = self.last = self.disks()
                e.nvram[0xB2], e.nvram[0xB3] = device, cache
                e.start_agent(self.code)
                e.until(lambda: e.app.hellos)
                self.assertEqual([h for _, h in e.app.hellos], [bytes([1, 0, VERSION, device, 1])])
                self.assertLess(e.app.hellos[0][0], 0.5 * SECOND)
                self.assertEqual(e.outs[0x20AF][-1], 2 | cache << 2)
                e.pass_time(5)
                self.assertEqual(len(e.app.hellos), 1)
                self.assertEqual(len(e.app.alives), 4)
                gaps = [b - a for a, b in zip(e.app.alives, e.app.alives[1:])]
                for gap in gaps:
                    self.assertAlmostEqual(gap / SECOND, 49 * FRAME / SECOND, delta=0.03)
                self.assertEqual(self.screen(e), [])
                self.assertEqual(set(e.border), {0})
                self.assertEqual(e.app.inputs, [bytes([0, 255, 255, 255])])      # мыши и джойстика нет

    def test_silent_esp_is_reported_after_five_seconds(self) -> None:
        e = self.last = self.disks()
        e.connect(None)
        e.start_agent(self.code)
        e.pass_time(4.8)
        self.assertEqual(self.screen(e), [])
        e.pass_time(3)
        self.message(e, "ESP32 DOES NOT ANSWER!")
        # ESP включилась: здороваемся, сообщение стирается
        e.connect(OsEsp())
        e.until(lambda: e.app.alives, 8)
        self.assertEqual(self.screen(e), [])
        self.assertEqual(len(e.app.hellos), 1)

    def test_channel_works_but_nobody_answers_hello(self) -> None:
        app = OsEsp()
        app.hello_answer = None
        e = self.last = self.disks()
        e.connect(app)
        e.start_agent(self.code)
        e.pass_time(9)
        self.message(e, "ESP32 DOES NOT ANSWER!")
        self.assertGreaterEqual(len(app.hellos), 3)
        app.hello_answer = frame(R_HELLO, b"\0")
        e.until(lambda: app.alives, 8)
        self.assertEqual(self.screen(e), [])

    def test_firmware_without_os_and_wrong_version(self) -> None:
        for answer, text in ((frame(0xEE, b"unsupported:47"), "ESP32 FIRMWARE HAS NO OS!"),
                             (frame(R_HELLO, b"\1"), "OS.SPG DOES NOT FIT ESP32!")):
            with self.subTest(text):
                app = OsEsp()
                app.hello_answer = answer
                e = self.last = self.disks()
                e.connect(app)
                e.start_agent(self.code)
                e.pass_time(1.5)
                self.message(e, text)
                self.assertEqual(app.alives, [])
                shown = len(e.outs[VCONFIG])
                e.pass_time(3)
                self.assertEqual(len(e.outs[VCONFIG]), shown, "то же сообщение рисуется заново — экран мигает")
                app.hello_answer = frame(R_HELLO, b"\0")
                e.until(lambda: app.alives, 5)
                self.assertEqual(self.screen(e), [])

    def test_message_changes_when_the_reason_changes(self) -> None:
        app = OsEsp()
        app.hello_answer = frame(0xEE, b"unsupported:47")
        e = self.last = self.disks()
        e.connect(app)
        e.start_agent(self.code)
        e.pass_time(1.5)
        e.connect(None)
        e.pass_time(8)
        self.message(e, "ESP32 DOES NOT ANSWER!")

    def test_esp_dies_and_comes_back(self) -> None:
        """Пропала посреди музыки: через 3–5 секунд — тишина и экран Evo; вернулась — снова HELLO."""
        e = self.last = self.agent(SD1)
        self.assertEqual(e.order(SCREEN, b"\1")[0], 0)
        self.assertEqual(e.outs[VCONFIG][-1], 4)
        self.assertEqual(e.order(SND_OPEN, bytes([1]) + struct.pack("<H", 320))[0], 0)
        e.order(SND_PUT, bytes([1, 1, 8, 15, 0, 200]) * 5)
        e.order(SND_CTL, bytes([PLAY]))
        e.pass_time(0.3)
        e.sound.clear()
        e.connect(None)
        gone = e.now
        e.until(lambda: e.outs[VCONFIG][-1] == 0, 8)
        self.assertGreater((e.now - gone) / SECOND, 1.5)
        e.pass_time(0.1)
        self.assertEqual(self.cell(e, "SndState"), CLOSED)
        self.assertEqual(e.sound[-3:], [(e.sound[-3][0], AY_DATA, 0), (e.sound[-2][0], AY_REG, 10),
                                        (e.sound[-1][0], AY_DATA, 0)])
        e.ps2 += [0x1C, 0xF0, 0x1C]                     # нажимали, пока ESP не было: ей это уже не нужно
        e.connect(OsEsp())
        e.until(lambda: e.app.alives, 12)
        self.assertEqual(len(e.app.hellos), 1)
        self.assertEqual(e.read(SD1, 5, 1)[0], 0)
        e.ps2 += [0x32]
        e.pass_time(0.1)
        self.assertEqual(b"".join(i[4:] for i in e.app.inputs), b"\x32")

    def test_restarted_esp_does_not_know_us(self) -> None:
        e = self.last = self.agent(SD1)
        e.app.alive_answer = frame(R_ALIVE, b"\1")
        e.until(lambda: len(e.app.hellos) == 2, 3)
        e.app.alive_answer = frame(R_ALIVE, b"\0")
        alives = len(e.app.alives)
        e.pass_time(3)
        self.assertEqual(len(e.app.hellos), 2)
        self.assertGreaterEqual(len(e.app.alives), alives + 2)

    def test_two_lost_alive_answers_are_forgiven(self) -> None:
        e = self.last = self.agent(SD1)
        answer, e.app.alive_answer = e.app.alive_answer, None
        count = len(e.app.alives)
        e.until(lambda: len(e.app.alives) == count + 2)
        e.app.alive_answer = answer
        e.pass_time(4)
        self.assertEqual(len(e.app.hellos), 1)

    def test_foreign_frames_are_ignored(self) -> None:
        e = self.last = self.agent(SD1)
        for code, data in ((0xEE, b"unsupported:4A"), (0xF0, b"ready"), (0x80, b""), (0xDB, b"\1\2"), (0xD0, b""),
                           (0xD0, b"\0\2\1\0"), (0xC7, b"\1"), (0xC8, b""), (0xC9, b"\0" * 1024), (0xCA, b"\1\0"),
                           (0xCB, b"\1" * 9)):
            e.send(code, data)
        e.pass_time(0.5)
        self.assertEqual((e.app.done, e.app.blocks, len(e.app.hellos)), ([], [], 1))
        self.assertEqual(e.read(SD1, 1, 2)[1], e.disk[SD1].read(1) + e.disk[SD1].read(2))


class DiskTest(OsTest):
    def test_external_ide_without_dma(self) -> None:
        for config in (3, 6, 7):
            e = self.last = self.agent(NEMO_M, NEMO_S)
            e.vdac_version = config
            for drive in (NEMO_M, NEMO_S):
                image = self.fill(e.disk[drive], 17, 15, 23 + drive)
                self.assertEqual(e.read(drive, 17, 1), (0, image[:512]))
                self.assertEqual(e.read(drive, 17, 0x8F), (0, image))
                self.assertEqual(e.read(drive, 17, 15), (0, image))
            self.assertEqual(e.order(INFO, b"\xff\xff"), (0, bytes([0x9F, 0x9F])))
            self.assertFalse(e.nemo_dma)

    def test_nemo_late_drq(self) -> None:
        """После последнего слова DRQ уходит с задержкой. Повторно читать DATA уже нельзя."""
        e = self.last = self.agent(NEMO_M)
        expected = self.fill(e.disk[NEMO_M], 117, 15, 47)
        self.assertEqual(e.read(NEMO_M, 117, 1), (0, expected[:512]))
        disk = e.nemo.disks[0]
        status = disk.status
        left = 9

        def delayed():
            nonlocal left
            value = status()
            if left and len(e.nemo_dma) == 16 and value == 0x50:
                left -= 1
                return value | 8
            return value

        disk.status = delayed
        self.assertEqual(e.read(NEMO_M, 117, 0x8F), (0, expected))
        self.assertEqual(left, 0)
        self.assertEqual(e.order(INFO, b"\xff\xff"), (0, bytes([0x13, 0])))
        self.assertEqual(e.read(NEMO_M, 117, 15), (0, expected))
        self.assertEqual(len(e.nemo_dma), 31)

    def test_nemo_path_info(self) -> None:
        for fault, probe in (("", 1), ("bad", 0x81), ("absent", 0x85)):
            e = self.last = self.agent(NEMO_M, NEMO_S)
            e.nemo_fault = fault
            def status(master, slave=0):
                reads = [disk.read_counts[:] for disk in e.nemo.disks]
                self.assertEqual(e.order(INFO, b"\xff\xff"), (0, bytes([master, slave])))
                self.assertEqual(reads, [disk.read_counts for disk in e.nemo.disks])
            status(0)
            image = self.fill(e.disk[NEMO_M], 17, 15, 43)
            self.assertEqual(e.read(NEMO_M, 17, 1), (0, image[:512]))
            status(probe)
            self.assertEqual(e.read(NEMO_M, 17, 0x8F), (0, image))
            status(probe | 2)
            self.assertEqual(e.read(NEMO_M, 17, 15), (0, image))
            status(probe | 2)
            self.assertEqual(len(e.nemo_dma), 1 if fault else 31)
            e.nemo_fault = ""
            self.assertEqual(e.read(NEMO_S, 17, 0x82)[0], 0)
            status(probe | 2, 3)

    def test_nemo_stream(self) -> None:
        e = self.last = self.agent(NEMO_M, NEMO_S, SD1, SMUC_M)
        for i, dev in enumerate((NEMO_M, NEMO_S)):
            disk = e.nemo.disks[i]
            image = self.fill(e.disk[dev], 65534, 15, dev)
            # Первый сектор сверяется двумя способами, остальные одной командой.
            self.assertEqual(e.read(dev, 65534, 0x8F), (0, image))
            self.assertEqual(disk.read_counts, [1, 1, 14])
            for n in range(1, 16):
                for flag in (0x80, 0):
                    disk.read_counts.clear()
                    self.assertEqual(e.read(dev, 65534, n | flag), (0, image[:512*n]))
                    self.assertEqual(disk.read_counts, [n])
        for dev in (SMUC_M, SD1):
            self.assertNotEqual(e.read(dev, 30, 0x82)[0], 0)
        for count in (0x80, 0x90, 0xFF):
            self.assertNotEqual(e.read(NEMO_M, 30, count)[0], 0)

    def test_nemo_fast_without_dma(self) -> None:
        for fault in ("absent", "bad"):
            e = self.last = self.agent(NEMO_M)
            e.nemo_fault = fault
            image = self.fill(e.disk[NEMO_M], 42, 15, 4711)
            self.assertEqual(e.read(NEMO_M, 42, 0x8F), (0, image))
            self.assertEqual(e.read(NEMO_M, 44, 0x85), (0, image[1024:3584]))
            self.assertEqual(e.nemo.disks[0].read_counts[-2:], [14, 5])
            self.assertEqual(e.read(NEMO_M, 42, 15), (0, image))
            self.assertEqual(len(e.nemo_dma), 1)
            self.assertEqual(e.lost, [])

    def test_nemo_dma(self) -> None:
        e = self.last = self.agent(NEMO_M, NEMO_S, SMUC_M)
        for dev in (NEMO_M, SMUC_M, NEMO_S):
            image = self.fill(e.disk[dev], 65534, 15, dev)
            e.nemo_dma.clear()
            self.assertEqual(e.read(dev, 65534, 15), (0, image))
            self.assertEqual(e.nemo_dma, [] if dev == SMUC_M else [self.os["BUF_PAGE"] * PAGE + 512 * i for i in range(15)])
            e.nemo_dma.clear()
            self.assertEqual(e.read(dev, 65536, 1), (0, image[1024:1536]))
            self.assertEqual(len(e.nemo_dma), int(dev != SMUC_M))

    def test_nemo_pio_fallback(self) -> None:
        for fault in ("absent", "bad"):
            e = self.last = self.agent(NEMO_M, NEMO_S)
            e.nemo_fault = fault
            image = self.fill(e.disk[NEMO_M], 43, 15, 11)
            self.assertEqual(e.read(NEMO_M, 43, 15), (0, image))
            self.assertEqual(e.read(NEMO_M, 45, 1), (0, image[1024:1536]))
            self.assertEqual(len(e.nemo_dma), 1)
            e.nemo_fault = ""
            other = self.fill(e.disk[NEMO_S], 43, 3, 12)
            self.assertEqual(e.read(NEMO_S, 43, 3), (0, other))
            self.assertEqual(len(e.nemo_dma), 4)

    def fill(self, blocks: Blocks, lba: int, count: int, seed: int) -> bytes:
        data = random.Random(seed).randbytes(512 * count)
        for i in range(count):
            blocks.data[lba + i] = data[512 * i:512 * i + 512]
        return data

    def test_all_six_devices_in_turn(self) -> None:
        """Приказы вперемешку: каждый диск помнит своё состояние, данные — с нужного."""
        e = self.last = self.agent(*DISKS)
        rng = random.Random(1)
        data = {}
        for device in DISKS:
            data[device] = self.fill(e.disk[device], 0x5F00, 64, device)
        for step in range(48):
            device = DISKS[step] if step < 6 else rng.choice(DISKS)
            count, at = rng.randint(1, 15), rng.randint(0, 49)
            with self.subTest(step=step, device=device, at=at, count=count):
                self.assertEqual(e.read(device, 0x5F00 + at, count), (0, data[device][at * 512:(at + count) * 512]))
                new = rng.randbytes(512 * rng.randint(1, 15))
                self.assertEqual(e.write(device, 0x9000 + at, new), 0)
                for i in range(len(new) // 512):
                    self.assertEqual(e.disk[device].data[0x9000 + at + i], new[i * 512:i * 512 + 512])
                self.assertEqual(e.order(SYNC, bytes([device])), (0, b""))
        for device in IDE:
            disk = (e.nemo if device < 3 else e.smuc).disks[(device - 1) % 3]
            self.assertGreaterEqual(disk.commands.count(0xE7), 1)

    def test_every_count_of_sectors(self) -> None:
        for device in (SD1, NEMO_M):
            e = self.last = self.agent(device)
            data = self.fill(e.disk[device], 100, 15, 3)
            for count in range(1, 16):
                self.assertEqual(e.read(device, 100, count), (0, data[:count * 512]))
                new = random.Random(count).randbytes(count * 512)
                self.assertEqual(e.write(device, 500, new), 0)
                self.assertEqual(b"".join(e.disk[device].data[500 + i] for i in range(count)), new)
                self.assertEqual(e.app.pulls, [(i, e.seq) for i in range(0, count, 2)])
            for count in (0, 16, 255):
                self.assertEqual(e.read(device, 100, count), (0xD2, b""))
                self.assertEqual(e.order(WRITE, struct.pack("<BIB", device, 100, count)), (0xD2, b""))

    def test_old_and_new_card_together(self) -> None:
        """У старой карты SD адрес — в байтах, у новой — в секторах: у каждой — свой, сколько ни меняй."""
        e = self.disks(SD1, SD2)
        e.sd[1].high_capacity = False
        e.sd[1].blocks.sectors = 1 << 21
        e.start_agent(self.code)
        e.until(lambda: e.app.alives)
        self.last = e
        one, two = self.fill(e.disk[SD1], 0x4_0000, 4, 1), self.fill(e.disk[SD2], 0x4_0000, 4, 2)
        for _ in range(3):
            self.assertEqual(e.read(SD1, 0x4_0000, 4), (0, one))
            self.assertEqual(e.read(SD2, 0x4_0000, 4), (0, two))
            self.assertEqual(e.write(SD2, 77, two), 0)
            self.assertEqual(e.disk[SD2].data[80], two[3 * 512:])
            self.assertNotIn(77, e.disk[SD1].data)
        self.assertEqual(e.order(INFO, bytes([SD2]))[1][:2], b"\1\0")
        self.assertEqual(e.order(INFO, bytes([SD1]))[1][:2], b"\1\1")

    def test_far_sectors(self) -> None:
        e = self.last = self.agent(SD1, SMUC_S)
        e.disk[SD1].sectors = 1 << 32
        e.disk[SMUC_S].sectors = 1 << 28
        for device, lba in ((SD1, 0xFFFF_FFFD), (SD1, 0x0001_FFFF), (SMUC_S, 0x0FFF_FFFD), (SMUC_S, 0x00FF_FFFE)):
            data = self.fill(e.disk[device], lba, 3, lba) if lba + 3 <= 1 << 32 else b""
            self.assertEqual(e.read(device, lba, 3), (0, data))
            self.assertEqual(e.write(device, lba, data[::-1]), 0)
            self.assertEqual(e.disk[device].data[lba + 2], data[::-1][1024:])
        self.assertEqual(e.read(SMUC_S, 0x1000_0000, 1), (0xF3, b""))
        self.assertEqual(e.read(SMUC_S, 7, 1)[0], 0)

    def test_info(self) -> None:
        e = self.last = self.agent(*DISKS)
        for device in DISKS:
            result, data = e.order(INFO, bytes([device]))
            self.assertEqual(result, 0)
            if device in (SD1, SD2):
                card = e.sd[device == SD2]
                self.assertEqual(data, b"\1\1" + card.csd + card.cid)
            else:
                disk = (e.nemo if device < 3 else e.smuc).disks[(device - 1) % 3]
                self.assertEqual(data, b"\2" + disk.identity)

    def test_absent_devices(self) -> None:
        """Нет такого устройства — ответ сразу; карты нет — после попытки включить."""
        for present in ((), (SD1,), (NEMO_M, SMUC_S)):
            e = self.last = self.agent(*present)
            for device in (NEMO_M, NEMO_S, RS232, SMUC_M, SMUC_S, 7, 0xFF):
                if device in present:
                    self.assertEqual(e.read(device, 1, 1)[0], 0)
                    continue
                for code, tail in ((READ, struct.pack("<IB", 0, 1)), (WRITE, struct.pack("<IB", 0, 1)), (SYNC, b""),
                                   (INFO, b"")):
                    at = e.now
                    self.assertEqual(e.order(code, bytes([device]) + tail), (0xD1, b""))
                    self.assertLess(e.now - at, SECOND // 20)
            if SD1 not in present:
                self.assertIn(e.read(SD1, 0, 1, 20)[0], (0xE1, 0xE2))

    def test_card_taken_out_and_put_back(self) -> None:
        for device in (SD1, SD2):
            e = self.last = self.agent(device)
            slot, card = device == SD2, e.sd[device == SD2]
            self.assertEqual(e.read(device, 9, 2)[0], 0)
            e.sd[slot] = None
            self.assertIn(e.read(device, 9, 2, 20)[0], (0xE1, 0xE2))
            self.assertIn(e.order(SYNC, bytes([device]), 20)[0], (0xE1, 0xE2))
            card.idle = True
            e.sd[slot] = card
            data = self.fill(e.disk[device], 9, 2, 5)
            self.assertEqual(e.read(device, 9, 2, 20), (0, data))

    def test_errors_of_the_disk(self) -> None:
        for device, code in ((SD1, 0xE2), (NEMO_S, 0xF2)):
            e = self.last = self.agent(device)
            blocks = e.disk[device]
            blocks.fail[33] = 1
            self.assertEqual(e.read(device, 30, 5), (code, b""))
            self.assertEqual(e.read(device, 30, 5)[0], 0)
            blocks.fail_write[41] = 1
            self.assertEqual(e.write(device, 40, bytes(range(256)) * 6), code)
            self.assertEqual(e.write(device, 40, bytes(range(256)) * 6), 0)
            self.assertEqual(blocks.data[42], bytes(range(256)) * 2)
        e.nemo.disks[1].flush_fails = True
        self.assertEqual(e.order(SYNC, bytes([NEMO_S])), (0xF2, b""))
        e.nemo.disks[1].flush_fails = False
        self.assertEqual(e.order(SYNC, bytes([NEMO_S])), (0, b""))

    def test_write_without_data(self) -> None:
        e = self.last = self.agent(SD1)
        for cut in (1, 512, 1024):
            e.app.pull_cut = cut
            self.assertEqual(e.write(SD1, 40, bytes(1024)), 0xD4)
        e.app.pull_cut, e.app.pull_silent = 0, True
        self.assertEqual(e.write(SD1, 40, bytes(1024), 60), 0xD4)
        e.app.pull_silent = False
        self.assertEqual(e.disk[SD1].writes, [])
        self.assertEqual(e.write(SD1, 40, b"x" * 1024), 0)

    def test_no_dma_in_firmware(self) -> None:
        e = self.disks(SD1)
        e.link.put = False
        e.start_agent(self.code)
        self.last = e
        e.until(lambda: e.app.hellos)
        self.assertEqual(e.app.hellos[0][1][4], 0)
        self.assertEqual(e.read(SD1, 1, 1), (0xD3, b""))
        self.assertEqual(e.write(SD1, 1, b"z" * 512), 0)

    def test_repeated_orders(self) -> None:
        """Тот же номер: чтение и запись исполняются снова, INFO — прежний ответ, без обращения к диску."""
        e = self.last = self.agent(SD1, NEMO_M)
        first = e.order(INFO, bytes([NEMO_M]), seq=9)
        commands = list(e.nemo.disks[0].commands)
        self.assertEqual(e.order(INFO, bytes([NEMO_M]), seq=9), first)
        self.assertEqual(e.nemo.disks[0].commands, commands)
        self.assertEqual(e.order(READ, struct.pack("<BIB", SD1, 3, 1), seq=9)[0], 0)
        self.assertEqual(e.order(READ, struct.pack("<BIB", SD1, 3, 1), seq=9)[0], 0)
        self.assertEqual(e.disk[SD1].reads[-2:], [3, 3])
        self.assertEqual(e.order(INFO, bytes([NEMO_M]), seq=9), first)
        self.assertGreater(len(e.nemo.disks[0].commands), len(commands))

    def test_wrong_orders(self) -> None:
        e = self.last = self.agent(SD1)
        for code, data in ((SYNC, b""), (SYNC, b"\0\0"), (INFO, b""), (INFO, b"\0\1\2"), (CELLS_GET, b""),
                           (CELLS_GET, b"\0" * 600), (CELLS_SET, b""), (CELLS_SET, b"\x30"), (CELLS_SET, b"\x30\1\x31"),
                           (SCREEN, b""), (SCREEN, b"\2"), (SCREEN, b"\1\1"), (SND_OPEN, b"\1\x40"),
                           (SND_OPEN, b"\1\x40\1\0"), (SND_OPEN, b"\1\x13\0"), (SND_OPEN, b"\1\x41\1"),
                           (SND_PUT, b"\0\1"), (SND_CTL, b""), (SND_CTL, b"\4"), (SND_CTL, b"\5"), (SND_CTL, b"\1"), (SND_CTL, b"\2"),
                           (SND_CTL, b"\0\0"), (PORTS, b"\6"), (PORTS, b"\0"), (PORTS, b"\1\2\3"), (PORTS, b"\2\2"),
                           (PORTS, b"\3\2\3\4"), (PORTS, b"\4\1"), (PORTS, b"\5" + b"\0" * 7),
                           (PORTS, b"\5" + b"\0" * 6 + b"\2\0\7"), (RUN_WC, b""), (RUN_WC, b"\0\0"),
                           (RUN_WC, b"\0\1" + b"\0" * 5), (RUN_WC, b"\0\xAB" + b"\0" * 1000)):
            with self.subTest(code=hex(code), data=data[:12]):
                self.assertEqual(e.order(code, data)[0], 0xD5)
        self.assertEqual(e.read(SD1, 3, 1)[0], 0)
        self.assertEqual(e.sound, [])

    def test_alive_answers_lost_behind_write_orders(self) -> None:
        """Ответ на ALIVE стоит в очереди за приказом записи: агент в это время ждёт секторы и ответ выбросит. Но приказ сам говорит, что
        ESP жива: сколько бы таких ответов ни пропало, агент заново не здоровается. До 0.4 здоровался после третьего, и долгая запись
        обрывалась (плата, 27.12.2026)."""
        e = self.last = self.agent(SD1)
        app, data = e.app, random.Random(1).randbytes(2 * 512)
        app.wdata = data
        app.alive_answer = frame(WRITE, bytes([77]) + struct.pack("<BIB", SD1, 500, 2)) + frame(R_ALIVE, b"\0")
        count = len(app.alives)
        e.until(lambda: len(app.alives) >= count + 6, 10)
        self.assertEqual(len(app.hellos), 1, "агент поздоровался заново")
        self.assertGreaterEqual(len(app.done), 5)
        self.assertEqual({(number, result) for number, result, _ in app.done}, {(77, 0)})
        self.assertEqual(b"".join(e.disk[SD1].data[500 + i] for i in range(2)), data)

    # --- записать и сверить одним приказом (0.5) ---

    def test_store_every_count_of_sectors(self) -> None:
        """Секторы приходят блоками по просьбе агента, ложатся на диск, а обратно уходит то, что на диске после записи."""
        for device in (SD1, NEMO_M, SMUC_S):
            e = self.last = self.agent(device)
            for count in range(1, 16):
                new = random.Random(100 * device + count).randbytes(count * 512)
                self.assertEqual(e.store(device, 700, new), (0, new))
                self.assertEqual(b"".join(e.disk[device].data[700 + i] for i in range(count)), new)
                self.assertEqual(e.disk[device].writes[-count:], list(range(700, 700 + count)))
                self.assertEqual(e.app.gives, [(i, e.seq) for i in range(count + 1)])   # последняя просьба — «дошёл ли последний»
                self.assertEqual(e.app.pulls, [])                                       # кадров с секторами здесь нет
            for count in (0, 16, 255):
                self.assertEqual(e.order(STORE, struct.pack("<BIB", device, 100, count)), (0xD2, b""))
            self.assertEqual(e.read(device, 700, 15)[0], 0)                             # и обычное чтение после этого живо

    def test_store_sends_back_what_the_disk_holds(self) -> None:
        """Сверяет ESP, поэтому обратно должно уйти прочитанное с диска, а не полученное от неё: диск записал не то — это видно."""
        for device in (SD1, NEMO_M):
            e = self.last = self.agent(device)
            blocks, data = e.disk[device], random.Random(8).randbytes(3 * 512)
            keep = blocks.write

            def spoil(lba: int, sector: bytes, keep=keep) -> bool:                      # второй сектор диск «записывает» с ошибкой
                return keep(lba, sector if lba != 501 else bytes(a ^ 1 for a in sector))
            blocks.write = spoil
            result, back = e.store(device, 500, data)
            self.assertEqual(result, 0)
            self.assertEqual((back[:512], back[1024:]), (data[:512], data[1024:]))
            self.assertEqual(back[512:1024], bytes(a ^ 1 for a in data[512:1024]))

    def test_store_block_damaged_on_the_way(self) -> None:
        """Блок дошёл до Evo с ошибкой: ESP видит это по обратной посылке и выставляет его снова. Трижды подряд — отказывает, и на
        диск не идёт ничего."""
        e = self.last = self.agent(NEMO_M)
        data = random.Random(3).randbytes(5 * 512)
        e.link.corrupt_blocks = 2
        self.assertEqual(e.store(NEMO_M, 300, data), (0, data))
        self.assertEqual(e.disk[NEMO_M].writes, list(range(300, 305)))
        self.assertEqual(e.link.echo_results[:3], [False, False, True])
        e.link.corrupt_blocks = 3
        self.assertEqual(e.store(NEMO_M, 400, data), (0xD4, b""))
        self.assertEqual(e.disk[NEMO_M].writes, list(range(300, 305)))
        self.assertEqual(e.store(NEMO_M, 400, data), (0, data))                         # и после отказа всё работает
        self.assertEqual(e.read(NEMO_M, 400, 5), (0, data))

    def test_store_of_an_order_nobody_waits_for(self) -> None:
        """Приказ пришёл второй раз, когда ESP ждёт уже следующего. Блоков для него она не даст: секторы следующего приказа легли бы
        на чужое место."""
        e = self.last = self.agent(SD1)
        data = b"n" * 1024
        e.app.wdata, e.app.store_seq = data, 50
        self.assertEqual(e.order(STORE, struct.pack("<BIB", SD1, 40, 2), seq=49), (0xD4, b""))
        self.assertEqual(e.app.gives, [(0, 49)])
        self.assertEqual(e.disk[SD1].writes, [])
        self.assertEqual(e.store(SD1, 40, data, seq=50), (0, data))
        self.assertEqual(e.store(SD1, 40, data, seq=50), (0, data))                     # тот же номер — исполняется снова, это безвредно
        self.assertEqual(e.disk[SD1].writes, [40, 41, 40, 41])
        self.assertEqual(e.order(STORE, struct.pack("<BIB", SD1, 40, 3), seq=50), (0xD4, b""))   # секторов у ESP меньше, чем в приказе
        self.assertEqual(e.disk[SD1].writes, [40, 41, 40, 41])

    def test_store_errors_of_the_disk(self) -> None:
        for device, code in ((SD1, 0xE2), (NEMO_S, 0xF2)):
            e = self.last = self.agent(device)
            blocks, data = e.disk[device], bytes(range(256)) * 6
            blocks.fail_write[41] = 1
            self.assertEqual(e.store(device, 40, data), (code, b""))
            self.assertEqual(e.store(device, 40, data), (0, data))
            blocks.fail[41] = 1                                                         # записалось, а обратно не читается
            self.assertEqual(e.store(device, 40, data), (code, b""))
            self.assertEqual(e.store(device, 40, data), (0, data))
        self.assertEqual(e.store(RS232, 40, data), (0xD1, b""))
        e = self.last = self.agent(SD1)
        self.assertEqual(e.store(NEMO_M, 40, data), (0xD1, b""))                        # диска нет

    def test_store_without_dma(self) -> None:
        """Без блоков DMA этого приказа нет: ESP тогда пишет по-прежнему, кадрами."""
        e = self.disks(SD1)
        e.link.put = False
        e.start_agent(self.code)
        self.last = e
        e.until(lambda: e.app.hellos)
        self.assertEqual(e.store(SD1, 1, b"z" * 512), (0xD3, b""))
        self.assertEqual(e.disk[SD1].writes, [])

    def test_store_and_other_orders_in_turn(self) -> None:
        """Вперемешку с чтением, прежней записью и вопросами «ESP жива?»: полминуты работы, сеанс один."""
        e = self.last = self.agent(SD1, NEMO_M)
        dice, end = random.Random(11), e.time() + 20 * SECOND
        while e.time() < end:
            device, lba, count = dice.choice((SD1, NEMO_M)), dice.randrange(1000, 1100), dice.randrange(1, 16)
            data = dice.randbytes(count * 512)
            if dice.random() < 0.7:
                self.assertEqual(e.store(device, lba, data), (0, data))
            else:
                self.assertEqual(e.write(device, lba, data), 0)
            self.assertEqual(e.read(device, lba, count), (0, data))
        self.assertEqual(len(e.app.hellos), 1)
        self.assertGreaterEqual(len(e.app.alives), 8)


class PortsTest(OsTest):
    def test_clock_is_read_and_set(self) -> None:
        e = self.last = self.agent()
        time = {0: 0x59, 2: 0x30, 4: 0x21, 6: 0x02, 7: 0x22, 8: 0x12, 9: 0x26, 0x0B: 0x02}
        for cell, value in time.items():
            e.nvram[cell] = value
        cells = bytes([0, 2, 4, 6, 7, 8, 9, 0x0B, 0])
        self.assertEqual(e.order(CELLS_GET, cells), (0, bytes(time[c] for c in cells)))
        new = {0x0B: 0x82, 0: 0x01, 2: 0x02, 4: 0x03, 6: 0x05, 7: 0x31, 8: 0x01, 9: 0x27}
        before = bytes(e.nvram)
        pairs = b"".join(bytes(p) for p in new.items()) + b"\x0B\x02"
        self.assertEqual(e.order(CELLS_SET, pairs), (0, b""))
        want = bytearray(before)
        for cell, value in new.items():
            want[cell] = value
        want[0x0B] = 0x02
        self.assertEqual(bytes(e.nvram), bytes(want))
        self.assertEqual(e.order(CELLS_GET, bytes(range(0xB0, 0xF0))), (0, before[0xB0:0xF0]))

    def test_keyboard_after_the_clock(self) -> None:
        """Часы и клавиатура — за одними портами: ни байта не пропало и не перепутано."""
        e = self.last = self.agent()
        self.assertIsNotNone(e.ps2)
        e.app.inputs.clear()
        sent = bytearray()
        rng = random.Random(4)
        for _ in range(40):
            keys = bytes(rng.randint(1, 255) for _ in range(rng.randint(1, 12)))
            e.ps2 += keys
            sent += keys
            self.assertEqual(e.order(CELLS_GET, b"\0\2")[0], 0)
            e.pass_time(rng.random() * 0.01)
        e.pass_time(0.1)
        self.assertEqual(b"".join(i[4:] for i in e.app.inputs), bytes(sent))

    def test_keyboard_during_a_stream_of_orders(self) -> None:
        e = self.last = self.agent(SD1)
        e.app.inputs.clear()
        for i in range(30):
            e.ps2 += [i + 1]
            e.read(SD1, i, 15)                      # следующий приказ — сразу за ответом, без передышки
        got = [b for k in e.app.inputs for b in k[4:]]
        self.assertGreaterEqual(len(got), 28, "клавиши ждали конца потока")
        e.pass_time(0.05)
        self.assertEqual([b for k in e.app.inputs for b in k[4:]], list(range(1, 31)))

    def test_keyboard_when_orders_are_waiting(self) -> None:
        """Приказы пришли пачкой, и новый всегда уже ждёт: клавиши уходят между ними, а не после всех."""
        e = self.last = self.agent(SD1)
        e.app.inputs.clear(), e.app.blocks.clear()
        e.ps2 += [1, 2, 3]
        for i in range(20):
            e.send(READ, bytes([100 + i]) + struct.pack("<BIB", SD1, i, 15))
        e.until(lambda: e.app.inputs)
        self.assertLess(len(e.app.blocks), 4)
        e.until(lambda: len(e.app.blocks) == 20)
        self.assertEqual([n for n, _, _ in e.app.blocks], list(range(100, 120)))

    def test_key_released_while_the_link_is_down(self) -> None:
        """Обмен не удался, а сеанс прежний: байты клавиатуры, уже взятые у AVR, и кнопки мыши уходят, когда связь вернулась."""
        e = self.last = self.agent()
        e.app.inputs.clear()
        e.ps2 += [0x1C]
        e.until(lambda: e.app.inputs)
        e.app.inputs.clear()
        busy, e.link.pump = e.link.pump, lambda: None                                   # прошивка занята: ничего не берёт и не отвечает
        written, e.slave.on_written = e.slave.on_written, lambda: None
        e.ps2 += [0xF0, 0x1C]
        e.mouse[0] = 0xFE
        e.pass_time(1.6)
        self.assertEqual((e.app.inputs, len(e.ps2)), ([], 0))
        e.link.pump, e.slave.on_written = busy, written
        e.until(lambda: e.app.inputs)
        self.assertEqual((len(e.app.hellos), e.app.inputs[0]), (1, bytes([0, 0xFE, 255, 255, 0xF0, 0x1C])))
        e.pass_time(0.1)
        self.assertEqual(b"".join(one[4:] for one in e.app.inputs), b"\xF0\x1C")

    def test_mouse_and_joystick(self) -> None:
        e = self.last = self.agent()
        e.joystick = 0x08
        e.pass_time(0.05)
        self.assertEqual(e.app.inputs[-1], bytes([8, 255, 255, 255]))
        e.mouse[:] = [0xFE, 17, 200]
        e.pass_time(0.05)
        self.assertEqual(e.app.inputs[-1], bytes([8, 0xFE, 17, 200]))

    def test_general_sound_by_script(self) -> None:
        e = self.last = self.agent()
        e.gs = GeneralSound()
        ask = bytes([1, 0xBB, 0, 0x23, 3, 0xBB, 0, 1, 0, 3, 0xBB, 0, 0x80, 0x80, 2, 0xB3, 0])
        self.assertEqual(e.order(PORTS, ask), (0, b"\x0F"))
        module = random.Random(5).randbytes(900)
        load = b"\5" + struct.pack("<HHBBH", 0xB3, 0xBB, 0x80, 0, len(module)) + module
        self.assertEqual(e.order(PORTS, bytes([1, 0xBB, 0, 0x30, 3, 0xBB, 0, 1, 0]) + load +
                                 bytes([1, 0xBB, 0, 0x31])), (0, b""))
        self.assertEqual((e.gs.commands, bytes(e.gs.data)), ([0x23, 0x30, 0x31], module))
        e.gs.stuck = True                       # больше ничего не берёт
        e.pass_time(0.1)
        at = e.now
        self.assertEqual(e.order(PORTS, bytes([2, 0x1F, 0, 3, 0xBB, 0, 1, 0, 2, 0x1F, 0])), (0xD6, b"\xFF"))
        self.assertLess(e.now - at, 0.4 * SECOND)
        e.gs.stuck = False
        e.pass_time(0.01)
        e.order(PORTS, bytes([3, 0xBB, 0, 1, 0]))
        e.gs.stuck, e.gs.data_wait = True, 1
        self.assertEqual(e.order(PORTS, load), (0xD6, b""))
        self.assertEqual(e.order(PORTS, b""), (0, b""))

    def test_script_writes_reads_and_waits(self) -> None:
        e = self.last = self.agent()
        e.sound.clear()
        script = bytes([1, 0xFD, 0xFF, 7, 1, 0xFD, 0xBF, 0x3F, 4]) + struct.pack("<H", 500) + bytes([1, 0xFD, 0xFF, 8])
        self.assertEqual(e.order(PORTS, script), (0, b""))
        self.assertEqual([(p, v) for _, p, v in e.sound], [(AY_REG, 7), (AY_DATA, 0x3F), (AY_REG, 8)])
        self.assertAlmostEqual((e.sound[2][0] - e.sound[1][0]) / 140, 500, delta=30)
        reads = bytes([2, 0x1F, 0]) * 341
        self.assertEqual(e.order(PORTS, reads), (0, b"\xFF" * 341))

    def test_screen(self) -> None:
        e = self.last = self.agent()
        for value, port in ((1, 4), (0, 0), (1, 4)):
            self.assertEqual(e.order(SCREEN, bytes([value])), (0, b""))
            self.assertEqual(e.outs[VCONFIG][-1], port)


GXOFFS, GYOFFS, VPAGE = 0x02AF, 0x04AF, 0x01AF
VID_TEXT, TEXT_PAGE = 0x83, 0xE8


def put(row: int, column: int, colour: int, text: bytes) -> bytes:
    return bytes([1, row, column, colour, len(text)]) + text


class TextTest(OsTest):
    """Приказ TEXT: текстовый экран Evo."""

    def line(self, e: EvoOs, row: int, column: int, size: int) -> tuple[bytes, bytes]:
        at = row * 256 + column
        page = e.page(TEXT_PAGE)
        return bytes(page[at:at + size]), bytes(page[at + 128:at + 128 + size])

    def test_screen_opens_clean(self) -> None:
        e = self.last = self.agent()
        self.assertEqual(e.order(TEXT, b"\0\x17"), (0, b""))
        self.assertEqual(bytes(e.page(TEXT_PAGE)), (b" " * 128 + b"\x17" * 128) * 64)
        font = (HERE.parent / "z80" / "font866.bin").read_bytes()
        self.assertEqual(bytes(e.page(TEXT_PAGE ^ 1))[:2048], font)
        self.assertEqual((e.outs[VCONFIG][-1], e.outs[VPAGE][-1]), (VID_TEXT, TEXT_PAGE))
        for port in (GXOFFS, GXOFFS + 256, GYOFFS, GYOFFS + 256):
            self.assertEqual(e.outs[port][-1], 0)

    def test_letters_colours_and_scroll(self) -> None:
        e = self.last = self.agent()
        steps = b"\0\x07" + put(0, 0, 0x47, b"VDAC4") + put(63, 78, 0x0A, b"ab") + put(5, 0, 1, bytes(range(128))) + b"\2\x23"
        self.assertEqual(e.order(TEXT, steps), (0, b""))
        self.assertEqual(self.line(e, 0, 0, 6), (b"VDAC4 ", b"\x47" * 5 + b"\x07"))
        self.assertEqual(self.line(e, 63, 77, 4), (b" ab ", b"\x07\x0A\x0A\x07"))
        self.assertEqual(self.line(e, 5, 0, 128), (bytes(range(128)), b"\1" * 128))
        self.assertEqual(self.line(e, 4, 0, 128), (b" " * 128, b"\7" * 128))
        self.assertEqual(self.line(e, 6, 0, 128), (b" " * 128, b"\7" * 128))
        self.assertEqual((e.outs[GYOFFS][-1], e.outs[GYOFFS + 256][-1]), (0x23 * 8 & 0xFF, 1))
        self.assertEqual(e.order(TEXT, b"\2\0"), (0, b""))
        self.assertEqual((e.outs[GYOFFS][-1], e.outs[GYOFFS + 256][-1]), (0, 0))

    def test_longest_order(self) -> None:
        e = self.last = self.agent()
        self.assertEqual(e.order(TEXT, b"\0\7"), (0, b""))
        rows = [bytes((row * 7 + i) & 0xFF for i in range(80)) for row in range(12)]
        steps = b"".join(put(row, 0, row, text) for row, text in enumerate(rows))
        self.assertGreater(len(steps), 1000)
        self.assertEqual(e.order(TEXT, steps), (0, b""))
        for row, text in enumerate(rows):
            self.assertEqual(self.line(e, row, 0, 80), (text, bytes([row]) * 80))

    def test_wrong_steps(self) -> None:
        e = self.last = self.agent()
        self.assertEqual(e.order(TEXT, put(0, 0, 7, b"x")), (0xD5, b""))                 # экран ещё не включён
        self.assertEqual(e.order(TEXT, b"\2\0"), (0xD5, b""))
        self.assertNotIn(VID_TEXT, e.outs[VCONFIG])
        self.assertEqual(e.order(TEXT, b"\0\7"), (0, b""))
        clean = bytes(e.page(TEXT_PAGE))
        for steps in (b"\3", b"\0", b"\1", b"\1\0\0\7", b"\1\0\0\7\0", b"\1\x40\0\7\1x", b"\1\0\0\7\2x", b"\1\0\x7F\7\2xy", b"\1\0\xFF\7\2xy", b"\2", b"\2\x40"):
            with self.subTest(steps=steps):
                self.assertEqual(e.order(TEXT, steps), (0xD5, b""))
        self.assertEqual(bytes(e.page(TEXT_PAGE)), clean)

    def test_monitor_and_text(self) -> None:
        e = self.last = self.agent()
        self.assertEqual(e.order(SCREEN, b"\1"), (0, b""))
        self.assertEqual(e.order(TEXT, b"\0\7"), (0, b""))                               # монитор у VDAC4: отбирать его нельзя
        self.assertEqual(e.outs[VCONFIG][-1], 4)
        self.assertEqual(e.order(SCREEN, b"\0"), (0, b""))
        self.assertEqual(e.outs[VCONFIG][-1], VID_TEXT)

    def test_lost_esp_returns_the_usual_screen(self) -> None:
        e = self.last = self.agent()
        self.assertEqual(e.order(TEXT, b"\0\7" + b"\2\x3F"), (0, b""))
        e.app.alive_answer = None
        e.app.hello_answer = None
        e.until(lambda: e.outs[VCONFIG][-1] == 0, 8)
        self.assertEqual((e.outs[VPAGE][-1], e.outs[GYOFFS][-1], e.outs[GYOFFS + 256][-1]), (5, 0, 0))

    def test_disks_and_text_together(self) -> None:
        e = self.last = self.agent(SD1)
        self.assertEqual(e.order(TEXT, b"\0\7"), (0, b""))
        for i in range(6):
            self.assertEqual(e.order(TEXT, put(i, 0, 7, b"line %d" % i)), (0, b""))
            result, data = e.read(SD1, 100 + i, 3)
            self.assertEqual((result, data), (0, b"".join(e.disk[SD1].read(100 + i + k) for k in range(3))))
        self.assertEqual([self.line(e, i, 0, 6)[0] for i in range(6)], [b"line %d" % i for i in range(6)])


OWN_PAGES = (2, *range(0xE8, 0xF0))                     # на них стоит агент


def put_bytes(page: int, offset: int, data: bytes) -> bytes:
    return struct.pack("<BH", page, offset) + data


def fetch(device: int, lba: int, skip: int, count: int, page: int, offset: int) -> bytes:
    return struct.pack("<BIHHBH", device, lba, skip, count, page, offset)


def call(page0: int, page1: int, page3: int, address: int, hl: int = 0, de: int = 0, ix: int = 0) -> bytes:
    return struct.pack("<3B4H", page0, page1, page3, address, hl, de, ix)


class RunTest(OsTest):
    """Приказы PUT, FETCH, CALL и START."""

    def unchanged(self, e: EvoOs, before: dict[int, bytes], *but: int) -> None:
        for page in range(256):
            if page not in (*OWN_PAGES, *but):
                self.assertEqual(e.page(page), before[page], f"страница #{page:02X}")

    def windows(self, e: EvoOs) -> None:
        """Окна и регистры — такие, какими их всегда держит агент."""
        self.assertEqual((e.map[:3], e.memconfig), ([3, 5, 2], 1))
        self.assertEqual((e.machine.alt_hl, e.machine.iy), (0x2758, 0x5C3A))
        self.assertTrue(e.machine.iff1)

    def test_bytes_into_pages(self) -> None:
        e = self.last = self.agent()
        rng = random.Random(1)
        want = {page: bytearray(e.page(page)) for page in range(256)}
        for page, offset, count in ((0, 0, 1), (0xFF, 0x3FFF, 1), (5, 0x1B00, 1020), (0x40, 0x4000 - 1020, 1020), (0xF7, 0x1000, 1019),
                                    (0xE7, 0, 300), (0xF0, 7, 256), (1, 0x2FFF, 2), (3, 0x155, 257)):
            data = rng.randbytes(count)
            self.assertEqual(e.order(PUT, put_bytes(page, offset, data)), (0, b""))
            want[page][offset:offset + count] = data
        self.unchanged(e, want)
        self.windows(e)

    def test_wrong_orders(self) -> None:
        e = self.last = self.agent(SD1)
        before = {page: e.page(page) for page in range(256)}
        bad = [(PUT, b""), (PUT, b"\0\0\0"), (PUT, put_bytes(0, 0x4000, b"x")), (PUT, put_bytes(0, 0x3FFF, b"xy")),
               (PUT, put_bytes(0, 0xFFFF, b"x")), (PUT, put_bytes(0, 0xFFFF, b"xy")), (PUT, put_bytes(0, 0x3C05, b"x" * 1020)),
               (FETCH, b""), (FETCH, fetch(SD1, 1, 0, 512, 0, 0)[:-1]), (FETCH, fetch(SD1, 1, 0, 512, 0, 0) + b"\0"),
               (FETCH, fetch(SD1, 1, 512, 1, 0, 0)), (FETCH, fetch(SD1, 1, 0, 0, 0, 0)), (FETCH, fetch(SD1, 1, 0, 16385, 0, 0)),
               (FETCH, fetch(SD1, 1, 0, 0xFFFF, 0, 0)), (FETCH, fetch(SD1, 1, 0, 512, 0, 0x4000)), (FETCH, fetch(SD1, 1, 0xFFFF, 512, 0, 0)),
               (CALL, b""), (CALL, call(0xF7, 0xF4, 0, 0)[:-1]), (CALL, call(0xF7, 0xF4, 0, 0) + b"\0"),
               (START, b""), (START, struct.pack("<BH", 0xF7, 0)), (START, struct.pack("<BHBB", 0xF7, 0, 0, 0)),
               (START, struct.pack("<BHB", 0xF7, 0x4000, 0)), (START, struct.pack("<BHB", 0xF7, 0, 2))]
        for page in OWN_PAGES:                                  # своё агент не отдаёт
            bad += [(PUT, put_bytes(page, 0, b"x")), (FETCH, fetch(SD1, 1, 0, 512, page, 0)), (CALL, call(page, 0xF4, 0, 0)),
                    (CALL, call(0xF7, page, 0, 0)), (CALL, call(0xF7, 0xF4, page, 0)), (START, struct.pack("<BHB", page, 0, 0))]
        for code, data in bad:
            with self.subTest(code=hex(code), data=data[:14].hex(" ")):
                self.assertEqual(e.order(code, data), (0xD5, b""))
        self.assertEqual(e.disk[SD1].reads, [])
        self.unchanged(e, before)
        self.windows(e)
        self.assertEqual(e.read(SD1, 3, 1)[0], 0)

    def test_sectors_into_memory(self) -> None:
        """Любые начало, длина и место, и через границу страниц — против простого образца."""
        rng = random.Random(2)
        for device in (SD1, NEMO_S, SMUC_M):
            with self.subTest(boot.NAMES[device]):
                e = self.last = self.agent(device)
                want = {page: bytearray(e.page(page)) for page in range(256)}
                cases = [(0, 16384, 0x10, 0), (0, 16384, 0x20, 1), (511, 16384, 0x30, 0x3FFF), (0, 512, 0x40, 0x3E00), (0, 512, 0x41, 0x3E01),
                         (0, 1, 0, 0), (511, 1, 0xFF, 0x3FFF), (511, 2, 0x43, 0x3FFF), (17, 495, 5, 0x2000), (0, 16384, 0xE6, 0x200),
                         (16, 1024, 0x44, 0x3C00), (0, 1024, 0x45, 0x3C00), (0, 1025, 0x47, 0x3C00)]
                cases += [(rng.choice((0, rng.randrange(512))), rng.randint(1, 3000), rng.randint(0x50, 0xBE), rng.randrange(0x4000)) for _ in range(12)]
                for skip, count, page, offset in cases:
                    lba = rng.randint(0, 1 << 26)
                    del e.disk[device].reads[:]
                    self.assertEqual(e.order(FETCH, fetch(device, lba, skip, count, page, offset)), (0, b""), (skip, count, page, offset))
                    sectors = range(lba, lba + (skip + count + 511) // 512)
                    self.assertEqual(e.disk[device].reads, list(sectors))
                    data = b"".join(e.disk[device].read(s) for s in sectors)[skip:skip + count]
                    first = data[:0x4000 - offset]
                    want[page][offset:offset + len(first)] = first
                    want[(page + 1) & 255][:count - len(first)] = data[len(first):]
                self.unchanged(e, want)
                self.windows(e)

    def test_sectors_do_not_go_where_the_agent_lives(self) -> None:
        """Чтение, дошедшее до страниц агента или за последнюю, останавливается."""
        e = self.last = self.agent(SD1)
        for page in (1, 0xE7, 0xFF):
            before = {p: e.page(p) for p in range(256)}
            self.assertEqual(e.order(FETCH, fetch(SD1, 100, 0, 1024, page, 0x3E00)), (0xD5, b""))
            self.unchanged(e, before, page)
            self.assertEqual(e.page(page)[0x3E00:], e.disk[SD1].read(100))
            self.assertEqual(e.order(FETCH, fetch(SD1, 100, 3, 1024, page, 0x3F00)), (0xD5, b""))
            self.unchanged(e, before, page)
        self.windows(e)
        self.assertEqual(e.read(SD1, 3, 1)[0], 0)

    def test_disk_errors(self) -> None:
        e = self.last = self.agent(SD1)
        self.assertEqual(e.order(FETCH, fetch(NEMO_M, 0, 0, 512, 0x10, 0)), (0xD1, b""))
        self.assertEqual(e.order(FETCH, fetch(RS232, 0, 0, 512, 0x10, 0)), (0xD1, b""))
        e.disk[SD1].fail[1002] = 1                                  # один раз не прочитался — карта включается заново
        result, data = e.order(FETCH, fetch(SD1, 1000, 0, 2048, 0x10, 0), 20)
        self.assertIn(result, (0xE1, 0xE2))
        self.assertEqual(data, b"")
        self.assertNotEqual(self.cell(e, "DevState"), 0)            # следующее обращение включит карту заново
        self.assertEqual(e.order(FETCH, fetch(SD1, 1000, 0, 2048, 0x10, 0), 20), (0, b""))
        self.assertEqual(self.cell(e, "DevState"), 0)
        self.assertEqual(e.page(0x10)[:2048], b"".join(e.disk[SD1].read(1000 + i) for i in range(4)))
        e.disk[SD1].fail[1001] = 1
        self.assertIn(e.order(FETCH, fetch(SD1, 1000, 100, 1000, 0x10, 0), 20)[0], (0xE1, 0xE2))
        self.assertEqual(e.order(FETCH, fetch(SD1, 1000, 100, 1000, 0x10, 0), 20), (0, b""))
        self.windows(e)

    def test_repeated_order_is_done_once(self) -> None:
        e = self.last = self.agent(SD1)
        self.assertEqual(e.order(PUT, put_bytes(0x10, 0, b"one"), seq=9), (0, b""))
        self.assertEqual(e.order(PUT, put_bytes(0x10, 0, b"two"), seq=9), (0, b""))
        self.assertEqual(e.page(0x10)[:3], b"one")
        self.assertEqual(e.order(FETCH, fetch(SD1, 5, 0, 512, 0x10, 0), seq=10), (0, b""))
        reads = len(e.disk[SD1].reads)
        self.assertEqual(e.order(FETCH, fetch(SD1, 5, 0, 512, 0x10, 0), seq=10), (0, b""))
        self.assertEqual(len(e.disk[SD1].reads), reads)

    def test_call(self) -> None:
        """Подпрограмма получает окна и регистры, портит всё, что может, — а агент цел."""
        e = self.last = self.agent(SD1)
        code = bytes.fromhex("22 00 40  ED 53 02 40  DD 22 04 40"          # ld (#4000),hl; ld (#4002),de; ld (#4004),ix
                             "3A 00 C0  32 06 40"                           # ld a,(#C000); ld (#4006),a
                             "D9 21 34 12 D9 FD 21 78 56 DD 21 00 00"       # exx; ld hl,#1234; exx; ld iy,#5678; ld ix,0
                             "3E 77 32 01 C0  FB 76 C9")                    # ld a,#77; ld (#C001),a; ei; halt; ret
        self.assertEqual(e.order(PUT, put_bytes(0xF7, 0xD00, code)), (0, b""))
        self.assertEqual(e.order(PUT, put_bytes(0x33, 0, b"Z")), (0, b""))
        self.assertEqual(e.order(TEXT, b"\0\7"), (0, b""))
        e.watch_ints = False                                        # на время вызова прерывания запрещены нарочно
        self.assertEqual(e.order(CALL, call(0xF7, 0xF4, 0x33, 0xD00, 0x1122, 0x3344, 0x5566)), (0, b""))
        e.watch_ints = True
        self.assertEqual(e.page(0xF4)[:7], struct.pack("<3H", 0x1122, 0x3344, 0x5566) + b"Z")
        self.assertEqual(e.page(0x33)[:2], b"Z\x77")
        self.windows(e)
        self.assertEqual(e.read(SD1, 3, 2)[0], 0)
        self.assertEqual(e.outs[VCONFIG][-1], VID_TEXT)

    def test_unpackers(self) -> None:
        """Настоящие распаковщики WC и блоки, упакованные настоящим spgbld."""
        shared = HERE.parent / "z80" / "shared" / "wc"
        e = self.last = self.agent()
        for name, at in (("MLZ50F.CDB", 0xD00), ("DEHR1M.CDB", 0xE00)):
            self.assertEqual(e.order(PUT, put_bytes(0xF7, at, (shared / name).read_bytes())), (0, b""))
        blocks = [spg_file.Block(0xC000, 0x10, spg_file.code_like(1, 16384)), spg_file.Block(0xE000, 0x11, spg_file.code_like(2, 4096)),
                  spg_file.Block(0xFA00, 0xDF, spg_file.code_like(3, 1536))]
        for pack in (spg_file.MEGALZ, spg_file.HRUST):
            for block, (offset, page, kind, data) in zip(blocks, spg_file.blocks_of(spg_file.build(blocks, pack)), strict=True):
                with self.subTest(pack=pack, page=hex(page)):
                    self.assertEqual((offset, page, kind), (block.address - 0xC000, block.page, pack))
                    before = e.page(page)
                    for at in range(0, len(data), 1020):
                        self.assertEqual(e.order(PUT, put_bytes(0xF4, at, data[at:at + 1020])), (0, b""))
                    e.watch_ints = False
                    order = call(0xF7, 0xF4, page, 0xD00, 0x4000, block.address) if pack == spg_file.MEGALZ else call(0xF7, 0xF4, page, 0xE00, 0, block.address, 0x4000)
                    self.assertEqual(e.order(CALL, order), (0, b""))
                    e.watch_ints = True
                    self.assertEqual(e.page(page)[:offset], before[:offset])
                    self.assertEqual(e.page(page)[offset:offset + len(block.data)], block.data)
                    self.windows(e)
                    e.order(PUT, put_bytes(page, 0, before[:1020]))

    def test_start(self) -> None:
        for flags in (0, 1):
            with self.subTest(flags=flags):
                e = self.last = self.disks(SD1)
                variables = random.Random(3).randbytes(1024)
                e.start_agent(self.code)
                e.ram[0x12 * PAGE:0x12 * PAGE + 1036] = variables + b"TS-BIOS vars"    # копия, которую оставил загрузчик ОС
                e.until(lambda: e.app.alives)
                e.order(FETCH, fetch(SD1, 0, 0, 16384, 0x12, 0))                        # программа заняла и страницу загрузчика
                e.order(PUT, put_bytes(0x73, 0x123, b"\x18\xFE"))                       # jr $
                e.order(PUT, put_bytes(5, 0x2000, b"program"))
                e.order(SCREEN, b"\1")
                e.order(TEXT, b"\0\7" + b"\2\x23")
                e.order(SND_OPEN, struct.pack("<BH", 1, 40))
                e.order(SND_PUT, (rec_ay((8, 15)) + rec_wait(1)) * 150)
                e.order(SND_CTL, bytes([PLAY]))
                e.pass_time(0.1)
                screen = e.page(5)
                e.watch_ints = False
                self.assertEqual(e.order(START, struct.pack("<BHB", 0x73, 0x123, flags)), (0, b""))
                e.go([0x123], 10_000_000)
                m = e.machine
                self.assertEqual((e.map[:3], e.memconfig), ([0x73, 5, 2], 0x0E))
                self.assertEqual((m.iff1, m.i, m._Z80State__int_mode[0], m.iy, m.alt_hl), (0, 0x3F, 1, 0x5C3A, 0x2758))
                self.assertEqual((e.outs[VCONFIG][-1], e.outs[VPAGE][-1], e.outs[GYOFFS][-1], e.outs[GYOFFS + 256][-1]), (0x30, 5, 0, 0))
                self.assertEqual((e.hsint, e.vsint, e.border[-1] & 7), (0, 0, 0))
                self.assertEqual({port: value for _, port, value in e.sound[-14:]}, {AY_REG: 10, AY_DATA: 0})
                want = screen[:0x1C00] + variables + screen[0x2000:] if flags else screen
                self.assertEqual(e.page(5), want)

    def test_start_without_the_copy_of_the_loader(self) -> None:
        """OS.SPG запустил не загрузчик ОС: возвращать нечего — и страница 5 не портится."""
        e = self.last = self.agent()
        e.order(PUT, put_bytes(0x73, 0, b"\x18\xFE"))
        screen = e.page(5)
        e.watch_ints = False
        self.assertEqual(e.order(START, struct.pack("<BHB", 0x73, 0, 1)), (0, b""))
        e.go([0], 10_000_000)
        self.assertEqual(e.page(5), screen)


def rec_ay(*pairs: tuple[int, int]) -> bytes:
    return bytes([1, len(pairs)]) + b"".join(bytes(p) for p in pairs)


def rec_wait(ticks: int) -> bytes:
    return bytes([0, ticks])


def rec_midi(*data: int) -> bytes:
    """Байты синтезатору MIDI; YM1 перед ними выбирает своя запись."""
    return bytes([3, 0xFD, 0xFF, 0xFE, 8, len(data), *data])


def status(answer: bytes) -> tuple[int, int, int, int]:
    """(состояние, пропуски, сыграно тиков, свободно)."""
    return struct.unpack("<BHIH", answer)


class Player:
    """Образец: что и в каком тике должно уйти в порты. Поток — те же записи, что получает агент."""

    PAIRS = {1: (AY_REG, AY_DATA), 2: (AY_REG, AY_DATA), 4: (SAA_REG, SAA_DATA), 5: (0xC4, 0xC5), 6: (0xC6, 0xC7),
             7: (0x7E, 0x7F)}

    def __init__(self, stream: bytes) -> None:
        self.outs: list[tuple[int, int, int]] = []      # (тик, порт, значение)
        self.ticks = at = 0
        while at < len(stream):
            kind, n = stream[at], stream[at + 1] if stream[at] != 0xFF else 0
            if kind == 0xFF:
                break
            if kind == 0:
                self.ticks += n
                at += 2
            elif kind == 3:
                port = stream[at + 1] | stream[at + 2] << 8
                self.outs.append((self.ticks, port if port & 0xFF == 0xFD else port & 0xFF, stream[at + 3]))
                at += 4
            else:
                for i in range(n):
                    for port, value in zip(self.PAIRS[kind], stream[at + 2 + 2 * i:at + 4 + 2 * i]):
                        self.outs.append((self.ticks, port, value))
                at += 2 + 2 * n


class MusicBase(OsTest):
    """Общая часть проверок музыки."""

    def music(self, step: int = 320, mask: int = 0b1111, cards: bool = True, disks: tuple = (SD1,)) -> EvoOs:
        e = self.last = self.agent(*disks)
        if cards:
            e.fm = e.opl = 0
        result, answer = e.order(SND_OPEN, struct.pack("<BH", mask, step))
        self.assertEqual((result, answer), (0, b""))
        self.check_state(e, PAUSED, 0, 0, 16383)
        e.sound.clear()
        return e

    def check_state(self, e: EvoOs, state: int, missed: int | None = None, ticks: int | None = None,
                    free: int | None = None) -> tuple:
        result, answer = e.order(SND_CTL, bytes([ASK]))
        self.assertEqual(result, 0)
        got = status(answer)
        for name, want, have in zip(("состояние", "пропуски", "тики", "свободно"), (state, missed, ticks, free), got):
            if want is not None:
                self.assertEqual(have, want, name)
        return got

    def put(self, e: EvoOs, data: bytes) -> tuple:
        result, answer = e.order(SND_PUT, data)
        self.assertEqual(result, 0)
        return status(answer)

    def ctl(self, e: EvoOs, action: int) -> tuple:
        result, answer = e.order(SND_CTL, bytes([action]))
        self.assertEqual(result, 0)
        return status(answer)


class MusicTest(MusicBase):
    def test_absent_cards_do_not_hang(self) -> None:
        """TurboSound FM и MoonSound нет — их порты читаются как «занято»: музыка идёт дальше."""
        e = self.music(320, cards=False)
        records = [bytes([2, 3, 1, 2, 3, 4, 5, 6]), bytes([5, 2, 1, 2, 3, 4]), bytes([7, 1, 9, 9]), rec_wait(1)] * 40
        self.put(e, b"".join(records))
        self.put(e, b"\xFF")
        self.ctl(e, PLAY)
        e.until(lambda: self.cell(e, "SndState") == FINISHED, 3)
        self.check_state(e, FINISHED, 0, 40)

    def test_buffer_is_full(self) -> None:
        e = self.music(320)
        chunk = (rec_ay((0, 1)) + rec_wait(1)) * 170                # 1020 байтов
        for i in range(16):
            self.assertEqual(self.put(e, chunk)[3], 16383 - 1020 * (i + 1))
        result, answer = e.order(SND_PUT, chunk)
        self.assertEqual((result, status(answer)), (0xD7, (PAUSED, 0, 0, 63)))
        self.assertEqual(self.put(e, rec_wait(1) * 31)[3], 1)
        self.assertEqual(e.order(SND_PUT, rec_wait(1))[0], 0xD7)
        self.assertEqual(self.put(e, b"\xFF")[3], 0)
        self.ctl(e, PLAY)
        e.until(lambda: self.cell(e, "SndState") == FINISHED, 70)
        self.check_state(e, FINISHED, 0, 170 * 16 + 31, 16383)

    def test_repeated_piece_is_taken_once(self) -> None:
        e = self.music(320)
        first = e.order(SND_PUT, rec_ay((1, 2)) + rec_wait(1), seq=200)
        self.assertEqual(e.order(SND_PUT, rec_ay((1, 2)) + rec_wait(1), seq=200), first)
        self.assertEqual(self.check_state(e, PAUSED)[3], 16383 - 6)

    def test_underrun_is_counted(self) -> None:
        e = self.music(320)
        self.put(e, rec_ay((8, 1)) + rec_wait(3))
        self.ctl(e, PLAY)
        e.pass_time(0.5)
        state, missed, ticks, free = self.check_state(e, PLAYING, None, 3, 16383)
        self.assertAlmostEqual(missed, 0.5 * SECOND / FRAME - 3, delta=2)
        self.put(e, rec_ay((8, 2)) + rec_wait(255) + b"\xFF")
        e.until(lambda: len(e.sound) == 4, 0.1)
        self.check_state(e, PLAYING)

    def test_forget_what_is_not_played(self) -> None:
        """Несыгранное забыто сразу, начатое ожидание тоже; звук не трогают. Новое играет с ближайшего тика."""
        for state in (PLAYING, PAUSED):
            with self.subTest(state=state):
                e = self.music(160)
                self.put(e, (rec_ay((8, 9)) + rec_wait(5)) * 150)
                self.ctl(e, PLAY)
                e.until(lambda: len(e.sound) >= 22)
                if state == PAUSED:
                    self.ctl(e, PAUSE)
                count = len(e.sound)
                now, missed, ticks, free = self.ctl(e, FORGET)
                self.assertEqual((now, missed, free), (state, 0, 16383))
                self.assertLessEqual(ticks - 50, 5)
                e.pass_time(0.2)
                self.assertEqual(len(e.sound), count)
                self.assertEqual(self.check_state(e, state)[2], ticks)
                self.put(e, rec_ay((0, 77)) + rec_wait(7) + b"\xFF")
                self.ctl(e, PLAY)
                e.until(lambda: len(e.sound) == count + 2, 0.02)
                e.until(lambda: self.cell(e, "SndState") == FINISHED, 0.2)
                self.assertEqual(self.check_state(e, FINISHED)[2], ticks + 7)

    def test_pause_and_go_on(self) -> None:
        e = self.music(160, mask=0b11111)
        self.put(e, (rec_ay((0, 9)) + rec_wait(1)) * 100 + b"\xFF")
        self.ctl(e, PLAY)
        e.until(lambda: len(e.sound) >= 60)
        state, _, ticks, _ = self.ctl(e, PAUSE)
        self.assertEqual(state, PAUSED)
        played = sum(1 for _, p, v in e.sound if (p, v) == (AY_DATA, 9))
        self.assertEqual(ticks, played)
        tail = [(p, v) for _, p, v in e.sound][2 * played:]
        self.silence(tail, 0b1111)
        count = len(e.sound)
        e.pass_time(0.5)
        self.assertEqual(len(e.sound), count, "на паузе — тишина")
        self.ctl(e, PAUSE)
        self.assertEqual(len(e.sound), count)
        self.ctl(e, PLAY)
        e.until(lambda: self.cell(e, "SndState") == FINISHED)
        self.check_state(e, FINISHED, 0, 100)
        self.assertEqual(sum(1 for _, p, v in e.sound if (p, v) == (AY_DATA, 9)), 100)
        self.assertEqual(self.ctl(e, PLAY)[0], FINISHED)
        self.assertEqual(self.ctl(e, STOP)[0], CLOSED)

    def silence(self, outs: list[tuple[int, int]], mask: int, whole: list = ()) -> None:
        """Записи в порты outs заглушили карты mask — и только их. whole — они же вместе со временем."""
        chip, reg = None, {}
        done: dict[object, set] = {}
        for port, value in outs:
            if port == AY_REG and value >= 0xF0:
                chip = value
            elif port in (AY_REG, SAA_REG, 0xC4, 0xC6, 0x7E):       # номер регистра
                reg[port] = value
            elif port == 0xBB:
                done["gs"] = {value}
            else:
                name = {AY_DATA: chip, SAA_DATA: "saa", 0xC5: "opl0", 0xC7: "opl1", 0x7F: "wave"}[port]
                number = reg[{AY_DATA: AY_REG, SAA_DATA: SAA_REG, 0xC5: 0xC4, 0xC7: 0xC6, 0x7F: 0x7E}[port]]
                done.setdefault(name, set()).add((number, value))
        volume = {(8, 0), (9, 0), (10, 0)}
        notes = {(r, 0) for r in range(0xB0, 0xB9)}
        want: dict[object, set] = {}
        if mask & 1:
            want |= {0xFE: volume, 0xFF: volume}
        if mask & 2:
            want |= {chip: volume | {(0x28, n) for n in range(3)} for chip in (0xF8, 0xF9)}
        if mask & 4:
            want["saa"] = {(r, 0) for r in range(6)} | {(0x1C, 0)}
        if mask & 8:
            want |= {"opl0": notes | {(0xBD, 0)}, "opl1": notes, "wave": {(r, 0x40) for r in range(0x68, 0x80)}}
        if mask & 16:
            want["gs"] = {0xF3}
        if mask & 32:
            self.assertEqual([value for _, value in midi_bytes(whole)], [v for c in range(16) for v in (0xB0 | c, 120, 0)])
            done[0xFE] -= {pair for pair in done[0xFE] if pair[0] == 14}
            done = {key: value for key, value in done.items() if value}
        self.assertEqual(done, want)
        if mask & 0x27:
            self.assertEqual(chip, 0xFF, "TurboSound остался не на первой микросхеме")

    def test_stop_silences_the_cards_in_use(self) -> None:
        for mask in (0, 1, 2, 4, 8, 16, 32, 0b10101, 0b11111, 0b111111):
            with self.subTest(mask=mask):
                e = self.music(160, mask=mask)
                self.put(e, rec_wait(200))
                self.ctl(e, PLAY)
                self.assertEqual(self.ctl(e, STOP)[0], CLOSED)
                self.silence([(p, v) for _, p, v in e.sound], mask, e.sound)
                if mask & 32:               # 48 байтов подряд — это 15 мс: одно прерывание за них может пропасть, но музыка уже стоит
                    self.assertLessEqual(len(e.lost), 1)
                    e.lost.clear()
                self.assertEqual(e.order(SND_PUT, rec_wait(1))[0], 0xD5)
                e.sound.clear()
                e.order(SND_OPEN, struct.pack("<BH", 1, 320))
                self.assertEqual(e.sound, [], "закрытое второй раз не глушится")

    def test_bad_record_stops_the_music(self) -> None:
        for bad in (b"\x09\1\1\1", b"\xFE", bytes([0, 0])):
            e = self.music(320)
            self.put(e, rec_ay((8, 3)) + rec_wait(1) + bad + rec_ay((8, 4)))
            self.ctl(e, PLAY)
            e.pass_time(0.2)
            self.check_state(e, BAD, 0, 1)
            self.assertEqual([(p, v) for _, p, v in e.sound], [(AY_REG, 8), (AY_DATA, 3)])
            self.assertEqual(e.order(SND_OPEN, struct.pack("<BH", 1, 320))[0], 0)
            self.check_state(e, PAUSED, 0, 0, 16383)


class MidiTest(MusicBase):
    """Синтезатор MIDI: байты уходят по одному проводу, и время каждого разряда отмеряют команды Z80."""

    def test_every_byte(self) -> None:
        """Все 256 байтов — по одному и пачками: дошли целыми, каждый разряд — вовремя."""
        e = self.music(320, mask=32)
        data = [*range(256), *(b for i in range(128) for b in (0xFF, i))]
        records = [rec_midi(*data[i:i + 7]) + rec_wait(1) for i in range(0, len(data), 7)] + [b"\xFF"]
        for i in range(0, len(records), 40):
            self.put(e, b"".join(records[i:i + 40]))
        self.ctl(e, PLAY)
        e.until(lambda: self.cell(e, "SndState") == FINISHED, 5)
        self.assertEqual([value for _, value in midi_bytes(e.sound)], data)
        self.assertEqual(e.lost, [], "байты съели прерывание")

    def test_full_stream(self) -> None:
        """Столько байтов, сколько даёт ESP самое большее, — 6 на тик в 40 строк, и рядом читают диск: ни один тик не
        пропал и не опоздал, а сам диск читается верно."""
        e = self.music(40, mask=33)
        rng = random.Random(3)
        ticks, data, records = 1000, [], []
        for i in range(ticks):
            six = [rng.randint(0, 255) for _ in range(6)]
            data += six
            records.append(rec_midi(*six) + rec_wait(1))
        records = [b"".join(records[i:i + 60]) for i in range(0, ticks, 60)] + [b"\xFF"]
        for one in records[:12]:
            self.put(e, one)
        self.ctl(e, PLAY)
        late = records[12:]
        while self.cell(e, "SndState") == PLAYING:
            if late:
                self.put(e, late.pop(0))
            result = e.read(SD1, 7, 15)
            self.assertEqual(result[0], 0)
        heard = midi_bytes(e.sound)
        self.assertEqual([value for _, value in heard], data)
        self.assertEqual(e.lost, [], "байты съели прерывание")
        starts = [at for at, _ in heard[::6]]
        late = [at - starts[0] - i * 40 * LINE for i, at in enumerate(starts)]
        self.assertLess(max(map(abs, late)), SECOND // 2000, "тик сдвинулся больше чем на полмиллисекунды")
        self.check_state(e, FINISHED, 0, ticks)

    def test_clock_comes_back(self) -> None:
        """После байта процессор снова идёт на 14 МГц."""
        e = self.music(320, mask=32)
        self.put(e, rec_midi(0x90, 60, 100) + rec_wait(1) + b"\xFF")
        self.assertEqual(e.scale, 1)
        self.ctl(e, PLAY)
        e.until(lambda: self.cell(e, "SndState") == FINISHED, 1)
        self.assertEqual([value for _, value in midi_bytes(e.sound)], [0x90, 60, 100])
        self.assertEqual(e.scale, 1)


class EdgeTest(MusicBase):
    def test_piece_ends_exactly_at_the_end_of_the_buffer(self) -> None:
        """Кусок лёг до последнего байта страницы: следующий начинается с её начала."""
        e = self.music(40)
        self.ctl(e, PLAY)
        rng = random.Random(7)

        def piece(pairs: int) -> bytes:                         # запись AY длиной 2 + 2 × pairs и конец тика
            return rec_ay(*((rng.randint(0, 10), rng.randint(0, 255)) for _ in range(pairs))) + rec_wait(1)

        stream = b""
        for _ in range(16):
            part = b"".join(piece(123) for _ in range(4))       # 4 × 250 байтов
            stream += part
            self.put(e, part)
        e.until(lambda: self.word(e, "SndRead") == 0xC000 + 16000)
        for part in (piece(123) + piece(65), piece(3) + b"\xFF"):
            stream += part
            self.put(e, part)
            if len(part) == 384:                                # 16000 + 384 = 16384: страница кончилась
                self.assertEqual(self.word(e, "SndWrite"), 0xC000)
                e.until(lambda: self.word(e, "SndRead") in (0xC000, 0))
        e.until(lambda: self.cell(e, "SndState") == FINISHED)
        self.assertEqual([(p, v) for _, p, v in e.sound], [(p, v) for _, p, v in Player(stream).outs])

    def test_longest_orders(self) -> None:
        """Приказы почти предельной и предельной длины: 1024 байта данных — номер, 1022 байта музыки и её конец."""
        e = self.music(20)
        self.ctl(e, PLAY)
        rng, stream = random.Random(6), b""
        for size in [1010, 1012, 1014, 1016, 1018, 1020, 1022] * 3 + [1023]:
            piece = b""
            while size - len(piece) >= 6:
                piece += rec_ay((rng.randint(0, 10), rng.randint(0, 255))) + rec_wait(1)
            piece += rec_wait(1) * ((size - len(piece)) // 2)
            if size % 2:
                piece += b"\xFF"
            self.assertEqual(len(piece), size)
            stream += piece
            e.until(lambda: self.check_state(e, PLAYING)[3] >= size)
            self.put(e, piece)
        e.until(lambda: self.cell(e, "SndState") == FINISHED)
        model = Player(stream)
        self.assertEqual([(p, v) for _, p, v in e.sound], [(p, v) for _, p, v in model.outs])


class TickTest(MusicBase):
    def test_ticks_are_even(self) -> None:
        """Каждый тик — запись громкости: промежутки одинаковые, при любом шаге, и под потоком чтения дисков."""
        for step in (320, 160, 80, 64, 40, 20):
            for busy in (False, True):
                with self.subTest(step=step, busy=busy):
                    e = self.music(step)
                    count = 640 * 25 // step
                    stream = b"".join(rec_ay((8, i & 15)) + rec_wait(1) for i in range(count))
                    for at in range(0, len(stream), 1020):
                        self.put(e, stream[at:at + 1020])
                    self.ctl(e, PLAY)
                    if busy:
                        while self.cell(e, "SndState") == PLAYING and len(e.sound) < 2 * count:
                            e.read(SD1, 7, 15)
                    else:
                        e.until(lambda: len(e.sound) >= 2 * count, 10)
                    times = [at for at, port, _ in e.sound if port == AY_REG][:count]
                    gaps = [b - a for a, b in zip(times, times[1:])]
                    self.assertLess(max(abs(g - step * LINE) for g in gaps), 3 * 140, "дрожание больше 30 мкс")
                    self.assertEqual([v for _, p, v in e.sound if p == AY_DATA][:count], [i & 15 for i in range(count)])

    def test_long_ticks_catch_up(self) -> None:
        """Тики длиннее шага: опоздавшие играются подряд, ни один не пропал, и счёт времени не уехал."""
        rng = random.Random(7)
        e = self.music(40)
        records = []
        for i in range(60):
            if i % 10 == 0:
                records += [bytes([2, 90]) + bytes(v for _ in range(90) for v in (rng.randint(0, 0xEF), i)) for _ in range(2)]
            records += [bytes([2, 1, 8, i & 15]), rec_wait(1)]
        for i in range(0, len(records), 8):
            self.put(e, b"".join(records[i:i + 8]))
        self.put(e, b"\xFF")
        self.ctl(e, PLAY)
        e.until(lambda: self.cell(e, "SndState") == FINISHED, 5)
        model = Player(b"".join(records))
        self.assertEqual([(p, v) for _, p, v in e.sound], [(p, v) for _, p, v in model.outs])
        spent = (e.sound[-1][0] - e.sound[0][0]) / (40 * LINE)
        self.assertAlmostEqual(spent, 59, delta=1.5)
        self.check_state(e, FINISHED, 0, 60)

    def test_longest_wait_and_counter(self) -> None:
        e = self.music(20)
        self.put(e, rec_ay((8, 4)) + rec_wait(255) * 2 + rec_ay((8, 5)) + b"\xFF")
        self.ctl(e, PLAY)
        at = e.now
        e.until(lambda: len(e.sound) == 4, 2)
        self.assertLess(e.sound[0][0] - at, FRAME, "первый тик — в пределах кадра")
        self.assertAlmostEqual((e.sound[2][0] - e.sound[0][0]) / (20 * LINE), 510, delta=0.05)
        self.check_state(e, FINISHED, 0, 510)


class StreamTest(MusicBase):
    def random_stream(self, rng: random.Random, ticks: int, heavy: bool = False) -> list[bytes]:
        """Музыка из случайных записей: список целых записей. В одном тике — или простые записи AY, или с ожиданием
        YM2203: вперемешку их слать нельзя (evo/PROTOCOL.md)."""
        out, passed = [], 0
        while passed < ticks:
            skip = rng.choice((1, 2))
            for _ in range(rng.randint(0, 8 if heavy else 3)):
                kind = rng.choice([k for k in range(1, 8) if k != skip])
                if kind == 3:
                    port, value = rng.choice(((AY_REG, 0xFF), (AY_REG, 0xFE), (AY_REG, 0xF8), (AY_REG, 0xF9), (0x33, 0x55)))
                    out.append(struct.pack("<BHB", 3, port, value))
                    continue
                count = rng.randint(1, 60 if heavy else 25)
                last = 13 if kind == 1 else 0xEF
                out.append(bytes([kind, count]) + b"".join(bytes([rng.randint(0, last), rng.randint(0, 255)])
                                                           for _ in range(count)))
            wait = rng.choice((1, 1, 1, 2, 3, 7))
            out.append(rec_wait(wait))
            passed += wait
        return out

    def play_all(self, e: EvoOs, records: list[bytes], rng: random.Random, reads: bool) -> None:
        """Как это делает прошивка: досылать записи, пока влезают, и между делом читать диск."""
        queue, started = list(records), False
        while queue or self.cell(e, "SndState") == PLAYING:
            chunk = b""
            while queue and len(chunk) + len(queue[0]) <= 1000:
                chunk += queue.pop(0)
            if chunk:
                while True:
                    result, answer = e.order(SND_PUT, chunk)
                    if result == 0:
                        break
                    self.assertEqual(result, 0xD7)
                    self.assertLess(status(answer)[3], len(chunk))
                    if not started:
                        self.ctl(e, PLAY)
                        started = True
                    e.pass_time(0.05)
            elif not started:
                self.ctl(e, PLAY)
                started = True
            if reads:
                e.read(SD1, rng.randint(0, 1000), rng.randint(1, 15))
            else:
                e.pass_time(0.01)

    def follow(self, seed: int, step: int) -> None:
        """Случайная музыка на всех картах; буфер по нескольку раз проходит по кругу. Сверка с образцом."""
        rng = random.Random(seed)
        e = self.music(step)
        records = self.random_stream(rng, 1500) + [b"\xFF"]
        stream = b"".join(records)
        self.assertGreater(len(stream), 20000)
        self.play_all(e, records, rng, reads=True)
        model = Player(stream)
        self.assertEqual([(p, v) for _, p, v in e.sound], [(p, v) for _, p, v in model.outs])
        self.check_state(e, FINISHED, 0, model.ticks)
        first = model.outs[0][0]
        times = [(at - e.sound[0][0]) / (step * LINE) for at, _, _ in e.sound]
        late = [t - (want[0] - first) for t, want in zip(times, model.outs)]
        self.assertGreater(min(late), -0.02)
        self.assertLess(max(late) * step * LINE / SECOND, 0.012, "записи опоздали больше чем на 12 мс")

    def test_records_every_frame(self) -> None:
        self.follow(1, 320)

    def test_records_twice_a_frame(self) -> None:
        self.follow(2, 160)

    def test_records_five_times_a_frame(self) -> None:
        self.follow(3, 64)

    def test_music_does_not_disturb_disks_and_memory(self) -> None:
        """Чтение, запись и музыка сразу: сектора целы, чужие страницы памяти не тронуты."""
        rng = random.Random(9)
        e = self.music(20, disks=(SD1, NEMO_M, SMUC_S))
        before = {page: e.page(page) for page in range(256)}
        stream = b"".join(rec_ay((rng.randint(0, 13), rng.randint(0, 255))) + rec_wait(1) for _ in range(2500))
        for at in range(0, len(stream), 1020):
            self.put(e, stream[at:at + 1020])
        self.ctl(e, PLAY)
        for i in range(60):
            device = (SD1, NEMO_M, SMUC_S)[i % 3]
            data = rng.randbytes(512 * rng.randint(1, 15))
            lba = rng.randint(0, 1 << 20)
            self.assertEqual(e.write(device, lba, data), 0)
            self.assertEqual(e.read(device, lba, len(data) // 512), (0, data))
            self.assertEqual(self.cell(e, "SndState"), PLAYING)
        for page in range(256):
            if page not in (2, 0xEC, 0xED):
                self.assertEqual(e.page(page), before[page], f"страница #{page:02X}")


class ChainTest(OsTest):
    """Вся цепочка на каждом загрузочном устройстве."""

    @classmethod
    def setUpClass(cls) -> None:
        super().setUpClass()
        if not boot.WC_BOOT.is_file():
            raise unittest.SkipTest(f"нет Wild Commander: {boot.WC_BOOT}")
        cls.wc = boot.WC_BOOT.read_bytes()

    commander = boot.CommanderTest.commander

    def state(self, e: EvoOs) -> dict:
        e.outs.setdefault(0x24AF, [0])                          # после сброса — 0: TS-BIOS его не пишет
        return boot.CommanderTest.state(self, e)

    def power_on(self, device: int, *nvram) -> tuple[EvoOs, Fat32, list[int]]:
        """Включение: диск с загрузчиком, OS.SPG и WC → агент здоровается с ESP."""
        fat = self.volume()
        wc = self.commander(fat, self.wc)
        lbas = self.install(fat, self.spg_file)
        e = self.last = self.evo(fat.blocks, device)
        e.nvram[:] = nvram_for(device, *nvram)
        e.go([0x8000], 200_000_000)
        e.bios_left = e.page(5)[0x1C00:0x1FF0]                  # системные переменные — от TS-BIOS, до загрузчика
        # Адрес метки Connect есть и внутри самого загрузчика: сначала дождёмся, пока на его место встанет код агента.
        e.until(lambda: bytes(e.memory[0x8000:0x8000 + 16]) == self.code[:16], 60)
        e.go([self.os["Connect"]], 200_000_000)
        self.assertEqual(fat.blocks.reads[-len(lbas):], lbas)
        e.watch_ints = True
        e.until(lambda: e.app.alives, 10)
        self.assertEqual(e.app.hellos[0][1], bytes([1, 0, VERSION, device, 1]))
        return e, fat, wc

    @staticmethod
    def runs(lbas: list[int]) -> bytes:
        """Список секторов → куски [первый LE32][сколько LE16]."""
        pieces: list[list[int]] = []
        for lba in lbas:
            if pieces and pieces[-1][0] + pieces[-1][1] == lba:
                pieces[-1][1] += 1
            else:
                pieces.append([lba, 1])
        return bytes([len(pieces)]) + b"".join(struct.pack("<IH", *p) for p in pieces)

    def from_bios(self, device: int, *nvram):
        """Тот же WC, запущенный прямо из TS-BIOS, — образец."""
        fat = Fat32(Blocks(1 << 27))
        mbr(fat.blocks, [(0x0C, 2048)])
        fat.put(list(range(10, 19)), self.wc)
        fat.directory([2], [record("BOOT    $C ", 10, len(self.wc))])
        e = self.evo(fat.blocks, device)
        e.nvram[:] = nvram_for(device, *nvram)
        e.go([0x6011], 100_000_000)
        return e

    def test_from_power_on_to_commander(self) -> None:
        for number, device in enumerate(DISKS):
            nvram = ((2, 1, 0), (0, 0, 1), (1, 1, 2))[number % 3]
            with self.subTest(boot.NAMES[device], nvram=nvram):
                e, fat, wc = self.power_on(device, *nvram)
                sector = fat.blocks.data[2048]
                self.assertEqual(e.read(device, 2048, 1), (0, sector))
                self.assertEqual(e.write(device, 0x700000, sector * 3), 0)
                self.assertEqual(e.order(SYNC, bytes([device])), (0, b""))
                # музыка и экран VDAC4 — чтобы было что убирать
                e.order(SCREEN, b"\1")
                e.order(SND_OPEN, struct.pack("<BH", 1, 40))
                e.order(SND_PUT, (rec_ay((8, 15)) + rec_wait(1)) * 150)
                e.order(SND_CTL, bytes([PLAY]))
                e.pass_time(0.1)
                outs = {port: list(values) for port, values in e.outs.items()}
                if number % 2:                                  # и текстовый экран, сдвинутый: его тоже надо убрать
                    self.assertEqual(e.order(TEXT, b"\0\7" + put(40, 0, 7, b"console") + b"\2\x23"), (0, b""))
                    outs.update({port: [0] for port in (0x02AF, 0x03AF, 0x04AF, 0x05AF)})
                e.watch_ints = False                            # дальше прерывания запрещены нарочно
                self.assertEqual(e.order(RUN_WC, bytes([device]) + self.runs(wc), 20), (0, b""))
                e.go([0x6011], 100_000_000)
                sample = self.from_bios(device, *nvram)
                self.assertEqual(self.state(e), self.state(sample))
                self.assertFalse(e.machine.iff1)
                for name in ("hsint", "vsint", "intmask"):
                    self.assertEqual(getattr(e, name), getattr(sample, name), name)
                self.assertEqual((e.outs[VCONFIG][-1], e.outs.get(VPAGE, [5])[-1]), (0, 5))
                for port in (0x15AF, 0x02AF, 0x03AF, 0x04AF, 0x05AF, 0x07AF, 0x0FAF):       # палитра, сдвиги экрана
                    self.assertEqual(e.outs.get(port, [None])[-1], outs.get(port, [None])[-1])
                e.sync(), sample.sync()
                start, length = struct.unpack_from("<HH", self.wc, 9)
                for machine in (e, sample):
                    logical = b"".join(machine.page(p) for p in (5, 2, 0))
                    self.assertEqual(logical[start - 0x4000:start - 0x4000 + length], self.wc[17:17 + length])
                self.assertTrue(any(e.bios_left))
                self.assertEqual(e.page(5)[0x1C00:0x1FF0], e.bios_left, "системные переменные")
                quiet = {}
                for _, port, value in e.sound[-14:]:
                    quiet[port] = value
                self.assertEqual(quiet, {AY_REG: 10, AY_DATA: 0})
                self.assertLess(max(e.sound)[0], e.now)

    def test_commander_in_the_most_pieces(self) -> None:
        """170 кусков — самый длинный приказ RUN_WC (1022 байта данных). 171 агент не берёт."""
        e, fat, wc = self.power_on(SD1)
        sectors = -(-len(self.wc) // 512)
        self.assertLess(sectors, 170)
        lbas = [0x600000 + 2 * i for i in range(170)]
        for i in range(sectors):
            fat.blocks.write(lbas[i], self.wc[i * 512:(i + 1) * 512].ljust(512, b"\0"))
        self.assertEqual(e.order(RUN_WC, bytes([SD1]) + self.runs(lbas)[:-6], 20), (0xD5, b""))
        self.assertEqual(e.read(SD1, 2048, 1), (0, fat.blocks.data[2048]))
        e.watch_ints = False
        self.assertEqual(e.order(RUN_WC, bytes([SD1]) + self.runs(lbas), 20), (0, b""))
        e.go([0x6011], 100_000_000)
        start, length = struct.unpack_from("<HH", self.wc, 9)
        logical = b"".join(e.page(p) for p in (5, 2, 0))
        self.assertEqual(logical[start - 0x4000:start - 0x4000 + length], self.wc[17:17 + length])

    def test_commander_that_cannot_be_read(self) -> None:
        """Сектор не читается, файл негоден: D8 — и агент работает дальше, с музыкой и дисками."""
        e, fat, wc = self.power_on(SD1)
        e.watch_ints = False                                    # пока читается WC, прерывания запрещены
        fat.blocks.fail[wc[5]] = 99
        self.assertEqual(e.order(RUN_WC, bytes([SD1]) + self.runs(wc), 60), (0xD8, b""))
        fat.blocks.fail.clear()
        self.assertEqual(e.read(SD1, 2048, 1, 20), (0, fat.blocks.data[2048]))
        self.assertEqual(e.order(RUN_WC, bytes([SD1]) + self.runs([2048]), 20), (0xD8, b""))
        self.assertEqual(e.order(RUN_WC, bytes([NEMO_M]) + self.runs(wc), 20), (0xD1, b""))
        e.pass_time(0.1)
        e.watch_ints = True
        self.assertEqual(e.order(SND_OPEN, struct.pack("<BH", 1, 160))[0], 0)
        self.assertEqual(e.order(SND_PUT, (rec_ay((8, 15)) + rec_wait(1)) * 50 + b"\xFF")[0], 0)
        self.assertEqual(e.order(SND_CTL, bytes([PLAY]))[0], 0)
        e.until(lambda: self.cell(e, "SndState") == FINISHED)
        e.until(lambda: len(e.app.alives) > 1)
        self.assertEqual(len(e.app.hellos), 1)
        e.watch_ints = False
        self.assertEqual(e.order(RUN_WC, bytes([SD1]) + self.runs(wc), 20), (0, b""))

    def test_spg_file(self) -> None:
        """Заголовок SPG — как в описании формата (shared/z80/spg_load.asm)."""
        f = self.spg_file
        self.assertEqual((f[0x20:0x2C], f[0x2C]), (b"SpectrumProg", 0x10))
        self.assertEqual(struct.unpack_from("<HHBB", f, 0x30), (0x8000, 0xC000, 0, 2))
        self.assertEqual(struct.unpack_from("<H", f, 0x38), (0x5B00,))
        blocks = -(-len(self.code) // 512)
        self.assertEqual(f[0x100:0x103], bytes([0x80, blocks - 1, 2]))
        self.assertEqual(f[1024:1024 + len(self.code)], self.code)
        self.assertEqual(len(f), 1024 + 512 * blocks)


if __name__ == "__main__":
    unittest.main()
