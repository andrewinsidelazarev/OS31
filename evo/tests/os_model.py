"""Evo с агентом ОС (OS.SPG) и прошивка ESP32-S31 на другом конце канала — модели для проверок.

К компьютеру из evo_model.py добавлено то, чем пользуется агент:
  - время: частота процессора из SYSCONFIG, кадр TS-Conf — 71680 тактов по 3,5 МГц, 320 строк;
  - прерывание: возникает в строке VSINT, импульс — 32 такта процессора. Не принял его процессор за это время
    (прерывания запрещены) — оно пропало; такие случаи — в списке lost;
  - канал SPI до ESP (spi_link_model.py) и карт SD. По умолчанию DMA мгновенные.
    При spi_mhz=14 или 28 за время переноса «память ↔ SPI» занят DSTATUS. Задержки
    контроллера и реальной карты к времени передачи по проводам не добавляются;
  - звуковые карты: журнал записей в их порты со временем, занятость YM2203 и OPL4, General Sound;
  - мышь и джойстик Kempston; клавиатура — очередь ps2 (evo_model.py).

OsEsp — прошивка: отвечает на HELLO и ALIVE, отдаёт приказы и собирает ответы. Она же проверяет суммы
секторов, как это должна делать настоящая.
"""
import struct
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE)]

from evo_model import BREAKPOINT_HIT, PAGE, Evo, crc16                                  # noqa: E402
from spi_link_model import CMD_WRDMA, LinkCore                                          # noqa: E402
from link_ports import SpiLinkMixin, frame                                              # noqa: E402

SECOND = 14_000_000                     # время модели — в тактах 14 МГц
FRAME, LINE = 71680 * 4, 224 * 4        # кадр и строка в них
INT_PULSE = 32                          # тактов процессора
TICK_WRAP = 100_000                     # счётчик тактов пакета z80 — по модулю этого числа

C_HELLO, C_ALIVE, C_PULL, C_INPUT, C_BLK_DATA, C_DONE = range(0x47, 0x4D)
R_HELLO, R_ALIVE, R_PULL = 0xC7, 0xC8, 0xC9
READ, WRITE, SYNC, INFO, CELLS_GET, CELLS_SET, PORTS, SND_OPEN, SND_PUT, SND_CTL, SCREEN, RUN_WC, TEXT, \
    PUT, FETCH, CALL, START, STORE, STORE_SD = range(0xCA, 0xDD)
STORE_NEMO = 0xDF
STOP, PLAY, PAUSE, ASK, FORGET = range(5)
CLOSED, PAUSED, PLAYING, FINISHED, BAD = range(5)

AY_REG, AY_DATA, SAA_REG, SAA_DATA = 0xFFFD, 0xBFFD, 0x01FF, 0x00FF
SOUND_LOW = (0xC4, 0xC5, 0xC6, 0xC7, 0x7E, 0x7F, 0xBB, 0xB3, 0x33)      # у этих карт порт — по младшему байту


def midi_bytes(sound: list[tuple[int, int, int]]) -> list[tuple[int, int]]:
    """Что услышал синтезатор MIDI (SAM2695 на ZX-MultiSound): [(когда начался байт, байт)] — по журналу записей в порты.

    Его провод — разряд 2 порта A микросхемы YM1 (выбирают числом с нулевым младшим разрядом). Синтезатор смотрит на провод
    в середине каждого разряда; мы строже: разряд обязан начаться не дальше чем в микросекунде от своего места."""
    bit, slack = SECOND // 31250, SECOND // 1_000_000
    chip = reg = 0
    port, level, edges = 0xFF, 1, []                                    # edges: (время, стало ли 1) — и записи без перемены
    for at, where, value in sound:
        if where == AY_REG and value >= 0xF0:
            chip = ~value & 1
        elif where == AY_REG:
            reg = value
        elif where == AY_DATA and chip and reg in (7, 14):
            assert reg == 14 or value & 0x40, "порт A выключили: провод синтезатора повис"
            port = value if reg == 14 else port
            edges.append((at, port >> 2 & 1))
    found, i = [], 0
    while i < len(edges):
        at, now = edges[i]
        if now or not level:                                            # ждём перехода с 1 на 0: это начало байта
            level, i = now, i + 1
            continue
        value = 0
        for number in range(10):
            time, now = edges[i + number]
            assert abs(time - at - number * bit) <= slack, f"разряд {number} — не вовремя: {(time - at) * 1e6 / SECOND:.1f} мкс"
            value |= now << number
        assert value >> 9 and not value & 1, "нет единицы в конце байта"
        found.append((at, value >> 1 & 0xFF))
        i, level = i + 10, 1
        assert i == len(edges) or edges[i][0] - at >= 10 * bit - slack, "следующий байт начался раньше, чем кончился этот"
    return found


class OsEsp:
    """Прошивка. Кадры от агента — в __call__ (ответ возвращается сразу); приказы посылает EvoOs.order."""

    def __init__(self) -> None:
        self.hello_answer: bytes | None = frame(R_HELLO, b"\0")     # None — молчит
        self.alive_answer: bytes | None = frame(R_ALIVE, b"\0")
        self.hellos: list[tuple[float, bytes]] = []
        self.alives: list[float] = []
        self.inputs: list[bytes] = []
        self.done: list[tuple[int, int, bytes]] = []
        self.blocks: list[tuple[int, int, bytes]] = []
        self.pulls: list[tuple[int, int]] = []
        self.gives: list[tuple[int, int]] = []  # просьбы о блоках приказа STORE: (номер блока, номер приказа)
        self.store_seq = 0                      # какой приказ STORE сейчас ждёт ответа
        self.store_sd = None                    # (номер, карта, LBA, число секторов)
        self.wdata = b""
        self.pull_cut = 0                       # на столько байтов ответ на PULL короче
        self.pull_silent = False
        self.now = lambda: 0

    def give(self, seq: int, index: int) -> bytes | None:
        """Агент просит блок приказа STORE. Не тот приказ или блок «за последним» — блока нет."""
        self.gives.append((index, seq))
        if seq != self.store_seq or (index + 1) * 512 > len(self.wdata):
            return None
        return self.wdata[index * 512:(index + 1) * 512]

    def __call__(self, command: int, payload: bytes) -> bytes:
        if command == C_HELLO:
            self.hellos.append((self.now(), payload))
            return self.hello_answer or b""
        if command == C_ALIVE:
            assert payload == b""
            self.alives.append(self.now())
            return self.alive_answer or b""
        if command == C_INPUT:
            self.inputs.append(payload)
            return b""
        if command == C_DONE:
            self.done.append((payload[0], payload[1], payload[2:]))
            return b""
        if command == C_BLK_DATA:
            self.blocks.append((payload[0], int.from_bytes(payload[1:5], "little"), payload[5:]))
            return b""
        if command == C_PULL:
            kind, index, seq = struct.unpack("<BHB", payload)
            assert kind == 2
            self.pulls.append((index, seq))
            if self.pull_silent:
                return b""
            data = self.wdata[index * 512:(index + 2) * 512]
            return frame(R_PULL, data[:len(data) - self.pull_cut])
        raise AssertionError(f"агент прислал неизвестный кадр #{command:02X}")


class GeneralSound:
    """General Sound со стороны Evo: команда и данные ждут, пока их возьмёт её процессор."""

    def __init__(self) -> None:
        self.command_wait = self.data_wait = 0      # столько опросов ещё «не взято»
        self.commands: list[int] = []
        self.data: list[int] = []
        self.reply: int | None = None
        self.stuck = False

    def status(self) -> int:
        busy, data = self.command_wait > 0, self.data_wait > 0 or self.reply is not None
        if not self.stuck:
            self.command_wait, self.data_wait = max(self.command_wait - 1, 0), max(self.data_wait - 1, 0)
        return 0x7E | busy | data << 7

    def command(self, value: int) -> None:
        assert not self.command_wait, "General Sound ещё не взяла прошлую команду"
        self.commands.append(value)
        self.command_wait = 3
        if value == 0x23:
            self.reply = 15                         # страниц памяти

    def put(self, value: int) -> None:
        assert not self.data_wait, "General Sound ещё не взяла прошлый байт"
        self.data.append(value)
        self.data_wait = 2

    def get(self) -> int:
        value, self.reply = self.reply if self.reply is not None else 0xFF, None
        return value


class EvoOs(SpiLinkMixin, Evo):
    """Компьютер с платой VDAC4. Время — now, в тактах 14 МГц."""

    PLUGIN_PAGE = None

    def __init__(self, rom: bytes, seed: int = 1, *, spi_mhz: int = 0) -> None:
        self.now = 0
        self.scale = 4                          # тактов 14 МГц на такт процессора
        self.hsint, self.vsint, self.intmask = 0, 0, 1
        self.lost: list[int] = []               # PC, когда пропало прерывание
        self.taken: list[int] = []              # когда прерывания приняты
        self.watch_ints = False
        self.taken_before = 0                   # столько прерываний принято до запуска агента
        self.sound: list[tuple[int, int, int]] = []     # (время, порт, значение)
        self.fm: int | None = None              # YM2203 есть: до какого времени занята
        self.fm_reg = 0
        self.opl: int | None = None             # то же — OPL4
        self.wave_load, self.wave_reg = 0, 0    # до какого времени OPL4 читает заголовок волны
        self.gs: GeneralSound | None = None
        self.joystick, self.mouse = 0xFF, [0xFF, 0xFF, 0xFF]
        self.sd_dma: list[tuple[int, int, int]] = []   # направление, адрес в ОЗУ, байтов
        self.nemo_dma: list[int] = []
        self.vdac_version = 0
        self.nemo_fault = ""
        self.spi_mhz = spi_mhz                  # 0 — DMA мгновенные, 14/28 — ждать через DSTATUS
        self.spi_busy_until = self.spi_dma_bytes = 0
        self._tick0 = 0
        super().__init__(rom, seed)
        self.seq = 0
        self.rx, self.tx = bytearray(), bytearray()
        self.rx_polls = 0
        self.esp = None
        self.connect(OsEsp())

    # --- ESP ---

    def connect(self, app: OsEsp | None) -> None:
        """Плата с прошивкой (или та же, но перезапущенная: буферы и очереди новые). None — ESP молчит."""
        self.rx.clear(), self.tx.clear()
        self.attach_link(LinkCore(from_capacity=2 * PAGE))  # порция STORE_SD плюс заголовок и очередь ответов
        self.link.core.version = 3
        self.link.core.app_media = (C_BLK_DATA, C_BLK_DATA)
        self.app = app
        if app is None:
            self.link.die()
        else:
            app.now = self.time
            self.link.give = app.give
            self.link.store_window = lambda: (app.store_sd, app.wdata)

    def send(self, code: int, payload: bytes = b"") -> None:
        self.rx += frame(code, payload)

    def order(self, code: int, payload: bytes = b"", seconds: float = 5, seq: int | None = None) -> tuple[int, bytes]:
        """Приказ и ответ на него: (итог, данные). У READ данные — сектора; их суммы сверяются."""
        if seq is None:
            self.seq = self.seq % 255 + 1
            seq = self.seq
        app = self.app
        app.done.clear(), app.blocks.clear(), app.pulls.clear(), app.gives.clear()
        self.send(code, bytes([seq]) + payload)
        self.until(lambda: app.done or app.blocks, seconds)
        assert len(app.done) + len(app.blocks) == 1, "на приказ — два ответа"
        if app.done:
            number, result, data = app.done[0]
            assert number == seq, "ответ — на другой приказ"
            return result, data
        assert code in (READ, STORE, STORE_SD, STORE_NEMO)
        number, lba, data = app.blocks[0]
        device, asked, count = struct.unpack("<BIB", payload)
        if code == READ and count & 128:
            assert device in (1, 2) and len(data) == (count & 127) * 512
            assert (number, lba) == (seq, asked)
            return 0, data
        if code in (STORE, STORE_SD, STORE_NEMO):  # записанное, прочитанное с диска обратно: сумм у него нет
            assert (number, lba, len(data)) == (seq, asked, count * 512)
            return 0, data
        assert (number, lba, len(data)) == (seq, asked, count * 514)
        sectors, sums = data[:count * 512], data[count * 512:]
        for i in range(count):
            sector = sectors[i * 512:i * 512 + 512]
            want = crc16(sector).to_bytes(2, "big") if device in (0, 6) else ide_sum(sector)
            assert sums[2 * i:2 * i + 2] == want, f"сумма сектора {i}"
        return 0, sectors

    def read(self, device: int, lba: int, count: int, seconds: float = 5) -> tuple[int, bytes]:
        return self.order(READ, struct.pack("<BIB", device, lba, count), seconds)

    def write(self, device: int, lba: int, data: bytes, seconds: float = 5) -> int:
        self.app.wdata = data
        return self.order(WRITE, struct.pack("<BIB", device, lba, len(data) // 512), seconds)[0]

    def store(self, device: int, lba: int, data: bytes, seconds: float = 5, seq: int | None = None) -> tuple[int, bytes]:
        """Записать и сверить: (итог, что агент прочитал с диска обратно)."""
        if seq is None:
            self.seq = self.seq % 255 + 1
            seq = self.seq
        self.app.wdata, self.app.store_seq = data, seq
        return self.order(STORE, struct.pack("<BIB", device, lba, len(data) // 512), seconds, seq)

    def store_fast(self, device: int, lba: int, data: bytes, seconds: float = 5, seq: int | None = None, *, code: int = STORE_SD) -> tuple[int, bytes]:
        """STORE_SD либо STORE_NEMO: до 32 секторов за одно DMA в каждую сторону."""
        assert code in (STORE_SD, STORE_NEMO)
        if seq is None:
            self.seq = self.seq % 255 + 1
            seq = self.seq
        count = len(data) // 512
        self.app.wdata, self.app.store_sd = data, (seq, device, lba, count)
        try:
            return self.order(code, struct.pack("<BIB", device, lba, count), seconds, seq)
        finally:
            self.app.store_sd = None

    # --- порты ---

    def time(self) -> int:
        """Который час — и внутри обратного вызова тоже."""
        return self.now + (self.machine.frame_tick - self._tick0) % TICK_WRAP * self.scale

    def _spi(self, mosi: int) -> int:
        return self.slave.exchange(mosi) if self.slave.selected else super()._spi(mosi)

    def write_port(self, port: int, value: int) -> None:
        low, high = port & 0xFF, port >> 8
        if self.spi_busy_until and low in (0x57, 0x77):
            assert self.time() >= self.spi_busy_until, "Z80 пишет в порт SPI до завершения DMA"
        if low == 0x77:
            assert value & 1 or not value & 0x80, "#77 с D0=0 и D7=1 отдаёт шину SPI ESP: на VDAC4 нельзя"
            self.slave.select(bool(value & 0x10))
        elif low == 0xAF:
            if high == 0x20:
                now = self.time()               # дальше время идёт с другой скоростью
                self.now, self._tick0 = now, self.machine.frame_tick
                self.scale = (4, 2, 1, 1)[value & 3]
                self.machine.ticks_to_stop = 1  # сколько идти до прерывания, считали по прежней частоте: пересчитать
            elif high == 0x22:
                self.hsint = value
            elif high == 0x23:
                self.vsint = self.vsint & 0x100 | value
            elif high == 0x24:
                self.vsint = self.vsint & 0xFF | (value & 1) << 8
            elif high == 0x2A:
                self.intmask = value
        elif port in (AY_REG, AY_DATA, SAA_REG, SAA_DATA) or low in SOUND_LOW:
            self._sound_out(port if port in (AY_REG, AY_DATA, SAA_REG, SAA_DATA) else low, value)
            return
        super().write_port(port, value)

    def _sound_out(self, port: int, value: int) -> None:
        now = self.time()
        self.sound.append((now, port, value))
        if port in (AY_REG, AY_DATA) and self.fm is not None and not (port == AY_REG and value >= 0xF0):
            assert now >= self.fm, "в занятую YM2203 пишут"     # занимают её только регистры FM, с #10
            self.fm_reg = value if port == AY_REG else self.fm_reg
            if self.fm_reg >= 0x10:
                self.fm = now + (24 if port == AY_DATA else 5) * 14
        if 0xC4 <= port <= 0xC7 or port in (0x7E, 0x7F):
            if self.opl is not None:
                assert now >= self.opl, "в занятую OPL4 пишут"
                self.opl = now + 3 * 14
                if port == 0x7E:
                    assert now >= self.wave_load, "OPL4 читает заголовок волны, а в неё пишут"
                    self.wave_reg = value
                elif port == 0x7F and 0x08 <= self.wave_reg <= 0x1F:
                    self.wave_load = now + 300 * 14
        if self.gs is not None and port == 0xBB:
            self.gs.command(value)
        if self.gs is not None and port == 0xB3:
            self.gs.put(value)

    def read_port(self, port: int) -> int:
        low = port & 0xFF
        if port == 0x00AF:
            return super().read_port(port) | self.vdac_version
        if port == 0x27AF:
            return 0x80 if self.spi_busy_until and self.time() < self.spi_busy_until else 0
        if self.spi_busy_until and low == 0x57:
            assert self.time() >= self.spi_busy_until, "Z80 читает порт SPI до завершения DMA"
        if port == AY_REG:
            return 0xFF if self.fm is None else 0x80 if self.time() < self.fm else 0x00
        if low == 0xC4:
            now = self.time()
            return 0xFF if self.opl is None else (now < self.opl) | (now < self.wave_load) << 1
        if low in (0xBB, 0xB3) and self.gs is not None:
            return self.gs.status() if low == 0xBB else self.gs.get()
        if low == 0xDF and port >> 8 in (0xFA, 0xFB, 0xFF):
            return self.mouse[{0xFA: 0, 0xFB: 1, 0xFF: 2}[port >> 8]]
        if low == 0x1F:
            return self.joystick
        return super().read_port(port)

    # --- DMA ---

    def _dma_start(self, mode: int) -> None:
        assert self.time() >= self.spi_busy_until, "DMA уже идёт"
        if mode == 0x01:
            self._dma_run()
            return
        assert mode in (0x82, 0x02, 0x03, 0x43), f"DMA: режим #{mode:02X} моделью не поддержан"
        d = self.dma
        count = 2 * (d[0x26] + 1) * (d[0x28] + 1)
        base = 0x1A if mode == 0x82 else 0x1D
        assert not d[base] & 1, "DMA: нечётный адрес"
        at = d[base + 2] << 14 | (d[base + 1] & 0x3F) << 8 | d[base]
        if mode in (0x03, 0x43):
            assert not (self.vdac_version & 3), "на этой конфигурации IDE не подключён к DMA"
            assert count == 512 and at % 512 == 0 and not self.slave.selected
            self.nemo_dma.append(at)
            if self.nemo_fault == "absent":
                return
            self.sync()
            for i in range(0, count, 2):
                self.ram[at + i] = self.nemo.read("data_l")
                self.ram[at + i + 1] = self.nemo.read("data_h")
            if self.nemo_fault == "bad":
                self.ram[at + count - 1] ^= 0x80
            self._fill()
            self.spi_busy_until = self.time() + 256 * 8
            return
        if not self.slave.selected:
            assert (self.outs[0x77][-1] & 0x0A) in (0, 0x0A), "DMA гонит данные, а ни ESP, ни карта не выбраны"
            self.sd_dma.append((mode, at, count))
        self.spi_dma_bytes += count
        if self.spi_mhz:
            # Время на проводе, без задержек контроллера и ожидания носителя. Сам обмен моделируется сразу.
            self.spi_busy_until = self.time() + (count * 8 * 14 + self.spi_mhz - 1) // self.spi_mhz
        self.sync()
        if mode == 0x82:
            data = bytes(self.ram[at:at + count])
            if self.slave.selected and self.slave.command == CMD_WRDMA and self.slave.phase >= 3:  # ESP одним куском
                self.slave.dma_rx += data
                self.slave.phase += count
                self.sd_latch = self.slave.idle
            else:
                for byte in data:
                    self.sd_latch = self._spi(byte)
            return
        for i in range(count):                  # в память — байт прошлого обмена, как при чтении #57
            self.ram[at + i] = self.sd_latch
            self.sd_latch = self._spi(0xFF)
        self._fill()

    # --- ход ---

    def _run(self, ticks: int) -> int:
        """ticks тактов процессора (одну команду — если 1); время идёт. Возвращает событие пакета z80."""
        m = self.machine
        self._tick0 = m.frame_tick
        m.ticks_to_stop = ticks
        event = m.run()
        self._settle()
        if self.error is not None:
            raise self.error
        return event

    def _settle(self) -> None:
        self.now, self._tick0 = self.time(), self.machine.frame_tick

    def _next_int(self) -> int:
        at = self.now - self.now % FRAME + self.vsint * LINE + self.hsint * 4
        return at if at > self.now else at + FRAME

    def _interrupt(self) -> None:
        """Импульс INT: 32 такта процессора."""
        m, end = self.machine, self.now + INT_PULSE * self.scale
        if not self.intmask & 1:
            return
        while self.now < end:
            self._tick0 = m.frame_tick
            if m.on_handle_active_int():
                self._settle()
                self.taken.append(self.now)
                return
            self._run(1)
        if self.watch_ints and len(self.taken) > self.taken_before:         # до первого агент их ещё не разрешал
            self.lost.append(m.pc)

    def advance(self, end: int, stops=()) -> int | None:
        """Идти до времени end или до адреса из stops (возвращает его)."""
        m = self.machine
        while self.now < end:
            at = self._next_int()
            event = self._run(max(1, min((min(at, end) - self.now) // self.scale, 20_000)))
            if event & BREAKPOINT_HIT and m.pc in stops:
                return m.pc
            if self.now >= at:
                self._interrupt()
        return None

    def go(self, stops, limit: int) -> int:
        for address in stops:
            self.machine.set_breakpoint(address)
        try:
            pc = self.advance(self.now + 4 * limit, stops)
        finally:
            for address in stops:
                self.machine.clear_breakpoint(address)
        if pc is None:
            raise AssertionError(f"не дошли до {[hex(a) for a in stops]}: PC = #{self.machine.pc:04X}")
        return pc

    def until(self, condition, seconds: float = 5) -> None:
        end = self.now + int(seconds * SECOND)
        while not condition():
            if self.now >= end:
                raise AssertionError(f"не дождались за {seconds} с: PC = #{self.machine.pc:04X}, SP = #{self.machine.sp:04X}")
            self.advance(min(self.now + 7000, end))     # полмиллисекунды

    def pass_time(self, seconds: float) -> None:
        self.advance(self.now + int(seconds * SECOND))

    # --- запуск агента без загрузчика ---

    def start_agent(self, code: bytes) -> None:
        """Состояние, какое оставляет запуск SPG (shared/z80/spg_load.asm), и код агента в странице 2."""
        self.sync()
        self.map[:] = [3, 5, 2, 2]
        self.memconfig = 1
        self.ram[2 * PAGE:2 * PAGE + len(code)] = code
        self.ram[5 * PAGE:6 * PAGE] = bytes(PAGE)
        self._fill()
        self.write_port(0x20AF, 2)
        m = self.machine
        m.pc, m.sp, m.iy, m.alt_hl, m.i = 0x8000, 0xC000, 0x5C3A, 0x2758, 0x3F
        m.iff1 = m.iff2 = 0                     # сброс Evo запрещает прерывания: от прежнего агента разрешение не остаётся
        m.halted = False
        self.watch_ints, self.taken_before = True, len(self.taken)


def ide_sum(sector: bytes) -> bytes:
    return struct.pack("<H", (0xA55A + sum(struct.unpack("<256H", sector))) & 0xFFFF)
