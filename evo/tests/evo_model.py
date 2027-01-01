"""ZX Evolution для проверок загрузчика ОС и агента ОС: процессор, память TS-Conf, NVRAM, карты SD, диски IDE.

Процессор — пакет z80 (Z80Machine). Всё вокруг него — модели на уровне портов: код TS-BIOS и
boot.$C исполняется настоящий, байт в байт, и сам обращается к картам и дискам.

Что здесь есть:
  Evo      — 4 МБ памяти страницами по 16 КБ, четыре окна, ПЗУ, DMA «память → память», палитра,
             ячейки NVRAM, прерывания раз в кадр, порты дисков;
  SdCard   — карта SD на шине SPI: SDHC (адрес в секторах) или старая SDSC (адрес в байтах);
  IdeDisk  — диск IDE: регистры, BSY и DRQ, READ и WRITE SECTORS, FLUSH CACHE, IDENTIFY, DEVICE RESET и чтение SMART;
  Fat32    — том FAT32, который строится по частям: разделы, раздробленные файлы, длинные имена.

Диски хранят только записанные секторы: «большой» диск почти не занимает памяти.
"""
import random
import struct

import z80

PAGE = 16384
BREAKPOINT_HIT, TICKS_LIMIT, END_OF_FRAME = 1, 4, 8     # события пакета z80 1.2.0


def crc16(data: bytes) -> int:
    crc = 0
    for byte in data:
        crc ^= byte << 8
        for _ in range(8):
            crc = ((crc << 1) ^ 0x1021 if crc & 0x8000 else crc << 1) & 0xFFFF
    return crc


class Blocks:
    """Содержимое диска: номер сектора → 512 байтов. Незаписанное читается как «мусор»."""

    def __init__(self, sectors: int = 1 << 23) -> None:
        self.sectors = sectors
        self.data: dict[int, bytes] = {}
        self.reads: list[int] = []
        self.writes: list[int] = []
        self.fail: dict[int, int] = {}          # сектор → сколько раз подряд он не прочитается
        self.fail_write: dict[int, int] = {}    # и не запишется

    def read(self, lba: int) -> bytes | None:
        """Сектор или None — ошибка чтения."""
        if lba >= self.sectors:
            return None
        if self.fail.get(lba, 0) > 0:
            self.fail[lba] -= 1
            return None
        self.reads.append(lba)
        return self.data.get(lba) or bytes([0xE5 ^ (lba & 0xFF)]) * 512

    def write(self, lba: int, data: bytes) -> bool:
        assert len(data) == 512
        if lba >= self.sectors:
            return False
        if self.fail_write.get(lba, 0) > 0:
            self.fail_write[lba] -= 1
            return False
        self.writes.append(lba)
        self.data[lba] = bytes(data)
        return True


class SdCard:
    """Карта SD: байт туда — байт обратно (exchange). Команды TS-BIOS, загрузчика и агента ОС."""

    def __init__(self, blocks: Blocks, high_capacity: bool = True) -> None:
        self.blocks, self.high_capacity = blocks, high_capacity
        self.selected = False
        self.command, self.out = bytearray(), bytearray()
        self.commands: list[tuple[int, int]] = []
        self.unsupported: set[int] = set()      # R1 «незнакомая команда»
        self.app = False
        self.idle = True                # после включения: до CMD0 … ACMD41 чтения нет
        self.wakeups = 2                # ACMD41: столько раз «ещё включаюсь»
        self.stream: int | None = None  # CMD18: следующий сектор потока
        self.read_gap = 0               # после CRC до нового блока успевает начаться CMD12
        self.stuff = 0xFF               # байт перед ответом CMD12, может быть любым
        self.falls_off = False          # после сбоя чтения карта «забывает», что была включена
        self.csd, self.cid = bytes(range(0x40, 0x50)), bytes(range(0xA0, 0xB0))
        self.incoming: bytearray | None = None  # CMD24/25: None — записи нет, иначе — признак и данные
        self.incoming_lba = 0
        self.multi_write = False
        self.write_stops = 0
        self.busy = 0                   # сколько байт ещё не принимает ничего, даже после снятия CS
        self.write_busy, self.stop_busy, self.read_stop_busy = 5, 9, 0
        self.busy_delay = 0             # до busy карта может ещё раз ответить #FF
        self.program_error = False      # итог последней записи — для CMD13

    def select(self, on: bool) -> None:
        if on != self.selected:
            self.command.clear()
            self.out.clear()
            self.stream = None
            self.incoming = None
            self.multi_write = False
        self.selected = on

    def exchange(self, mosi: int) -> int:
        if not self.selected:
            return 0xFF
        if not self.out and self.busy:
            self.busy -= 1
            return 0
        if not self.out and self.stream is not None and not self.command and mosi == 0xFF:
            if self.read_gap:
                self.read_gap -= 1
            else:
                lba = self.stream
                self.stream += 1                # queue_sector при ошибке прервёт серию
                self.queue_sector(lba)
                self.read_gap = 1               # в порту #57 ещё младший байт CRC
        miso = self.out.pop(0) if self.out else 0xFF
        if self.incoming is not None:
            if self.incoming or mosi == (0xFC if self.multi_write else 0xFE):
                self.incoming.append(mosi)
            elif self.multi_write and mosi == 0xFD:
                self.write_stops += 1
                self.multi_write, self.incoming = False, None
                self.out += b"\xFF"            # карта не обязана занять линию уже на первом такте
                self.busy = self.stop_busy
                return miso
            if len(self.incoming) == 1 + 512 + 2:
                self.out.append(self.accept(self.incoming_lba, bytes(self.incoming[1:513])))
                self.out += b"\xFF" * self.busy_delay
                self.busy = self.write_busy
                self.incoming_lba += 1
                self.incoming = bytearray() if self.multi_write else None
            return miso
        if self.command or mosi & 0xC0 == 0x40:
            self.command.append(mosi)
            if len(self.command) == 6:
                self.execute(self.command[0] & 0x3F, int.from_bytes(self.command[1:5], "big"))
                self.command.clear()
        return miso

    def accept(self, lba: int, data: bytes) -> int:
        # Отказ самой памяти виден только по CMD13, даже если отказал первый сектор серии.
        if not self.blocks.write(lba, data):
            self.program_error = True
        return 0xE5                             # «принято», старшие разряды — мусор

    def queue_sector(self, lba: int) -> None:
        data = self.blocks.read(lba)
        if data is None:
            self.out += b"\xFF\x09"             # признак ошибки вместо сектора
            self.stream = None
            self.idle = self.idle or self.falls_off
            return
        self.out += b"\xFF\xFE" + data + crc16(data).to_bytes(2, "big")

    def execute(self, number: int, argument: int) -> None:
        self.commands.append((number, argument))
        app, self.app = self.app, False
        if number == 12:
            self.stream = None
            self.out[:] = bytes([self.stuff, 0xFF, 4 if number in self.unsupported else 0]) + b"\xFF" * self.busy_delay
            self.busy = self.read_stop_busy
        elif number in self.unsupported:
            self.out[:] = b"\xFF\x04"
        elif number == 0:
            self.idle, self.wakeups = True, 2
            self.out[:] = b"\xFF\x01"
        elif number == 8:
            self.out[:] = b"\xFF\x01\x00\x00\x01\xAA"
        elif number == 55:
            self.app = True
            self.out[:] = b"\xFF" + bytes([self.idle])
        elif number == 41 and app:
            self.wakeups -= 1
            self.idle = self.wakeups > 0
            self.out[:] = b"\xFF" + bytes([self.idle])
        elif number == 58:
            self.out[:] = b"\xFF\x00" + (b"\xC0" if self.high_capacity else b"\x80") + b"\xFF\x80\x00"
        elif number == 16:
            self.out[:] = b"\xFF\x00"
        elif number == 13:
            self.out[:] = b"\xFF\x00" + bytes([0x08 if self.program_error else 0])
        elif number in (9, 10):
            data = self.csd if number == 9 else self.cid
            self.out[:] = b"\xFF\x05" if self.idle else (b"\xFF\x00\xFF\xFF\xFE" + data +
                                                        crc16(data).to_bytes(2, "big"))
        elif number in (17, 18, 24, 25):
            lba = argument if self.high_capacity else argument // 512
            if self.idle:
                self.out[:] = b"\xFF\x05"
            elif not self.high_capacity and argument % 512:
                self.out[:] = b"\xFF\x20"       # адрес не на границе сектора
            elif lba >= self.blocks.sectors:
                self.out[:] = b"\xFF\x40"       # номер за краем карты
            else:
                self.out[:] = b"\xFF\x00"
                if number in (24, 25):
                    self.multi_write, self.program_error = number == 25, False
                    self.incoming, self.incoming_lba = bytearray(), lba
                elif number == 18:
                    self.stream, self.read_gap = lba, 0
                else:
                    self.queue_sector(lba)
        else:
            self.out[:] = b"\xFF\x04"


def sectors_seed(blocks: "Blocks") -> int:
    return blocks.sectors


class IdeDisk:
    """Диск IDE, регистры со стороны контроллера. busy — сколько опросов состояния он «занят»."""

    def __init__(self, blocks: Blocks, busy: int = 3) -> None:
        self.blocks, self.busy_polls = blocks, busy
        self.regs = {"count": 1, "sector": 1, "cyl_l": 0, "cyl_h": 0, "drive": 0, "features": 0}
        self.busy = 0
        self.error = False
        self.buffer = bytearray()
        self.incoming: bytearray | None = None  # WRITE SECTORS: что процессор уже передал
        self.identity = random.Random(sectors_seed(blocks)).randbytes(512)
        self.commands: list[int] = []
        self.flush_fails = False
        self.read_counts: list[int] = []
        self.write_counts: list[int] = []
        self.write_drq_delay = 0                # опросов без DRQ после BSY перед каждым сектором WRITE
        self.write_end_drq = 0                  # опросов с остаточным DRQ в конце всей записи
        self._delay = self._trailing = 0
        self.corrupt_write: dict[int, int] = {}  # сектор → сколько раз диск молча испортит запись
        self.left = self.next_lba = 0
        self.smart: dict[int, bytes] = {}       # подкоманда → ответ, без ответа диск возвращает ERR
        self.smart_commands: list[int] = []
        self.smart_end_error = False            # ошибка после выдачи данных

    def status(self) -> int:
        if self.busy:
            self.busy -= 1
            return 0x80 | 0x09                  # BSY; прочие разряды при нём не верны — нарочно
        if self._delay:
            self._delay -= 1
            return 0x50
        if self._trailing:
            self._trailing -= 1
            return 0x58
        waits = self.buffer or self.incoming is not None
        return 0x50 | (0x08 if waits else 0) | (0x01 if self.error else 0)

    def lba(self) -> int:
        r = self.regs
        return (r["drive"] & 15) << 24 | r["cyl_h"] << 16 | r["cyl_l"] << 8 | r["sector"]

    def command(self, value: int) -> None:
        assert value == 0x08 or not self.busy, "команду дают занятому диску"
        assert value == 0x08 or (self.incoming is None and not self._trailing), "команда до завершения WRITE"
        self.commands.append(value)
        self.busy, self.error = self.busy_polls, False
        self.buffer.clear()
        self.incoming = None
        self._delay = self._trailing = 0
        self.left = 0
        if value == 0x20:
            assert self.regs["drive"] & 0xE0 == 0xE0, "номер сектора не в режиме LBA"
            self.left = self.regs["count"] or 256
            self.read_counts.append(self.left)
            self.next_lba = self.lba()
            self._read_sector()
        elif value == 0x30:
            assert self.regs["drive"] & 0xE0 == 0xE0, "номер сектора не в режиме LBA"
            self.left = self.regs["count"] or 256
            self.write_counts.append(self.left)
            self.next_lba = self.lba()
            self._delay = self.write_drq_delay
            self.incoming = bytearray()
        elif value == 0xE7:
            self.error = self.flush_fails
        elif value == 0xEC:
            self.buffer += self.identity
        elif value == 0xB0:
            sub = self.regs["features"]
            self.smart_commands.append(sub)
            assert sub in (0xD0, 0xD1, 0xDA), "разрешено только чтение SMART"
            if (self.regs["cyl_l"], self.regs["cyl_h"]) != (0x4F, 0xC2) or sub not in self.smart:
                self.error = True
            elif sub == 0xDA:
                self.regs["cyl_l"], self.regs["cyl_h"] = self.smart[sub]
            else:
                self.buffer += self.smart[sub]

    def _read_sector(self) -> None:
        self.busy = self.busy_polls
        data = self.blocks.read(self.next_lba)
        if data is None:
            self.left, self.error = 0, True
        else:
            self.buffer += data
            self.left -= 1
            self.next_lba += 1

    def put_word(self, low: int, high: int) -> None:
        assert not self.busy and not self._delay and self.incoming is not None, "данные пишут, а диск их не ждёт"
        self.incoming += bytes([low, high])
        if len(self.incoming) < 512:
            return
        lba = self.next_lba
        self.busy = self.busy_polls
        self.error = not self.blocks.write(lba, bytes(self.incoming))
        self.incoming = None
        if self.error:                          # секторы после сбоя принимать нельзя
            self.left = 0
            return
        if self.corrupt_write.get(lba, 0) > 0:
            self.corrupt_write[lba] -= 1
            data = self.blocks.data[lba]
            self.blocks.data[lba] = data[:-1] + bytes([data[-1] ^ 1])
        self.left -= 1
        self.next_lba += 1
        if self.left:
            self._delay = self.write_drq_delay
            self.incoming = bytearray()
        else:
            self._trailing = self.write_end_drq

    def word(self) -> tuple[int, int]:
        assert not self.busy and self.buffer, "данные читают, а диск их не давал"
        low, high = self.buffer[0], self.buffer[1]
        del self.buffer[:2]
        if not self.buffer and self.left:
            self._read_sector()
        if not self.buffer and self.commands[-1] == 0xB0:
            self.busy, self.error = self.busy_polls, self.smart_end_error
        return low, high


class IdeBus:
    """Контроллер с двумя дисками: выбор диска — разряд 4 регистра drive."""

    def __init__(self) -> None:
        self.disks: list[IdeDisk | None] = [None, None]
        self.select = 0
        self.latch = 0xFF                       # старший байт слова ждёт своего чтения
        self.latch_ready = False
        self.out_latch: int | None = None       # запись: старший байт ждёт младшего

    @property
    def disk(self) -> IdeDisk | None:
        return self.disks[self.select >> 4 & 1]

    def write(self, reg: str, value: int) -> None:
        if reg == "data_h":
            self.out_latch = value
            return
        if reg == "data_l":
            assert self.out_latch is not None, "младший байт пишут раньше старшего"
            if self.disk is not None:
                self.disk.put_word(value, self.out_latch)
            self.out_latch = None
            return
        if reg == "drive":
            self.select = value
        for disk in self.disks:                 # регистры общие: пишутся в оба диска
            if disk is not None and reg != "command":
                disk.regs[reg] = value
        if reg == "command" and self.disk is not None:
            self.disk.command(value)

    def read(self, reg: str) -> int:
        if self.disk is None:                   # за отсутствующий диск отвечает второй — нулём; нет и его —
            return 0x00 if any(self.disks) else 0xFF    # шина свободна
        if reg == "command":
            return self.disk.status()
        if reg == "data_l":
            low, self.latch = self.disk.word()
            self.latch_ready = True
            return low
        if reg == "data_h":
            assert self.latch_ready, "старший байт читают раньше младшего"
            self.latch_ready = False
            return self.latch
        return self.disk.regs[reg]


NEMO = {0xF0: "command", 0xD0: "drive", 0xB0: "cyl_h", 0x90: "cyl_l", 0x70: "sector", 0x50: "count",
        0x30: "features", 0x10: "data_l", 0x11: "data_h"}
# Клавиатура ZX: разряд старшего байта порта #FE → клавиши разрядов 0…4
KEYBOARD = {0x01: "CS Z X C V", 0x02: "A S D F G", 0x04: "Q W E R T", 0x08: "1 2 3 4 5", 0x10: "0 9 8 7 6", 0x20: "P O I U Y",
            0x40: "ENTER L K J H", 0x80: "SPACE SS M N B"}

SMUC = {0xFF: "command", 0xFE: "drive", 0xFD: "cyl_h", 0xFC: "cyl_l", 0xFB: "sector", 0xFA: "count",
        0xF9: "features", 0xF8: "data_l", 0xD8: "data_h"}


class Evo:
    """Компьютер. rom — образ ПЗУ 64 КБ: страницы TS-BIOS, TR-DOS, Бейсик 128, Бейсик 48."""

    def __init__(self, rom: bytes, seed: int = 1) -> None:
        self.rom = rom
        self.ram = bytearray(random.Random(seed).randbytes(256 * PAGE))   # при включении в памяти — мусор
        self.machine = z80.Z80Machine()
        self.memory = self.machine.memory
        self.map = [0, 5, 2, 0]                 # страницы окон
        self.memconfig = 0x04                   # после сброса: в окне #0000 — страница ПЗУ PAGE0
        self.shown: list[tuple] = [None] * 4    # что сейчас лежит в окне: ("rom"|"ram", страница)
        self.seen: dict[int, bytes] = {}        # страница → её вид при прошлой сверке
        self.fmaddr = 0
        self.guarded: set[int] = set()          # участки по 4 КБ, куда процессор не пишет в память
        self.nvram = bytearray(256)
        self.nv_open = False
        self.nv_reg = 0
        self.keys: set[str] = set()             # нажатые клавиши ZX (KEYBOARD); можно дать функцию: ей достаётся сама модель
        self.ps2: list[int] | None = None       # очередь клавиатуры AVR; None — её не включали
        self.cold = True                        # STATUS, разряд 6: только что включили питание
        self.sd: list[SdCard | None] = [None, None]
        self.sd_latch = 0xFF
        self.nemo, self.smuc = IdeBus(), IdeBus()
        self.smuc_on = False
        self.dma = bytearray(256)
        self.outs: dict[int, list[int]] = {}
        self.border: list[int] = []
        self.ticks = 0                          # тактов процессора с начала
        self.error: Exception | None = None
        self.machine.set_input_callback(self._in)
        self.machine.set_output_callback(self._out)
        self.machine.set_write_callback(lambda _address, _value: None)     # запись мимо памяти
        self._fill()

    # --- память ---

    def _wanted(self, window: int) -> tuple:
        if window:
            return ("ram", self.map[window])
        if self.memconfig & 0x08:
            return ("ram", self.map[0])
        page = self.map[0] if self.memconfig & 0x04 else (self.map[0] & 0xFC) | 2 | (self.memconfig & 1)
        return ("rom", page & 3)

    def _fill(self) -> None:
        for w in range(4):
            want = self._wanted(w)
            kind, page = want
            source = self.rom if kind == "rom" else self.ram
            data = bytes(source[page * PAGE:(page + 1) * PAGE])
            if self.shown[w] != want or bytes(self.memory[w * PAGE:(w + 1) * PAGE]) != data:
                self.memory[w * PAGE:(w + 1) * PAGE] = data
            self.shown[w] = want
            if kind == "ram":
                self.seen[page] = data
        self._guard()

    def sync(self) -> None:
        """Записанное процессором — из окон в память. Одна страница бывает и в двух окнах сразу
        (так TS-BIOS чистит экран): тогда берутся изменения каждого окна, и оба показывают итог."""
        changed = set()
        for w in range(4):
            kind, page = self.shown[w]
            if kind == "rom":
                continue
            now = bytes(self.memory[w * PAGE:(w + 1) * PAGE])
            old = self.seen[page]
            if now == old:
                continue
            at = page * PAGE
            if sum(self.shown[i] == self.shown[w] for i in range(4)) == 1:
                self.ram[at:at + PAGE] = now
                self.seen[page] = now
                continue
            changed.add(page)
            for i, (a, b) in enumerate(zip(now, old)):
                if a != b:
                    self.ram[at + i] = a
        for page in changed:
            self.seen[page] = bytes(self.ram[page * PAGE:(page + 1) * PAGE])
            for w in range(4):
                if self.shown[w] == ("ram", page):
                    self.memory[w * PAGE:(w + 1) * PAGE] = self.seen[page]

    def page(self, number: int) -> bytes:
        self.sync()
        return bytes(self.ram[number * PAGE:(number + 1) * PAGE])

    def _remap(self) -> None:
        self.sync()
        self._fill()

    def _dma_start(self, mode: int) -> None:
        assert mode == 0x01, f"DMA: режим #{mode:02X} моделью не поддержан"
        self._dma_run()

    def _dma_run(self) -> None:
        """DMA «память → память»: адрес — 22 разряда, длина — (LEN+1) × (NUM+1) слов."""
        d = self.dma
        src = d[0x1C] << 14 | (d[0x1B] & 0x3F) << 8 | d[0x1A] & 0xFE
        dst = d[0x1F] << 14 | (d[0x1E] & 0x3F) << 8 | d[0x1D] & 0xFE
        count = 2 * (d[0x26] + 1) * (d[0x28] + 1)
        self.sync()
        step = dst - src
        if 0 < step < count:                    # перекрытие вперёд — заливка образцом
            pattern = bytes(self.ram[src:dst])
            self.ram[dst:dst + count] = (pattern * (count // step + 1))[:count]
        else:
            self.ram[dst:dst + count] = bytes(self.ram[src:src + count])
        self._fill()
        src, dst = src + count, dst + count
        d[0x1C], d[0x1B], d[0x1A] = src >> 14 & 255, src >> 8 & 0x3F, src & 255
        d[0x1F], d[0x1E], d[0x1D] = dst >> 14 & 255, dst >> 8 & 0x3F, dst & 255

    def _guard(self) -> None:
        """Куда запись не попадает: ПЗУ, ОЗУ в окне #0000 без разряда W0WE и открытое окно палитры."""
        want = set() if self.memconfig & 0x0A == 0x0A else {0, 1, 2, 3}
        if self.fmaddr & 0x10:
            want.add(self.fmaddr & 15)
        mark = self.machine.WRITE_MARK
        for part in want - self.guarded:
            self.machine.mark_addrs(part << 12, 4096, mark)
        for part in self.guarded - want:
            self.machine.unmark_addrs(part << 12, 4096, mark)
        self.guarded = want

    # --- порты ---

    def _in(self, port: int) -> int:
        try:
            return self.read_port(port)
        except Exception as error:              # noqa: BLE001 — исключение из обратного вызова
            self.error = self.error or error
            return 0xFF

    def _out(self, port: int, value: int) -> None:
        try:
            self.write_port(port, value)
        except Exception as error:              # noqa: BLE001
            self.error = self.error or error

    def read_port(self, port: int) -> int:
        low, high = port & 0xFF, port >> 8
        if low == 0x57:                         # Z-Controller отдаёт байт прошлого обмена
            value, self.sd_latch = self.sd_latch, self._spi(0xFF)
            return value
        if low == 0x77:
            return 0x00                         # карта вставлена, запись разрешена
        if low == 0xAF:
            if high == 0x00:
                value, self.cold = 0x40 if self.cold else 0, False
                return value
            return 0x00                         # DSTATUS (#27): DMA свободен
        if port == 0xBFF7:
            if not self.nv_open:
                return 0xFF
            if self.nv_reg >= 0xF0:             # здесь не память, а очередь PS/2
                return self.ps2.pop(0) if self.ps2 else 0
            return self.nvram[self.nv_reg]
        if low in NEMO:
            assert low != 0xD0 or high == 0xFF
            return self.nemo.read(NEMO[low])
        if low == 0xBE and high in SMUC:
            return self.smuc.read(SMUC[high]) if self.smuc_on else 0xFF
        if low == 0xFE and self.keys:           # клавиатура: ноль в старшем байте выбирает полуряд, нажатая клавиша — ноль
            down = self.keys(self) if callable(self.keys) else self.keys
            value = 0xFF
            for row, names in KEYBOARD.items():
                if not high & row:
                    for bit, name in enumerate(names.split()):
                        if name in down:
                            value &= ~(1 << bit)
            return value
        return 0xFF                             # ничего не нажато

    def write_port(self, port: int, value: int) -> None:
        low, high = port & 0xFF, port >> 8
        self.outs.setdefault(port if low in (0xAF, 0xF7) else low, []).append(value)
        if low == 0xAF:
            if 0x10 <= high <= 0x13:
                self.map[high - 0x10] = value
                self._remap()
            elif high == 0x21:
                self.memconfig = value
                self._remap()
            elif high == 0x15:
                self.fmaddr = value
                self._guard()
            elif 0x1A <= high <= 0x1F or high in (0x26, 0x28):
                self.dma[high] = value
            elif high == 0x27:
                self._dma_start(value)
        elif low == 0xFE:
            self.border.append(value & 7)
        elif low == 0x57:
            self.sd_latch = self._spi(value)
        elif low == 0x77:
            for number, card in enumerate(self.sd):
                if card is not None:            # разряд 1 = 0 — выбрана первая карта; #0B — вторая
                    card.select(value & 0x0A == 0x00 if number == 0 else value & 0x0A == 0x0A)
        elif port == 0xEFF7:
            self.nv_open = bool(value & 0x80)
        elif port == 0xDFF7:
            self.nv_reg = value
        elif port == 0xBFF7:
            if self.nv_open and self.nv_reg == 0x0C:
                if value & 1 and self.ps2:
                    self.ps2.clear()            # сброс очереди
            elif self.nv_open and self.nv_reg >= 0xF0:
                assert (self.nv_reg, value) == (0xF0, 2), "это окно — только для клавиатуры"
                self.ps2 = self.ps2 or []
            elif self.nv_open:
                self.nvram[self.nv_reg] = value
        elif low in NEMO:
            assert low != 0xD0 or high == 0xFF
            self.nemo.write(NEMO[low], value)
        elif port == 0xFFBA:
            self.smuc_on = bool(value & 1)
        elif low == 0xBE and high in SMUC and self.smuc_on:
            self.smuc.write(SMUC[high], value)

    def _spi(self, mosi: int) -> int:
        for card in self.sd:
            if card is not None and card.selected:
                return card.exchange(mosi)
        return 0xFF

    # --- ход ---

    def go(self, stops, limit: int) -> int:
        """Исполнять до одного из адресов stops; limit — предел в тактах. Возвращает адрес."""
        m = self.machine
        for address in stops:
            m.set_breakpoint(address)
        left = limit
        try:
            while left > 0:
                m.ticks_to_stop = 1_000_000
                event = m.run()
                spent = 1_000_000 - m.ticks_to_stop
                self.ticks += spent
                left -= spent
                if self.error is not None:
                    raise self.error
                if event & BREAKPOINT_HIT and m.pc in stops:
                    return m.pc
                if event & END_OF_FRAME:
                    m.on_handle_active_int()
        finally:
            for address in stops:
                m.clear_breakpoint(address)
        raise AssertionError(f"не дошли до {[hex(a) for a in stops]}: PC = #{m.pc:04X}, SP = #{m.sp:04X}")

    def step(self) -> int:
        """Одна команда."""
        self.machine.ticks_to_stop = 1
        self.machine.run()
        if self.error is not None:
            raise self.error
        return self.machine.pc


def nvram_for(boot_device: int, clock: int = 2, cache: int = 1, lock128: int = 0) -> bytearray:
    """Ячейки TS-BIOS с #B0: загрузка с устройства (#B4 = 3) и верная сумма в #E7."""
    cells = bytearray(256)
    cells[0xB1], cells[0xB2], cells[0xB3], cells[0xB4], cells[0xB6], cells[0xBC] = clock, boot_device, cache, 3, 3, 1
    cells[0xB8] = lock128
    crc = 0xFFFF
    for byte in cells[0xB1:0xE7]:
        crc ^= byte << 8
        for _ in range(8):
            crc = ((crc << 1) ^ 0x1021 if crc & 0x8000 else crc << 1) & 0xFFFF
    cells[0xE7], cells[0xE8] = crc & 0xFF, crc >> 8
    return cells


def record(name: str, cluster: int, size: int = 0, attr: int = 0x20) -> bytes:
    """Запись папки, 32 байта. Имя — 11 букв, как лежит на диске."""
    assert len(name) == 11
    return name.encode("latin-1") + bytes([attr]) + bytes(8) + struct.pack("<HHHHI", cluster >> 16, 0, 0,
                                                                           cluster & 0xFFFF, size)


class Fat32:
    """Том FAT32 на диске blocks с сектора start: файлы кладутся в кластеры, которые назвал тест."""

    def __init__(self, blocks: Blocks, start: int = 2048, spc: int = 8, reserved: int = 32, fats: int = 2,
                 root: int = 2, fat_sectors: int = 8192) -> None:
        self.blocks, self.start, self.spc, self.root = blocks, start, spc, root
        self.fats, self.fat_sectors = fats, fat_sectors
        self.high = 0
        self.root_records: list[bytes] = []
        self.fat_lba = start + reserved
        self.data_lba = self.fat_lba + fats * fat_sectors
        bpb = bytearray(512)
        bpb[0:11] = b"\xEB\x58\x90MSDOS5.0"
        struct.pack_into("<HBHBHHBHHHII", bpb, 11, 512, spc, reserved, fats, 0, 0, 0xF8, 0, 63, 255, start, 1 << 24)
        struct.pack_into("<IHHIHH", bpb, 36, fat_sectors, 0, 0, root, 1, 6)
        bpb[82:90], bpb[510:512] = b"FAT32   ", b"\x55\xAA"
        blocks.data[start] = bytes(bpb)
        self.chain([root])

    def lba(self, cluster: int) -> int:
        return self.data_lba + (cluster - 2) * self.spc

    def set_next(self, cluster: int, value: int) -> None:
        """Следующий кластер — в обеих таблицах. Старшие 4 разряда числа — high: по описанию FAT32 их
        надо пропускать. TS-BIOS этого не делает, поэтому не нули там — только у файлов ОС."""
        for copy in range(self.fats):
            lba = self.fat_lba + copy * self.fat_sectors + cluster // 128
            sector = bytearray(self.blocks.data.get(lba, bytes(512)))
            struct.pack_into("<I", sector, cluster % 128 * 4, value & 0x0FFFFFFF | self.high)
            self.blocks.data[lba] = bytes(sector)

    def chain(self, clusters: list[int], end: int = 0x0FFFFFFF) -> None:
        for here, following in zip(clusters, clusters[1:]):
            self.set_next(here, following)
        self.set_next(clusters[-1], end)

    def put(self, clusters: list[int], data: bytes, slack: int | None = None, end: int = 0x0FFFFFFF) -> list[int]:
        """Данные — в кластеры; остаток последнего — байт slack (или мусор). Номера секторов файла."""
        self.chain(clusters, end)
        size = self.spc * 512
        assert len(data) <= len(clusters) * size
        tail = len(clusters) * size - len(data)
        padded = data + (random.Random(tail).randbytes(tail) if slack is None else bytes([slack]) * tail)
        lbas = [self.lba(c) + i for c in clusters for i in range(self.spc)]
        for i, lba in enumerate(lbas):
            self.blocks.data[lba] = padded[i * 512:(i + 1) * 512]
        return lbas[:(len(data) + 511) // 512]

    def directory(self, clusters: list[int], records: list[bytes]) -> None:
        self.put(clusters, b"".join(records), slack=0)


def mbr(blocks: Blocks, parts: list[tuple[int, int]]) -> None:
    """Таблица разделов: (вид, первый сектор) по строкам."""
    sector = bytearray(random.Random(7).randbytes(440).ljust(512, b"\0"))
    for i, (kind, first) in enumerate(parts):
        sector[446 + 16 * i:462 + 16 * i] = struct.pack("<B3sB3sII", 0, b"\xFE\xFF\xFF", kind, b"\xFE\xFF\xFF",
                                                        first, 1 << 22 if kind else 0)
    sector[510:512] = b"\x55\xAA"
    blocks.data[0] = bytes(sector)
