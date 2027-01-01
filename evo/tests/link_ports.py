"""Порты линии SPI со стороны Evo и «прошивка» за ними. Общие для всех моделей Evo; взято из проверок VDAC4."""
from __future__ import annotations

from spi_link_model import RAW_PART, SD_WINDOW, STATE_ADDR, EspSide, LinkCore, SlaveHd, SpiPorts

def frame(command: int, payload: bytes = b"") -> bytes:
    """Кадр ESP -> Z80: [5A][CMD][LEN_L][LEN_H][DATA][XOR]."""
    check = command ^ (len(payload) & 0xFF) ^ (len(payload) >> 8)
    for byte in payload:
        check ^= byte
    return bytes([0x5A, command]) + len(payload).to_bytes(2, "little") + payload + bytes([check])


def take_frames(stream: bytearray) -> list[tuple[int, bytes]]:
    """Забрать из потока целые кадры [5A][CMD][LEN_L][LEN_H][DATA][XOR]."""
    frames = []
    while len(stream) >= 5:
        if stream[0] == 0xA6:
            command = stream[1]
            length = int.from_bytes(stream[2:4], 'little')
            assert 0 < length <= (SD_WINDOW if command == 0x4B else RAW_PART) + 8
            if len(stream) < 4+length: break
            frames.append((command,bytes(stream[4:4+length])))
            del stream[:4+length]
            continue
        assert stream[0] == 0x5A, "кадр должен начинаться с SYNC"
        length = stream[2] | stream[3] << 8
        if len(stream) < 5 + length:
            break
        check = 0
        for byte in stream[1:4 + length]:
            check ^= byte
        assert stream[4 + length] == check, "контрольная сумма кадра"
        frames.append((stream[1], bytes(stream[4:4 + length])))
        del stream[:5 + length]
    return frames


class SpiLinkMixin:
    """Порты #57/#77 и «прошивка» за ними вместо портов ZiFi."""

    # Плагин WC: страницу ОЗУ окна #8000 он узнаёт у WC (ячейка #6002).
    WC_PAGE2, PLUGIN_PAGE = 0x6002, 0x21

    def attach_link(self, core: LinkCore | None = None) -> None:
        self.slave = SlaveHd()
        self.link = EspSide(self.slave, core)
        self.ports = SpiPorts(self.slave)
        self.ports.memory = self.memory
        if self.PLUGIN_PAGE is not None:
            self.memory[self.WC_PAGE2] = self.PLUGIN_PAGE
            self.ports.windows[self.PLUGIN_PAGE] = 0x8000
        # Очереди стенда — те же объекты, что у «приложения прошивки»: тесты
        # кладут кадры в rx и читают отправленное из tx, как на стенде UART.
        self.link.rx = self.rx
        self.link.tx = self.tx
        self.app = None                 # обработчик кадров: (команда, данные) -> ответные байты
        self._app_stream = bytearray()
        self.slave.on_read = self._read_started
        self.slave.on_written = self._written

    def revive(self) -> None:
        """ESP перезапустилась: буфер и очереди новые."""
        cfg_writes = self.ports.cfg_writes
        self.attach_link()
        self.ports.cfg_writes = cfg_writes

    def _run_app(self) -> None:
        if self.app is None:
            return
        self.link.pump()
        self._app_stream += self.tx
        self.tx.clear()
        for command, payload in take_frames(self._app_stream):
            self.rx += self.app(command, payload)
        self.link.pump()

    def _written(self) -> None:
        self.link._written()
        self._run_app()

    def _read_started(self, address: int) -> None:
        if address == STATE_ADDR:
            # Чтение байта состояния — тот же «опрос очереди», что чтение
            # счётчика приёма у UART: на нём стенд считает опросы и даёт слово ESP.
            self.rx_polls += 1
            if self.esp is not None:
                self.esp(self)
        self._run_app()
        self.link._read_started(address)

    def port_in(self, port: int) -> int:
        value = self.ports.read(port)
        if value is not None:
            return value
        if port & 0xFF == 0xEF:
            raise AssertionError(f"сборка для VDAC4 читает порт ZiFi #{port:04X}")
        return 0xFF

    def port_out(self, port: int, value: int) -> None:
        if not self.ports.write(port, value) and port & 0xFF == 0xEF:
            raise AssertionError(f"сборка для VDAC4 пишет в порт ZiFi #{port:04X}")
