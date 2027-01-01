"""Звуковые карты Evo — модели для проверок стороны ESP.

EvoOs (os_model.py) пишет журнал портов и следит, чтобы в занятую микросхему не писали. Здесь к нему добавлено то,
что от карт можно прочитать: регистры AY, таймер A у YM2203, таймер 1, номер устройства и память звуков у OPL4,
загрузка модуля в General Sound. Содержимое регистров — в chips: по нему видно, что звучит.
"""
from os_model import AY_DATA, AY_REG, SAA_DATA, SAA_REG, SECOND, EvoOs, GeneralSound

MICROSECOND = SECOND // 1_000_000
AY, FM, SAA, OPL4, GS = 1, 2, 4, 8, 16                                      # разряды карт протокола
MULTI = 0x100                                                               # это ZX-MultiSound: понимает и F0…F7
OPL3 = 0x40                                                                 # карта без волновой части: для протокола это та же OPL4
AY0, AY1, FM0, FM1, SAA1, OPL0, OPL1, WAVE = range(8)                       # микросхемы evo_tune.h


class ModCard(GeneralSound):
    """General Sound: загрузка модуля и игра. Просыпается через wake после включения."""

    def __init__(self, now, wake: float = 0) -> None:
        super().__init__()
        self.now, self.wake = now, wake * SECOND
        self.stream = False
        self.module = b""
        self.playing = False
        self.parameter: int | None = None           # число, положенное перед командой
        self.volume, self.place = 64, (0, 0, 0)     # громкость; позиция, скорость, темп
        self.history: list[tuple] = []              # (время, что сделала карта, …)

    def status(self) -> int:
        if self.now() < self.wake:
            return 0x7E | (self.command_wait > 0) | (self.data_wait > 0) << 7
        return super().status()

    def command(self, value: int) -> None:
        super().command(value)
        if value == 0xF3:
            self.reply, self.stream, self.playing, self.module, self.volume = None, False, False, b"", 64
            self.command_wait = 200                 # сброс программы карты — дело не быстрое
        elif value == 0x30:
            assert not self.module, "память прошлого модуля не освобождена"
            self.data.clear()
        elif value == 0xD1:
            self.stream = True
        elif value == 0xD2:
            assert not self.data_wait, "поток закрывают, а последний байт не взят"
            self.stream, self.module, self.reply = False, bytes(self.data), 7
        elif value == 0x31:
            assert self.parameter == 7, "играть велят не загруженный модуль"
            self.playing, self.place, self.reply = True, (0, 6, 125), 7
        elif value in (0x32, 0x33):
            self.playing, self.reply = value == 0x33, 7
        elif value == 0x2A:
            self.volume, self.reply = self.parameter, self.volume
        elif value == 0x65:
            assert self.module, "модуля нет"
            self.playing, self.place, self.reply = True, (self.parameter, *self.place[1:]), 7
        elif value == 0x66:
            speed, tempo = (self.parameter, self.place[2]) if self.parameter < 32 else (self.place[1], self.parameter)
            self.place = self.place[0], speed, tempo
        if value in (0x31, 0x32, 0x33, 0x2A, 0x65, 0x66, 0xF3):
            self.history.append((self.now(), self.playing, self.volume, self.place))

    def put(self, value: int) -> None:
        if self.stream:
            super().put(value)
        else:
            self.parameter = value


class SoundEvo(EvoOs):
    """Evo с набором карт: cards(…) — какие стоят. AY есть всегда, TurboSound — вторая."""

    def cards(self, which: int = AY, turbo: bool = False, wake: float = 0, absent: int | None = 0xFF) -> None:
        """absent — что читается из AY, когда выбран регистр, которого у неё нет: число, а None — регистр с тем же
        младшим полубайтом: так делают некоторые AY в ПЛИС, и пишут они туда же."""
        self.which, self.turbo, self.absent = which, turbo or bool(which & FM), absent
        self.chips = [bytearray(256) for _ in range(8)]     # регистры; у TurboSound FM — и часть AY
        self.keys = [[0, 0, 0], [0, 0, 0]]                  # YM2203: включённые ноты
        self.ay_select, self.ay_reg, self.fm_mode = 0, 0, False
        self.opl_reg = [0, 0, 0]
        self.timer: list[int | None] = [None, None, None]   # когда сработает: YM2203 0 и 1, OPL4
        self.flags = [3 if which & FM else 0] * 2 + [0xE0]  # после включения флаги могут быть любыми
        self.wave_ram = bytearray(1 << 22)
        self.fm = 0 if which & FM else None
        self.opl = 0 if which & (OPL4 | OPL3) else None
        self.gs = ModCard(self.time, wake) if which & GS else None

    # --- запись ---

    def _sound_out(self, port: int, value: int) -> None:
        super()._sound_out(port, value)
        if port == AY_REG:
            if self.turbo and value >= (0xF0 if self.which & MULTI else 0xF8 if self.which & FM else 0xFE):
                self.ay_select = ~value & 1
                self.fm_mode = not value & 6
            else:
                self.ay_reg = value
        elif port == AY_DATA:
            self._ay_out(value)
        elif port in (SAA_REG, SAA_DATA) and self.which & SAA:
            assert self.sound_select() == 0xF6, "SAA1099 не выбрана"
            if port == SAA_REG:
                self.saa_reg = value
            else:
                self.chips[SAA1][self.saa_reg] = value
        elif self.opl is not None and port in (0xC4, 0xC6, 0x7E):
            self.opl_reg[(0xC4, 0xC6, 0x7E).index(port)] = value
        elif self.opl is not None and port in (0xC5, 0xC7, 0x7F):
            self._opl_out((0xC5, 0xC7, 0x7F).index(port), value)

    def sound_select(self) -> int:
        """Последнее число F0…FF, записанное в FFFD: оно выбирает микросхему."""
        return next(v for _, p, v in reversed(self.sound) if p == AY_REG and v >= 0xF0)

    def _ay_out(self, value: int) -> None:
        reg = self.ay_reg
        chip = self.ay_select + (FM0 if self.which & FM else AY0)
        if reg >= 0x10 and not self.fm_mode:                # у AY таких регистров нет
            if self.absent is None:
                self.chips[chip][reg & 15] = value
            return
        self.chips[chip][reg] = value
        if reg == 0x28 and value & 3 != 3:
            self.keys[self.ay_select][value & 3] = value >> 4
        if reg == 0x27:
            count = self.chips[chip][0x24] << 2 | self.chips[chip][0x25] & 3
            self.flags[self.ay_select] &= ~(value >> 4 & 3)
            self.timer[self.ay_select] = self.time() + (1024 - count) * 21 * MICROSECOND if value & 5 == 5 else None

    def _opl_out(self, part: int, value: int) -> None:
        reg = self.opl_reg[part]
        chip = self.chips[OPL0 + part]
        if part == 1 and reg != 5 and not self.chips[OPL1][5] & 1:
            return                                          # без режима OPL3 второго банка нет
        if part == 2:
            if not self.which & OPL4:
                return                                      # волновой части нет: запись уходит в никуда
            if not self.chips[OPL1][5] & 2:
                assert reg != 6, "звуки OPL4 загружают не в её режиме"
                return
            if reg == 6:
                assert chip[2] & 1, "в память OPL4 пишут без доступа к ней"
                at = (chip[3] & 0x3F) << 16 | chip[4] << 8 | chip[5]
                assert at >= 0x200000, "в ПЗУ OPL4 писать нельзя"
                self.wave_ram[at] = value
                chip[3:6] = (at + 1).to_bytes(3, "big")
                return
        chip[reg] = value
        if part == 0 and reg == 4:
            if value & 0x80:
                self.flags[2] = 0
            else:
                period = (256 - chip[2]) * 81 * MICROSECOND
                self.timer[2] = self.time() + period if value & 0x41 == 0x01 else None

    # --- чтение ---

    def _flags(self, which: int, raised: int) -> int:
        if self.timer[which] is not None and self.time() >= self.timer[which]:
            self.flags[which] |= raised
        return self.flags[which]

    def read_port(self, port: int) -> int:
        low = port & 0xFF
        if port == AY_REG:
            if self.fm_mode:
                return super().read_port(port) | self._flags(self.ay_select, 1)
            chip = self.ay_select + (FM0 if self.which & FM else AY0)
            return self.absent if self.ay_reg >= 0x10 and self.absent is not None else self.chips[chip][self.ay_reg & 15]
        if low == 0xC4 and self.opl is not None:
            return super().read_port(port) | self._flags(2, 0xC0)
        if low == 0x7F and self.which & OPL4:
            if not self.chips[OPL1][5] & 2:
                return 0xFF
            return self.chips[WAVE][self.opl_reg[2]] & 0x1F | 0x20 if self.opl_reg[2] == 2 else self.chips[WAVE][self.opl_reg[2]]
        return super().read_port(port)

    # --- что звучит ---

    def heard(self) -> dict:
        """Громкости и ноты: на паузе всё должно быть нулём, после неё — прежним."""
        c = self.chips
        return {"ay": [bytes(c[i][8:11]) for i in (AY0, AY1, FM0, FM1)], "fm": [list(k) for k in self.keys],
                "saa": bytes(c[SAA1][0:6]) + bytes([c[SAA1][0x1C]]), "opl": [bytes(c[i][0xB0:0xB9]) for i in (OPL0, OPL1)],
                "drums": c[OPL0][0xBD], "waves": bytes(c[WAVE][0x68:0x80])}


def decode(journal: list, start: int = 0) -> list[tuple[int, int, int, int]]:
    """Журнал портов — в записи регистров: (время, микросхема, регистр, значение). Состояние — с самого начала."""
    select, reg, out = 0xFF, {}, []
    for index, (time, port, value) in enumerate(journal):
        if port == AY_REG and value >= 0xF0:
            select = value
        elif port in (AY_REG, SAA_REG, 0xC4, 0xC6, 0x7E):
            reg[port] = value
        elif port in (AY_DATA, SAA_DATA, 0xC5, 0xC7, 0x7F):
            if port == AY_DATA:
                chip = {0xFF: AY0, 0xFE: AY1, 0xF9: FM0, 0xF8: FM1}[select]
            else:
                chip = {SAA_DATA: SAA1, 0xC5: OPL0, 0xC7: OPL1, 0x7F: WAVE}[port]
            if index >= start:
                out.append((time, chip, reg[{AY_DATA: AY_REG, SAA_DATA: SAA_REG}.get(port, port - 1)], value))
    return out
