"""Стенд служб Evo на ПК: код модулей ОС против настоящей программы OS.SPG в эмуляторе Z80.

Служба evo — на Rust, её канал и приказы собирает Cargo (link/); evodisk, evosound и evoinput — на C++, их собирает MSVC
(bench.cpp). Обе библиотеки вызываются отсюда. Пока приказ ждёт ответа Evo, Python двигает время Evo: OS.SPG работает и ходит
в буфер контроллера SPI (Wire), а канал службы evo на это отвечает.

Модели компьютера Evo, его дисков и звуковых карт — в ../../../evo/tests, контроллера SPI — там же.
"""
import ctypes as ct
import hashlib
import os
import random
import struct
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
OS_ROOT = HERE.parents[1]
BOARD = OS_ROOT.parent
sys.path[:0] = [str(HERE), str(HERE.parent / "host"), str(OS_ROOT / "tools"), str(BOARD / "evo" / "tests")]

import host                                                                             # noqa: E402
import rust_abi                                                                         # noqa: E402
from os_model import SECOND                                                             # noqa: E402
from sound_model import SoundEvo                                                        # noqa: E402
from spi_link_model import CMD_RD_DONE, CMD_RDBUF, CMD_RDDMA, CMD_WR_DONE, CMD_WRBUF, CMD_WRDMA, SlaveHd  # noqa: E402
from msvc import find_vcvars, short                                                     # noqa: E402

MODULES = Path(os.environ.get("OS_MODULES", OS_ROOT / "modules"))                       # другой путь — проверка порчей
BUILD = Path(os.environ.get("OS_BENCH_DIR", r"E:\zx\cache\tmp\s31os\bench"))
SOURCES = ("common/orders", "evodisk/disk", "evosound/cards", "evosound/gs", "evosound/level", "evosound/module", "evosound/music",
           "evosound/records", "evosound/song", "evoinput/decode")
OK, TIMEOUT, SUM, SESSION, PARAM, READ_ONLY, CHANGED, VERIFY, MEMORY, CLOCK = range(10)
PULL_LOST, WAIT_OVER = 0xD4, 0xD6
MS = SECOND // 1000


def build_link() -> Path:
    """Канал и приказы службы evo."""
    place = Path("tests/evo/link")
    wanted = {place / f.relative_to(HERE / "link"): f.read_bytes() for f in sorted((HERE / "link").rglob("*")) if f.suffix in (".rs", ".toml")}
    wanted.update({Path("modules/evo/src") / f.name: f.read_bytes() for f in sorted((MODULES / "evo/src").glob("*.rs"))})
    wanted[place / "os/src/abi.rs"] = rust_abi.translate(OS_ROOT / "abi").encode()
    return host.cargo_dll("evolink", place, wanted, [])


def build() -> Path:
    """Собрать библиотеку служб на C++. Имя папки — по содержимому исходников, поэтому прежняя сборка не мешает."""
    sources = [MODULES / f"{name}.cpp" for name in SOURCES] + [HERE / "bench.cpp"]
    includes = [OS_ROOT / "abi", *(MODULES / name for name in ("common", "evodisk", "evosound", "evoinput"))]
    digest = hashlib.sha256()
    for path in [*sources, *(h for folder in includes for h in sorted(folder.glob("*.h*"))), Path(__file__)]:
        digest.update(path.read_bytes())
    work = BUILD / digest.hexdigest()[:16]
    dll = work / "bench.dll"
    if dll.is_file():
        return dll
    vcvars = find_vcvars()
    if vcvars is None:
        raise RuntimeError("нет MSVC (vcvars64.bat)")
    stage = work.with_name(f"{work.name}_{os.getpid()}")
    stage.mkdir(parents=True, exist_ok=True)
    flags = "/nologo /c /EHsc /O2 /utf-8 /std:c++latest /W3 /D_CRT_SECURE_NO_WARNINGS " + " ".join(f'/I "{short(p)}"' for p in includes)
    lines = ["@echo off", f'set "TMP={stage}"', f'set "TEMP={stage}"', f'call "{short(vcvars)}" >nul 2>nul || exit /b 1']
    for path in sources:
        lines.append(f'cl {flags} "{short(path)}" /Fo:{path.stem}.obj || exit /b 1')
    lines.append(f'link /nologo /DLL /OUT:bench.dll {" ".join(path.stem + ".obj" for path in sources)} || exit /b 1')
    script = stage / "build.bat"
    script.write_text("\r\n".join(lines) + "\r\n", encoding="ascii")
    run = subprocess.run(["cmd.exe", "/c", short(script)], capture_output=True, cwd=short(stage))
    output = (run.stdout + run.stderr).decode("cp866", "replace")
    (stage / "build.log").write_text(output, encoding="utf-8")
    if run.returncode:
        raise RuntimeError(f"стенд не собрался:\n{output}")
    try:
        stage.replace(work)
    except OSError:                                     # такую же успел собрать соседний процесс
        if not dll.is_file():
            raise
    return dll


class Callbacks(ct.Structure):
    BYTES = ct.POINTER(ct.c_uint8)
    _fields_ = [(name, ct.CFUNCTYPE(*types)) for name, types in {
        "millis": (ct.c_uint32,), "wait": (None, ct.c_uint32, ct.c_int), "raised": (None,), "log": (None, ct.c_int, ct.c_char_p),
        "frame_in": (None, ct.c_uint8, BYTES, ct.c_uint32), "frame_out": (None, ct.c_uint8, BYTES, ct.c_uint32),
        "put": (None, ct.c_uint32, BYTES, ct.c_uint32), "send": (ct.c_int, BYTES, ct.c_uint32),
        "listen": (ct.c_int, ct.c_uint32), "take": (None, BYTES, ct.c_uint32), "drop": (ct.c_int, ct.c_int),
        "item": (None, ct.c_int, ct.c_void_p), "input": (None, BYTES, ct.c_uint32), "session": (None,)}.items()]


class Link(ct.Structure):
    """Служба evo для служб на C++: она сама и её функции."""
    _fields_ = [(name, ct.c_void_p) for name in ("self", "order", "read", "write", "store", "state")]


class Library:
    """Обе библиотеки как одна: функции службы evo получают её первым параметром."""

    def __init__(self) -> None:
        self.rest, self.evo = ct.CDLL(str(build())), ct.CDLL(str(build_link()))
        self.rest.disk_model.restype = ct.c_char_p
        for name in ("disk_sectors", "music_put"):
            getattr(self.rest, name).restype = ct.c_uint32
        self.evo.link_new.restype = ct.c_void_p
        self.link = None

    def new(self, calls: Callbacks, boot: int) -> None:
        if self.link is not None:
            self.evo.link_free(self.link)
        self.link = ct.c_void_p(self.evo.link_new(ct.byref(calls), boot))
        functions = (ct.cast(getattr(self.evo, f"agent_{name}"), ct.c_void_p) for name in ("order", "read", "write", "store", "state"))
        self.rest.bench_new(ct.byref(calls), ct.byref(Link(self.link, *functions)))

    def __getattr__(self, name: str):
        if name in ("bench_deliver", "bench_send") or name.startswith(("channel_", "agent_")):
            function = getattr(self.evo, name)
            return lambda *args: function(self.link, *args)
        return getattr(self.rest, name)


_library = None


def library() -> Library:
    global _library
    if _library is None:
        _library = Library()
    return _library


class Received(bytearray):
    """Приём через DMA: пока он не открыт, байты пропадают; больше открытого места не ложится."""
    room = 0

    def append(self, value: int) -> None:
        self += bytes([value])

    def __iadd__(self, data):
        self.extend(data[:max(self.room - len(self), 0)])
        return self


class Wire(SlaveHd):
    """Контроллер SPI у ESP с драйвером evospi над ним. noise — вероятность ошибки в байте на линии."""

    def __init__(self) -> None:
        super().__init__()
        self.dma_rx = Received()
        self.sending = self.listening = False
        self.noise = 0.0
        self.noise_random = random.Random(1)
        self.lose_done = 0.0                            # вероятность потерять команду конца блока
        self.lose_next: list[int] = []                  # потерять ближайшие такие команды
        self.errors = 0
        self.spoil_answers = 0                          # столько ответов канала не дойдут: испорчены, пока Evo не повторит запрос
        self.spoiled = False

    def exchange(self, mosi: int) -> int:
        if self.spoil_answers and self.command == CMD_RDBUF and self.phase == 8 and not self.start and self.buffer[0] == 0x3C:
            self.spoiled = True
            return super().exchange(mosi) ^ 0x10        # первый байт данных или сумма
        if not self.noise or not self.selected:
            return super().exchange(mosi)
        r = self.noise_random
        if r.random() < self.noise:                     # команду линия не портит: это другая проверка
            if self.phase >= 3:
                mosi ^= 1 << r.randrange(8)
                self.errors += 1
        value = super().exchange(mosi)
        if r.random() < self.noise and self.command in (CMD_RDBUF, CMD_RDDMA) and self.phase > 3:
            value ^= 1 << r.randrange(8)
            self.errors += 1
        return value

    def select(self, active: bool) -> None:
        ends = not active and self.selected and self.phase and self.command in (CMD_WR_DONE, CMD_RD_DONE)
        if ends and (self.command in self.lose_next or self.lose_done and self.noise_random.random() < self.lose_done):
            if self.command in self.lose_next:
                self.lose_next.remove(self.command)
            self.command = 0
            self.errors += 1
        if not active and self.selected and self.command == CMD_WRBUF and self.spoiled:
            self.spoiled = False
            self.spoil_answers -= 1
        if not active and self.selected and self.command == CMD_RDDMA:
            self.dma_tx = b""                           # DMA отдал всё: читать снова нечего, пока не выставят
        super().select(active)

    # --- что делает драйвер ---

    def put(self, offset: int, data: bytes) -> None:
        self.buffer[offset + 4:offset + len(data)] = data[4:]
        self.buffer[offset:offset + min(4, len(data))] = data[:4]

    def send(self, block: bytes) -> bool:
        assert not self.sending, "блок выставляют, а прежний ещё не прочитан"
        self.dma_tx, self.sending = block, True
        self.dma_done = [c for c in self.dma_done if c != CMD_RD_DONE]
        return True

    def listen(self, size: int) -> bool:
        assert not self.listening, "приём открывают, а он открыт"
        self.dma_rx.clear()
        self.dma_rx.room, self.listening = size, True
        self.dma_done = [c for c in self.dma_done if c != CMD_WR_DONE]
        return True

    def drop(self, listening: int) -> bool:
        if listening:
            self.listening = False
            self.dma_rx.room = 0
        else:
            self.sending, self.dma_tx = False, b""
        return True

    def ended(self) -> tuple[bool, int]:
        """Кончился ли с прошлого раза приём и сколько принято."""
        sent = self.sending and CMD_RD_DONE in self.dma_done
        got = self.listening and CMD_WR_DONE in self.dma_done
        if sent:
            self.drop(0)
        if got:
            self.drop(1)
        self.dma_done.clear()
        return got, len(self.dma_rx) if got else 0


class Evo(SoundEvo):
    """Компьютер. connect(службы) — на том конце провода код модулей ОС."""

    def connect(self, app) -> None:
        if not isinstance(app, Services):
            super().connect(app)
            return
        self.app = app
        self.plug(Wire())

    def plug(self, wire: Wire) -> None:
        wire.selected = False
        self.slave = wire
        self.app.plug(wire)


class Services:
    """Службы на том конце провода."""

    latency = 0.0001                                    # с: столько проходит от записи Evo до ответа

    def __init__(self, evo: Evo, boot: int = 0x5C) -> None:
        self.dll = library()
        self.evo = evo
        self.wire: Wire | None = None
        self.due: int | None = None                     # когда служба evo увидит записанное в буфер
        self.error: BaseException | None = None
        self.signalled = False
        self.logs: list[str] = []
        self.sent: list[tuple[int, bytes]] = []         # кадры для Evo
        self.got: list[tuple[int, bytes]] = []          # кадры Evo, кроме порций
        self.drop_next = 0                              # столько ближайших приказов пропадёт
        self.mangle = None                              # функция (код, данные) → данные или None: порча кадров Evo
        self.mangle_out = None                          # то же — кадров для Evo
        self.on_wait = None                             # функция: зовётся каждые четверть миллисекунды ожидания
        self.skew = 0
        self.posted: list[tuple] = []                   # что evoinput сказал службе input: (устройство, вид, код, x, y, колесо)
        self.items = b""                                # записи песни, которые ещё не приняты
        guard = self._guard
        self._calls = Callbacks(*(kind(function) for (_, kind), function in zip(Callbacks._fields_, (
            guard(self._millis, 0), guard(self._wait, None), guard(self._raised, None),
            guard(lambda level, text: self.logs.append(text.decode()), None),
            guard(self._frame_in, None), guard(self._frame_out, None),
            guard(lambda offset, data, size: self.wire.put(offset, ct.string_at(data, size)), None),
            guard(lambda data, size: self.wire.send(ct.string_at(data, size)), 0),
            guard(lambda size: self.wire.listen(size), 0),
            guard(lambda to, size: ct.memmove(to, bytes(self.wire.dma_rx[:size]).ljust(size, b"\0"), size) and None, None),
            guard(lambda listening: self.wire.drop(listening), 0),
            guard(self._item, None), self.dll.bench_input, self.dll.bench_session))))
        self.dll.new(self._calls, boot)

    def plug(self, wire: Wire) -> None:
        self.wire, self.due = wire, None
        wire.on_written, wire.on_read = self._written, self._read_started
        self.call("channel_begin")

    # --- окружение служб ---

    def _guard(self, function, default):
        """Ошибку в обратном вызове ctypes проглотил бы: запомнить её и поднять, когда служба вернётся."""
        def call(*args):
            if self.error is not None and function in (self._wait, self._frame_out):
                self.skew += 1000                       # пусть у службы кончится терпение
                return default
            try:
                return function(*args)
            except BaseException as error:              # noqa: BLE001
                self.error = self.error or error
                return default
        return call

    def _millis(self) -> int:
        return (self.evo.time() // MS + self.skew) & 0xFFFFFFFF

    def _raised(self) -> None:
        self.signalled = True

    def _wait(self, ms: int, signal: int) -> None:
        end = self.evo.now + min(ms, 1 << 24) * MS
        while self.evo.now < end and not (signal and self.signalled):
            if self.on_wait is not None:
                self.on_wait()
            self._advance(min(self.evo.now + MS // 4, end))
        if signal:
            self.signalled = False

    def _advance(self, end: int) -> None:
        self._look()
        self.evo.advance(end)
        self._look()

    def _item(self, device: int, data) -> None:
        self.posted.append((device, *struct.unpack("<4xBBHHH", ct.string_at(data, 12))))

    def _written(self) -> None:
        self.due = self.evo.time() + int(self.latency * SECOND)
        self._look()

    def _read_started(self, address: int) -> None:
        self._look()

    def _look(self) -> None:
        """Пора ли потоку обмена заметить, что Evo записала запрос."""
        if self.due is None or self.evo.time() < self.due:
            return
        self.due = None
        got, received = self.wire.ended()
        self.dll.channel_turn(bytes(self.wire.buffer), got, received, self.wire.sending, self.wire.listening)

    # --- кадры между каналом и службой ---

    def _frame_in(self, code: int, data, size: int) -> None:
        payload = ct.string_at(data, size) if size else b""
        if self.mangle is not None:
            payload = self.mangle(code, payload)
            if payload is None:
                return
        if code != 0x4B:
            self.got.append((code, payload))
        self.dll.bench_deliver(code, payload, len(payload))

    def _frame_out(self, code: int, data, size: int) -> None:
        payload = ct.string_at(data, size) if size else b""
        self.sent.append((code, payload))
        if self.mangle_out is not None:
            payload = self.mangle_out(code, payload)
            if payload is None:
                return
        if code >= 0xCA and self.drop_next:
            self.drop_next -= 1
            return
        assert self.dll.bench_send(code, payload, len(payload)), "очередь канала полна"

    def deliver(self, code: int, payload: bytes) -> None:
        """Кадр как будто от Evo."""
        self.call("bench_deliver", code, payload, len(payload))

    # --- вызовы ---

    def call(self, name: str, *args):
        """Функция службы. Ошибка, случившаяся на стороне Evo, поднимается здесь."""
        result = getattr(self.dll, name)(*args)
        self._raise()
        return result

    def _raise(self) -> None:
        if self.error is not None:
            error, self.error = self.error, None
            raise error

    def run(self, seconds: float) -> None:
        """Время идёт, службы только отвечают Evo."""
        end = self.evo.now + int(seconds * SECOND)
        while self.evo.now < end:
            self._advance(min(self.evo.now + MS, end))
            self._raise()

    def _numbers(self, name: str, *keys: str) -> dict:
        out = (ct.c_uint32 * len(keys))()
        self.call(name, out)
        return dict(zip(keys, out))

    def state(self) -> dict:
        return self._numbers("agent_state", "session", "boot", "version", "age")

    @property
    def session(self) -> int:
        return self.state()["session"]

    def order(self, code: int, data: bytes = b"") -> tuple[int, bytes]:
        answer, got = ct.create_string_buffer(1024), ct.c_uint32()
        result = self.call("agent_order", code, data, len(data), answer, 1024, ct.byref(got), 0)
        return result, answer.raw[:got.value]

    def read(self, device: int, sector: int, count: int) -> tuple[int, bytes]:
        data = ct.create_string_buffer(count * 512 or 1)
        return self.call("agent_read", device, sector, count, data, 0), data.raw[:count * 512]

    def write(self, device: int, sector: int, data: bytes, session: int = 0) -> int:
        return self.call("agent_write", device, sector, len(data) // 512, data, session)

    def store(self, device: int, sector: int, data: bytes, session: int = 0) -> int:
        """Записать и сверить."""
        return self.call("agent_store", device, sector, len(data) // 512, data, session)

    def stats(self) -> dict:
        return self._numbers("agent_stats", "orders", "repeats", "timeouts", "bad_sums", "stale")

    def channel(self) -> dict:
        return self._numbers("channel_stats", "turns", "repeats", "bad", "blocks", "bad_blocks", "gave_up", "portions",
                             "bad_portions", "lost_ends", "lost_frames")

    def disk_read(self, sector: int, count: int, direct: bool = False, fast_read: bool = False) -> tuple[int, bytes]:
        data = ct.create_string_buffer(count * 512 or 1)
        return self.call("disk_fast_read" if fast_read else "disk_direct" if direct else "disk_get", sector, count, data), data.raw[:count * 512]

    def disk_smart(self) -> tuple[int, tuple]:
        data = ct.create_string_buffer(12 + 512 * 2)
        return self.call("disk_smart", data), struct.unpack("<3I512s512s", data.raw)

    def disk_write(self, sector: int, data: bytes) -> int:
        return self.call("disk_put", sector, len(data) // 512, data)

    def disk_stats(self) -> dict:
        return self._numbers("disk_stats", "read_orders", "read_sectors", "hits", "write_orders", "write_sectors", "rewrites",
                             "retries", "errors", "last")

    def cells(self, *cells: int) -> tuple[int, bytes]:
        out = (ct.c_uint8 * len(cells))()
        return self.call("cells_get", bytes(cells), len(cells), out), bytes(out)

    def set_cells(self, *pairs: int) -> int:
        return self.call("cells_set", bytes(pairs), len(pairs) // 2)

    # --- звук ---

    def cards(self) -> tuple[int, int, int, int, int, int]:
        """(итог, карты, микросхем AY, страниц General Sound, карты, которых не видно, карты, для которых OS.SPG стара)."""
        out = (ct.c_uint8 * 5)()
        return self.call("cards_find", out), *out

    def music_open(self, steps: list, cards: int, rate: int = 50, period: int = 1, ram: bytes = b"", address: int = 0x200000) -> int:
        """steps — [(сколько ждать, [(микросхема, регистр, значение), …]), …]; последний ждёт 0."""
        result = self.call("music_open", cards, rate, period)
        if result == OK and ram:
            result = self.call("music_memory", address, ram, len(ram))
        if result == OK:
            self.items = pack_items(steps)
            self.music_feed()
        return result

    def music_feed(self) -> None:
        """Отдать столько записей, сколько берут, — как это делает задержанная SOUND_PUT."""
        while self.items:
            part = self.items[:1024]
            taken = self.call("music_put", part, len(part) // 4)
            self.items = self.items[taken * 4:]
            if taken < len(part) // 4:
                break

    def music_pump(self) -> int:
        result = self.call("music_pump")
        self.music_feed()
        return result

    def music(self) -> dict:
        return self._numbers("music_view", "state", "error", "position", "missed", "room")

    # --- ввод ---

    def events(self) -> list[dict]:
        """Что evoinput сказал службе input с прошлого раза."""
        taken, self.posted = self.posted, []
        return [item(*one) for one in taken]


def signed(value: int) -> int:
    return (value & 0xFFFF) - (value & 0x8000) * 2


def item(device: int, kind: int, code: int, x: int, y: int, wheel: int) -> dict:
    """Сообщение источника (input_item из abi/input.h). Устройства: 0 — клавиатура, 1 — мышь, 2 — джойстик."""
    if kind == 0:
        return {"kind": "released", "device": device}
    if kind == 1:
        return {"kind": "key", "device": device, "key": code, "pressed": bool(x)}
    return {"kind": ("mouse", "joystick")[kind - 2], "device": device, "buttons": code, "x": signed(x), "y": signed(y), "wheel": signed(wheel)}


def pack_items(steps: list) -> bytes:
    out = bytearray()
    for units, writes in steps:
        out += b"".join(bytes((*w, 0)) for w in writes)
        while units > 0xFFFFFF:
            out += b"\xF0\xFF\xFF\xFF"
            units -= 0xFFFFFF
        out += bytes([0xF0]) + units.to_bytes(3, "little") if units else b"\xFF\0\0\0"
    return bytes(out)
