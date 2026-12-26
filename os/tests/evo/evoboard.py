"""Службы Evo на настоящей плате S31, а компьютер Evo — в эмуляторе на ПК.

Вся цепочка: TS-BIOS с карты FAT32 запускает boot.$C, тот — /ZIFI/OS.SPG, плата работает с дисками Evo, вводом, часами
и звуком, а в конце отдаёт Evo настоящему WC из /WC/BOOT.$C.

Программа OS.SPG работает в эмуляторе Z80. Её обмены по SPI уходят по USB мосту на плате (modules/evobridge), и тот
повторяет их на настоящей линии вторым контроллером SPI. Провода между выводами не нужны.

  tools/app.ps1 "tests/programs/Test app"
  tools/build.ps1 -Extra tests/evo/modules -Without console,tang,tangdisk,evogame -Board <плата> -Flash
  python evoboard.py [--port COM15] [--log файл] [--lose 0.05] [--noise 0.00001] [--garbage 1000]

--lose — доля команд «конец блока», которые не дойдут до платы, --noise — доля испорченных байтов. --garbage — сколько
случайных обменов проскочит по линии, пока Evo включается: плата обязана остаться на связи.
"""
import argparse
import datetime
import random
import re
import struct
import sys
import time
from pathlib import Path

sys.path.append(str(Path(__file__).resolve().parents[1] / "files"))

import bench                                                                            # noqa: E402,F401
import images                                                                           # noqa: E402
import serial
from bench import SECOND, Evo
from machine import NEMO_M, SD1, EvoTest, base
from sound_model import AY, AY0, decode
from spi_link_model import CMD_RD_DONE, CMD_RDBUF, CMD_RDDMA, CMD_WR_DONE, SlaveHd

MARK, WANT, AGAIN = 0xB7, 1, 2
BLOCK = 513                                             # столько байтов блока читает DMA Evo: 512 и один следом


class Board:
    """Плата на USB: обмены для моста и журнал ОС вперемешку."""

    def __init__(self, port: str, log: Path) -> None:
        self.port, self.log = port, open(log, "w", encoding="utf-8", newline="\n")
        self.link = None
        self.raw = bytearray()                          # ответ моста: байты F8…FF, по три бита в каждом
        self.line = bytearray()
        self.lines: list[str] = []
        self.number = self.turns = self.again = 0

    def restart(self) -> None:
        self._open()
        for pressed in (True, False):                   # линия RTS моста USB — кнопка RESET
            self.link.rts = pressed
            self.link.dtr = False
            time.sleep(0.1)
        self.link.close()
        end = time.time() + 10
        while not any("Evo line" in line for line in self.lines):
            assert time.time() < end, f"плата молчит: {self.lines[-5:]}"
            try:
                self._open() if not self.link.is_open else None
                self.read_log()
            except (OSError, serial.SerialException):   # при сбросе USB платы ненадолго пропадает
                self.link.close()
            time.sleep(0.02)
        end = time.time() + 8                           # модулей много, мост поднимается не первым
        while not any("[evobridge] 0.1.0 started" in line for line in self.lines) and time.time() < end:
            time.sleep(0.02)
            self.read_log()
        try:                                            # строка о мосте теряется, если журнал в этот миг занимал USB: спросить сам мост
            self.transact(bytes([CMD_RDBUF, 60, 0]) + b"\xFF" * 4, True)
            return
        except AssertionError:
            pass
        assert any("[evobridge] 0.1.0 started" in line for line in self.lines), "моста на плате нет:\n" + "\n".join(self.lines[-20:])

    def _open(self) -> None:
        self.link = serial.Serial()
        self.link.port, self.link.timeout, self.link.dtr, self.link.rts = self.port, 0, False, False
        self.link.write_timeout = 3
        self.link.open()

    BRIDGE, OCTAL = bytes(range(0xF8, 0x100)), bytes(range(0xF8)) + b"01234567"

    def _sort(self, data: bytes) -> None:
        """Разделить пришедшее: ответ моста и текст журнала."""
        self.line += data.translate(None, self.BRIDGE)
        self.raw += data.translate(self.OCTAL, bytes(range(0xF8)))
        while b"\n" in self.line:
            line, _, self.line = self.line.partition(b"\n")
            text = line.decode("utf-8", "replace").strip("\r")
            self.lines.append(text)
            self.log.write(text + "\n")
            self.log.flush()

    def read_log(self) -> None:
        self._sort(self.link.read(65536))

    def transact(self, data: bytes, want: bool) -> bytes:
        """Один обмен SPI. Ответа не просят — и не ждут: он уйдёт вслед за остальными."""
        self.number = self.number % 255 + 1
        self.turns += 1
        request = bytes([MARK, self.number, WANT if want else 0]) + struct.pack("<H", len(data)) + data + bytes([sum(data) & 0xFF])
        self.link.write(request)
        if not want:
            return b""
        size = len(data) + 5
        symbols = (size * 8 + 2) // 3
        end, tries = time.time() + 0.2, 0
        self.raw.clear()
        while True:
            self.read_log()
            if len(self.raw) >= symbols:
                answer = (int(self.raw[:symbols], 8) >> symbols * 3 - size * 8).to_bytes(size, "big")
                if answer[0] == MARK and answer[1] == (self.number - 2) % 255 + 1 and tries < 10:   # прошлый ответ: этой просьбы мост не слышал
                    tries += 1
                    self.again += 1
                    self.raw.clear()
                    self.link.write(request)
                    end = time.time() + 0.2
                    continue
                assert answer[:4] == bytes([MARK, self.number]) + struct.pack("<H", len(data)), f"мост ответил не то: {answer[:8].hex(' ')}"
                assert sum(answer[4:-1]) & 0xFF == answer[-1], "ответ моста испорчен"
                return answer[4:-1]
            if time.time() > end:
                tries += 1
                self.again += 1
                assert tries < 10, f"мост молчит, журнал: {self.lines[-5:]}"
                self.raw.clear()
                self.link.write(bytes([MARK, self.number, AGAIN, 0, 0, 0]))
                end = time.time() + 0.2


class BoardWire(SlaveHd):
    """Вместо модели контроллера — плата. Ведущий обменивается по байту, а на плату идёт транзакция целиком."""

    def __init__(self, board: Board, evo: Evo, lose: float, noise: float) -> None:
        super().__init__()
        self.lose, self.noise, self.random = lose, noise, random.Random(3)
        self.lost = self.spoiled = 0
        self.board, self.evo = board, evo
        self.mosi, self.miso = bytearray(), b""
        self.sent = False
        self.start_time, self.start_evo = time.time(), evo.time()
        self.lag = 0.0

    def pace(self) -> None:
        """Время Evo не должно обгонять время платы: иначе она не успеет ответить."""
        ahead = (self.evo.time() - self.start_evo) / SECOND - (time.time() - self.start_time)
        if ahead > 0.001:
            time.sleep(ahead)
        self.lag = max(self.lag, -ahead)
        if ahead < -0.25:                               # эмулятор медленнее: не догонять рывком
            self.start_time, self.start_evo = time.time(), self.evo.time()

    def select(self, active: bool) -> None:
        if active and not self.selected:
            self.mosi.clear()
            self.miso, self.sent, self.phase = b"", False, 0
        if not active and self.selected and self.phase and not self.sent:
            if self.command in (CMD_WR_DONE, CMD_RD_DONE) and self.random.random() < self.lose:
                self.lost += 1
            else:
                self.board.transact(self.spoil(bytes(self.mosi + self.dma_rx)), False)
            self.dma_rx.clear()
        self.selected = active

    def spoil(self, data: bytes) -> bytes:
        """Помеха на линии. Команду и адрес не портит: это другая беда, от неё — суммы канала."""
        if not self.noise or self.random.random() >= self.noise * len(data) or len(data) < 4:
            return data
        self.spoiled += 1
        at = self.random.randrange(3, len(data))
        return data[:at] + bytes([data[at] ^ 1 << self.random.randrange(8)]) + data[at + 1:]

    def exchange(self, mosi: int) -> int:
        if not self.selected:
            return 0xFF
        phase, self.phase = self.phase, self.phase + 1
        if phase == 0:
            self.command = mosi
        if phase < 3 or self.command not in (CMD_RDBUF, CMD_RDDMA):
            self.mosi.append(mosi)
            return self.idle
        if not self.sent:                               # чтение: что прочтут, известно заранее
            size = BLOCK if self.command == CMD_RDDMA else 64 - self.mosi[1]
            self.pace()
            self.miso, self.sent = self.spoil(self.board.transact(bytes(self.mosi) + bytes([0xFF]) * size, True))[3:], True
        return self.miso[phase - 3] if phase - 3 < len(self.miso) else 0


def garbage(board: Board, count: int) -> None:
    """Помехи: случайные команды, и среди них — та, после которой контроллер SPI ждёт четыре провода вместо одного."""
    numbers = random.Random(5)
    for _ in range(count):
        board.transact(bytes([numbers.choice((1, 1, 2, 3, 4, 6, 7, 8, numbers.randrange(256)))]) + numbers.randbytes(numbers.randrange(40)), False)
    board.transact(b"\x06\x00\x00\x00", False)
    time.sleep(0.1)
    state = board.transact(bytes([CMD_RDBUF, 60, 0]) + b"\xFF" * 4, True)[3:]
    print(f"помех {count}, слово состояния после них {state.hex(' ')}")
    assert state[0] in (0x5A, 0xA5) and state[1] == 0xD7, "после помех плату не узнать"


def press(e: Evo, codes: bytes) -> None:
    e.ps2 += codes


def pattern(sector: int, seed: int) -> bytes:
    return struct.pack("<128I", *((sector * 0x9E3779B1 + k * 0x85EBCA6B + seed) & 0xFFFFFFFF for k in range(128)))


START, FIRST_COMMAND = 2048, 0x6011                     # начало раздела на обоих дисках; первая команда WC


class Computer(EvoTest, base.ChainTest):
    def runTest(self) -> None:
        pass

    def fill(self, e) -> None:
        """Диски: на карте SD — FAT32 с ОС и WC, на IDE — exFAT. Файлы — кусками вразброс."""
        big = b"".join(pattern(i, 3) for i in range(256))
        check = {"Проверка": {"Большой файл.bin": big, "Лишний.txt": b"!" * 3000}}
        card = {"BOOT.$C": self.boot, "ZIFI": {"OS.SPG": self.spg_file}, "WC": {"BOOT.$C": self.wc, "WC.INI": b";"}, **check}
        app = {str(path.relative_to(self.app)): path.read_bytes() for path in self.app.rglob("*") if path.is_file()}
        assert set(app) == {"program.elf", "res\\text.txt"}, f"приложение собирает tools/app.ps1: {self.app}"
        card["GAMES"] = {"Test app.app": {"program.elf": app["program.elf"], "res": {"text.txt": app["res\\text.txt"]}}}
        for number, kind, volume in ((SD1, 0x0C, images.make("fat32", card, scatter=3, label="EVO")), (NEMO_M, 7, images.make("exfat", check, scatter=4, label="Диск IDE"))):
            table = images.mbr(START, [(kind, START, b"")])
            struct.pack_into("<I", table, 446 + 12, len(volume) // 512)
            blocks = e.disk[number]
            blocks.data[0] = bytes(table[:512])
            for at in range(0, len(volume), 512):
                blocks.data[START + at // 512] = volume[at:at + 512]
            blocks.volume = len(volume) // 512
            for sector in range(500, 564):
                blocks.data[sector] = pattern(sector, 0)

    def left_on(self, e, number: int):
        """Том после работы платы — независимая проверка."""
        blocks = e.disk[number]
        return images.check(b"".join(blocks.data[START + i] for i in range(blocks.volume)))


def main() -> int:
    options = argparse.ArgumentParser()
    options.add_argument("--port", default="COM15")
    options.add_argument("--log", default=r"E:\zx\cache\tmp\s31os\evoboard.log")
    options.add_argument("--app", type=Path, default=Path(r"E:\zx\cache\tmp\s31os\apps\Test app.app"))
    options.add_argument("--seconds", type=float, default=150)
    options.add_argument("--lose", type=float, default=0)
    options.add_argument("--noise", type=float, default=0)
    options.add_argument("--garbage", type=int, default=0)
    args = options.parse_args()
    Computer.setUpClass()
    computer = Computer()
    computer.app = args.app
    e = computer.disks(SD1, NEMO_M)
    e.cards(AY, turbo=True)
    e.nvram[:] = base.nvram_for(SD1, 2, 1, 0)
    for cell, value in ((0, 0), (2, 0x34), (4, 0x12), (7, 0x23), (8, 0x12), (9, 0x26), (11, 2)):
        e.nvram[cell] = value                           # 23.12.2026 12:34:00
    for number in (SD1, NEMO_M):
        computer.describe(e, number, 1 << 23, 1000 + number)
    computer.fill(e)
    e.go([0x8000], 400_000_000)                         # TS-BIOS прочитал boot.$C
    bios_left = e.page(5)[0x1C00:0x1FF0]                # системные переменные — от TS-BIOS, до загрузчика
    e.go([computer.os["Connect"]], 400_000_000)         # загрузчик запустил OS.SPG
    print("ПК: TS-BIOS → boot.$C → OS.SPG")
    e.watch_ints = True
    board = Board(args.port, Path(args.log))
    board.restart()
    if args.garbage:
        garbage(board, args.garbage)
    wire = BoardWire(board, e, args.lose, args.noise)
    e.slave = wire

    began, typed, end = time.time(), False, time.time() + args.seconds
    waiting = started = False                           # ждём первую команду WC; дождались
    steps = []                                          # что нажать и сдвинуть: по шагу каждые 60 мс
    done = None                                         # когда плата закончила: после этого ждём WC ещё 10 с
    while time.time() < end and not (done and (started or time.time() > done + 10)):
        if not done and any("=== DONE" in line for line in board.lines):
            done = time.time()
        if started:
            time.sleep(0.002)
        else:
            started = e.advance(e.now + SECOND // 500, (FIRST_COMMAND,) if waiting else ()) is not None
        board.read_log()
        if not waiting and any("=== WC" in line for line in board.lines):
            waiting, e.watch_ints = True, False         # прерывания OS.SPG теперь запретит нарочно
            e.machine.set_breakpoint(FIRST_COMMAND)
            outs = {port: list(values) for port, values in e.outs.items()}
        if not typed and any("=== ввод" in line for line in board.lines):
            typed, at = True, e.now
            steps = [lambda k=k: press(e, k) for k in (b"\x1C\xF0\x1C", b"\x12\x32\xF0\x32\xF0\x12", b"\x14\x12\xF0\x12\xF0\x14", b"\x21\x21\xF0\x21")]
            steps += [lambda: e.mouse.__setitem__(slice(None), [0xFF, 100, 100])] * 2
            steps += [lambda x=x: e.mouse.__setitem__(slice(None), [0xFF, 100 + x, 100 + x // 2]) for x in range(2, 42, 2)]
            steps += [lambda: setattr(e, "joystick", 0x10), lambda: setattr(e, "joystick", 0x00), lambda: press(e, b"\x76\xF0\x76")]
        if steps and e.now >= at:
            steps.pop(0)()
            at = e.now + SECOND * 6 // 100
    text = "\n".join(board.lines)
    for line in board.lines:
        print(line)

    problems = []

    def expect(ok: bool, what: str) -> None:
        print(("ПК: верно   " if ok else "ПК: ОШИБКА  ") + what)
        if not ok:
            problems.append(what)
    expect("=== DONE" in text and "ОШИБКА" not in text, "программа на плате прошла до конца без ошибок")
    for disk in (SD1, NEMO_M):
        expect(all(e.disk[disk].data.get(1500 + i) == pattern(1500 + i, 7) for i in range(64)), f"диск {disk}: на нём то, что записала плата")
        report = computer.left_on(e, disk)
        expect(not report.errors and not report.lost, f"диск {disk}: том {report.kind} цел {report.errors[:3]} {report.lost or ''}")
        found = report.files()
        ready = {path for path in found if not path.upper().startswith(("/BOOT", "/ZIFI", "/WC", "/GAMES"))}
        wanted = {"/Проверка/Большой файл.bin", "/Новая папка/Готово.bin"} | ({"/Не закрыт.txt", "/Ссылка"} if disk == SD1 else set())
        expect(ready == wanted, f"диск {disk}: файлы на месте {sorted(ready ^ wanted)}")
        expect(found.get("/Новая папка/Готово.bin") == b"".join(pattern(i, 5) for i in range(128)), f"диск {disk}: записанный файл верен")
        expect(found.get("/Не закрыт.txt", b"") == ("/evo/Не закрыт.txt".encode() if disk == SD1 else b""), f"диск {disk}: незакрытый файл сохранён")
    found = computer.left_on(e, SD1).files()
    expect(found.get("/GAMES/data/Test app/count") == b"\x02", "приложение с карты Evo запускалось дважды и помнит об этом")
    expect(found.get("/Ссылка", b"").startswith(b"XSym\n0018\n"), "ссылка на диске — такая же, как у Mac и Linux")
    expect(started, "Evo дошла до первой команды WC")
    if started:
        sample = computer.from_bios(SD1, 2, 1, 0)       # тот же WC, запущенный прямо из TS-BIOS
        expect(computer.state(e) == computer.state(sample) and not e.machine.iff1, "регистры, окна и порты — как у WC из TS-BIOS")
        expect(all(getattr(e, name) == getattr(sample, name) for name in ("hsint", "vsint", "intmask")), "прерывания — как у WC из TS-BIOS")
        expect(all(e.outs.get(port, [None])[-1] == outs.get(port, [None])[-1] for port in (0x15AF, 0x02AF, 0x03AF, 0x04AF, 0x05AF, 0x07AF, 0x0FAF)), "палитру и сдвиги экрана не трогали")
        e.sync()
        first, length = struct.unpack_from("<HH", computer.wc, 9)
        memory = b"".join(e.page(p) for p in (5, 2, 0))[first - 0x4000:first - 0x4000 + length]
        expect(memory == computer.wc[17:17 + length], f"в памяти Evo — WC, байт в байт: {length}")
        expect(e.page(5)[0x1C00:0x1FF0] == bios_left, "системные переменные — как после TS-BIOS")
    hour = re.search(r"время (\d{6,})", text)
    wanted = datetime.datetime(2026, 12, 23, 12, 34, tzinfo=datetime.timezone.utc).timestamp()
    expect(bool(hour) and wanted <= int(hour[1]) <= wanted + 60, "время — то, что в часах Evo")
    keys = re.findall(r"клавиша (\d+) ?(нажата|отпущена)( повтор)? ?знак ?(\d+)", text)
    expect("".join(chr(int(s)) for _, n, _, s in keys if int(s) and n == "нажата") == "aBсс", f"клавиши: {[(k, n, chr(int(s)) if int(s) else '') for k, n, _, s in keys]}")
    mouse = re.findall(r"мышь (-?\d+) (-?\d+)", text)
    expect(bool(mouse) and mouse[-1] == ("40", "-20"), f"мышь: {mouse[-1:]}")
    expect(re.findall(r"джойстик (\d+)", text) == ["16", "0"], "джойстик")
    notes = [v for _, c, r, v in decode(e.sound, 0) if (c, r) == (AY0, 0)]
    song = list(range(1, 151))                          # до и после неё служба сбрасывает микросхему
    expect(any(notes[i:i + 150] == song for i in range(len(notes))), f"в микросхему AY пришла вся песня: записей {len(notes)}")
    print(f"не дошло концов блоков {wire.lost}, испорчено посылок {wire.spoiled}")
    print(f"обменов {board.turns}, переспрошено у моста {board.again}, время Evo {e.now / SECOND:.1f} с, настоящее {time.time() - began:.1f} с, отставание до {wire.lag:.2f} с")
    return bool(problems)


if __name__ == "__main__":
    sys.exit(main())
