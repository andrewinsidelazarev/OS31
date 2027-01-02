"""Модули ОС на ПК: сборка и запуск на ядре-заменителе (host.cpp).

Модуль на C++ компилируется MSVC в библиотеку DLL из тех же файлов, что и для платы, вместе с sources.txt, а модуль на
Rust — Cargo, тоже в DLL. Клиенты, диски и
простые службы пишутся здесь, на Python: Kernel — ядро, Client — программа, Disk — диск, Module — модуль ОС.
"""
import contextlib
import ctypes as ct
import hashlib
import msvcrt
import os
import shutil
import subprocess
import sys
import threading
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
OS_ROOT = HERE.parents[1]
CARD_APPS = OS_ROOT.parent / "apps"
sys.path[:0] = [str(HERE)]
from msvc import find_vcvars, short                                                     # noqa: E402

MODULES = Path(os.environ.get("OS_MODULES", OS_ROOT / "modules"))                       # другой путь — проверка порчей
BUILD = Path(os.environ.get("OS_BENCH_DIR", r"E:\zx\cache\tmp\s31os\host"))
FOREVER = 0xFFFFFFFF
DISCONNECT = 0xFFFFFFFF
DRIVER, SERVICE, PROGRAM = 1, 2, 3


def constants() -> dict:
    """Числа договоров из abi/*.h — тем же разборщиком, что и для Rust."""
    sys.path.insert(0, str(OS_ROOT / "tools"))
    import re
    import rust_abi
    text = rust_abi.translate(OS_ROOT / "abi")
    return {name: int(value, 0) for name, value in re.findall(r"pub const (\w+): [ui]32 = (-?\w+);", text)}


ABI = constants()
globals().update(ABI)
ERRORS = {value: name for name, value in ABI.items() if name.startswith("OS_E_")}


class OsError(Exception):
    def __init__(self, status: int, ret=()):
        super().__init__(ERRORS.get(status, status), *ret)
        self.status, self.ret = status, list(ret)


# ---- Сборка ----

def compile_dll(name: str, sources: list, includes: list, flags: list, define_main: bool, libraries: list = (), kind: str = "dll") -> Path:
    """Собрать DLL, а при kind="lib" — библиотеку, которую потом свяжут с DLL."""
    digest = hashlib.sha256(repr((flags, [str(s) for s in [*sources, *libraries]])).encode())
    # И .c рядом с заголовками: sdk/heap.c проверка подключает сама (tests/sdk/heap_test.c, boardheap.c).
    near = (path for folder in includes for path in [*sorted(Path(folder).rglob("*.h*")), *sorted(Path(folder).glob("*.c"))])
    for path in [*sources, *near, Path(__file__)]:
        digest.update(Path(path).read_bytes())
    for folder in sorted({Path(s).parent for s in sources}):                            # ff.c подключается из fatfs_more.c
        for path in sorted([*folder.glob("*.h*"), *folder.glob("*.c")]):
            digest.update(path.read_bytes())
    work = BUILD / f"{name}_{digest.hexdigest()[:16]}"
    dll = work / f"{name}.{kind}"
    if dll.is_file():
        return dll
    stage = work.with_name(f"{work.name}_{os.getpid()}_{threading.get_ident()}")
    stage.mkdir(parents=True, exist_ok=True)
    common = "/nologo /c /MP12 /EHsc /O2 /Z7 /utf-8 /W3 /wd4005 /wd4200 /wd4244 /wd4267 /wd4018 /wd4146 /D_CRT_SECURE_NO_WARNINGS " + " ".join(f'/I "{short(p)}"' for p in includes) + " " + " ".join(flags)
    lines = ["@echo off", f'set "TMP={stage}"', f'set "TEMP={stage}"', f'call "{short(find_vcvars())}" >nul 2>nul || exit /b 1']
    objects, folders = [], {}                                                           # файлы одной папки cl собирает разом (/MP)
    for path in map(Path, sources):
        folders.setdefault((path.parent, path.suffix == ".cpp"), []).append(path)
    for index, ((_, plus), paths) in enumerate(folders.items()):
        main = " /Dmain=module_main" if define_main and plus else ""
        force = f' /FI "{short(HERE / "module.h")}"' if define_main else ""
        list_file = stage / f"{index}.txt"                                              # длинный список — файлом: строка cmd ограничена
        list_file.write_text("\n".join(f'"{short(p.parent)}\\{p.name}"' for p in paths), encoding="ascii")
        (stage / str(index)).mkdir(exist_ok=True)
        lines.append(f'cl {common} {"/std:c++latest" if plus else "/std:c17"}{main}{force} /Fo:{index}\\ @{list_file.name} || exit /b 1')
        objects += [f"{index}\\{p.stem}.obj" for p in paths]
    program = f"link /nologo /DLL /DEBUG /OUT:{name}.dll" if kind == "dll" else f"lib /nologo /OUT:{name}.lib"
    lines.append(f'{program} {" ".join(objects)} {" ".join(chr(34) + short(l) + chr(34) for l in libraries)} || exit /b 1')
    script = stage / "build.bat"
    script.write_text("\r\n".join(lines) + "\r\n", encoding="ascii")
    run = subprocess.run(["cmd.exe", "/c", short(script)], capture_output=True, cwd=short(stage))
    output = (run.stdout + run.stderr).decode("cp866", "replace")
    (stage / "build.log").write_text(output, encoding="utf-8")
    if run.returncode:
        raise RuntimeError(f"не собралось: {name}\n{output[-6000:]}")
    if "warning" in output:
        print("\n".join(line for line in output.splitlines() if "warning" in line and "third_party" not in line), file=sys.stderr)
    for built in stage.glob(f"{name}.*"):
        keep(built)
    try:
        stage.replace(work)
    except OSError:                                     # такую же успел собрать соседний процесс
        if not dll.is_file():
            raise
    return dll


def keep(path: Path) -> None:
    """Дописать файл на диск до того, как он получит своё имя. Иначе компьютер, упавший через секунду, оставит под этим именем одни нули, и
    каждая проверка будет брать такую «готовую» библиотеку (так было 31.12.2026)."""
    with open(path, "r+b") as file:
        os.fsync(file.fileno())


def build_host() -> Path:
    return compile_dll("host", [HERE / "host.cpp", HERE / "boardheap.c"], [HERE, OS_ROOT / "abi"],
                       [f"/DHEAP_{hashlib.sha256((OS_ROOT / 'sdk/heap.c').read_bytes()).hexdigest()[:12]}"], False)   # куча ОС подключается из boardheap.c


def module_parts(folder: Path) -> tuple:
    sources = sorted([*folder.glob("*.c"), *folder.glob("*.cpp")])
    includes, flags = [HERE, OS_ROOT / "abi", folder], []
    if (folder / "sources.txt").exists():
        for line in (folder / "sources.txt").read_text(encoding="utf-8").splitlines():
            key, _, value = line.partition(" ")
            if key == "source":
                sources.append((folder / value).resolve())
            elif key == "include":
                includes.append((folder / value).resolve())
            elif key == "flag":
                flags.append("/" + value.lstrip("-"))
            elif key == "make":
                script, source, target = value.split(" ")
                script, source = (folder / script).resolve(), (folder / source).resolve()
                made = BUILD / "made" / hashlib.sha256(script.read_bytes() + source.read_bytes()).hexdigest()[:16]
                if not (made / target).is_file():
                    stage = made.with_name(f"{made.name}_{os.getpid()}_{threading.get_ident()}")
                    subprocess.run([sys.executable, "-B", "-X", "utf8", str(script), str(source), str(stage / target)], check=True)
                    try:
                        stage.replace(made)
                    except OSError:                                                     # такую же успел сделать соседний процесс
                        if not (made / target).is_file():
                            raise
                includes.append(made)
    return sources, includes, flags


@contextlib.contextmanager
def only_one(path: Path):
    """Одно дело — один процесс: остальные ждут."""
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "a+b") as file:
        while True:
            try:
                msvcrt.locking(file.fileno(), msvcrt.LK_LOCK, 1)                        # сам ждёт 10 секунд, потом сдаётся
                break
            except OSError:
                pass
        try:
            yield
        finally:
            file.seek(0)
            msvcrt.locking(file.fileno(), msvcrt.LK_UNLCK, 1)


def build_rust(folder: Path) -> Path:
    """Модуль на Rust и библиотека os — для Windows. Cargo пишет рядом с исходниками, поэтому собирается копия."""
    import rust_abi
    name = folder.name
    root = folder.resolve()
    if root.parent == CARD_APPS:
        # Как при сборке app.ps1, приложение с карты видит ../../sdk в рабочей копии ОС.
        # Готовые пакеты, тесты и кэш Cargo в сборку модуля не входят.
        place = Path("apps") / name
        skip = {"app", "builds", "docs", "target", "tests", ".git"}
        wanted = {place / p: (root / p).read_bytes() for p in sorted(f.relative_to(root) for f in root.rglob("*") if f.is_file())
                  if not skip.intersection(p.parts[:-1]) and p.name != "Cargo.lock"}
    else:
        place = root.relative_to(OS_ROOT) if OS_ROOT in root.parents else Path("modules") / name
        wanted = {place / f.relative_to(folder): f.read_bytes() for f in sorted(folder.rglob("*")) if f.is_file()}
    # Распаковщик у модулей форматов свой, но нужен он не только им: служба programs читает им архивы.
    packed = [OS_ROOT / "formats/common"] if any(b"formats/common/" in data for path, data in wanted.items() if path.suffix == ".rs") else []
    # У AVI, TGV и V31 тот же декодер MP3, что у модуля песен.
    if any(b"../../mp3/src/" in data for path, data in wanted.items() if path.suffix == ".rs"):
        packed.append(OS_ROOT / "formats/mp3/src")
    if place == Path("apps/video"):
        packed.extend(OS_ROOT / "formats" / fmt / "src" for fmt in ("mp3", "v31", "mjpeg"))
        depth = Path("apps/music/src/depth.rs")
        wanted[depth] = (OS_ROOT / depth).read_bytes()
    for near in (OS_ROOT / "sdk/rust", folder.parent / "common", OS_ROOT / "modules/common", *packed):
        base = near.relative_to(OS_ROOT) if OS_ROOT in near.parents else Path("modules/common")
        wanted.update({base / f.relative_to(near): f.read_bytes() for f in sorted(near.rglob("*")) if f.suffix in (".rs", ".toml", ".txt") and base / f.relative_to(near) not in wanted})
    wanted.update({f.relative_to(OS_ROOT): f.read_bytes() for f in sorted((OS_ROOT / "tests/modules").glob("*.rs"))})
    wanted[Path("sdk/rust/src/abi.rs")] = rust_abi.translate(OS_ROOT / "abi").encode()
    return cargo_dll(name, place, wanted, [build_host()])


def cargo_dll(name: str, place: Path, wanted: dict, libraries: list) -> Path:
    """Собрать ящик Rust в DLL. wanted — все его файлы: путь в копии → содержимое; place — где среди них Cargo.toml."""
    digest = hashlib.sha256(Path(__file__).read_bytes())
    for path, data in sorted(wanted.items()):
        digest.update(str(path).encode() + b"\0" + data)
    dll = BUILD / f"{name}_{digest.hexdigest()[:16]}" / f"{name}.dll"
    if dll.is_file():
        return dll
    stage = BUILD / "rust" / name
    with only_one(BUILD / "rust" / f"{name}.lock"):
        if dll.is_file():                                                               # собрал сосед, пока мы ждали
            return dll
        source = stage / "os"
        for old in [f for f in source.rglob("*") if f.is_file() and f.relative_to(source) not in wanted and f.name != "Cargo.lock"]:
            old.unlink()
        for path, data in wanted.items():                                               # неизменённое не трогать: Cargo судит по времени файла
            target = source / path
            if not target.is_file() or target.read_bytes() != data:
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(data)
        rust = Path(os.environ.get("RUST_HOME", r"E:\zx\rust"))
        settings = ['profile.release.opt-level=2', 'profile.release.panic="abort"', 'profile.release.overflow-checks=true', 'profile.release.debug=1', "net.offline=true"]
        environment = dict(os.environ, RUSTUP_HOME=str(rust / "rustup"), CARGO_HOME=str(rust / "cargo"), RUSTUP_TOOLCHAIN="1.100.1-x86_64-pc-windows-gnu", RUSTFLAGS=" ".join(["-Dwarnings", *(f"-Clink-arg={path}" for path in libraries)]),
                           CARGO_TARGET_DIR=str(stage / "target"), TMP=r"E:\zx\cache\tmp", TEMP=r"E:\zx\cache\tmp", OS_BUILT=stage.as_posix())
        run = subprocess.run([str(rust / "cargo/bin/cargo.exe"), "rustc", "--release", "--quiet", "--lib", "--crate-type", "cdylib", "--manifest-path", str(source / place / "Cargo.toml"),
                              *(part for setting in settings for part in ("--config", setting))], capture_output=True, text=True, encoding="utf-8", errors="replace", env=environment, cwd=stage)
        if run.returncode:
            raise RuntimeError(f"не собралось: {name}\n{run.stderr[-6000:]}")
        dll.parent.mkdir(parents=True, exist_ok=True)
        ready = dll.with_suffix(".new")
        shutil.copyfile(stage / "target/release" / f"{name.replace('-', '_')}.dll", ready)
        keep(ready)
        os.replace(ready, dll)
    return dll


def build_module(folder: Path, *extra_flags: str) -> Path:
    if (folder / "Cargo.toml").exists():
        build_host()
        return build_rust(folder)
    sources, includes, flags = module_parts(folder)
    libraries = [build_host().with_suffix(".lib")]
    foreign = [s for s in sources if "third_party" in s.parts]
    if foreign:                                                                         # чужое меняется редко: отдельно, чтобы не собирать каждый раз
        near = [HERE, OS_ROOT / "abi", *(p for p in includes if "third_party" in p.parts or folder.resolve() in p.parents)]
        libraries.append(compile_dll(f"{folder.name}_library", foreign, near, flags, True, kind="lib"))
    own = [s for s in sources if s not in foreign]
    return compile_dll(folder.name, [*own, HERE / "start.cpp"], includes, [*flags, *extra_flags], True, libraries)


# ---- Ядро ----

class Call(ct.Structure):
    _fields_ = [("code", ct.c_uint32), ("arg", ct.c_uint32 * 4), ("in_", ct.c_void_p), ("in_size", ct.c_uint32), ("out", ct.c_void_p),
                ("out_size", ct.c_uint32), ("passed", ct.c_int32), ("timeout_ms", ct.c_uint32), ("ret", ct.c_uint32 * 4), ("out_done", ct.c_uint32)]


class Request(ct.Structure):
    _fields_ = [("token", ct.c_uint32), ("port", ct.c_int32), ("client", ct.c_uint32), ("process", ct.c_uint32), ("code", ct.c_uint32), ("arg", ct.c_uint32 * 4),
                ("in_size", ct.c_uint32), ("out_size", ct.c_uint32), ("passed", ct.c_int32), ("kind", ct.c_uint32), ("from_", ct.c_char * 32)]


class ModuleInfo(ct.Structure):
    _fields_ = [("name", ct.c_char * 24)] + [(name, ct.c_uint32) for name in ("kind", "version", "state", "starts", "pages", "threads", "stack_left")]


class DiskState(ct.Structure):
    _fields_ = [(name, ct.c_uint32) for name in ("present", "media", "flags", "fail_reads", "fail_writes", "delay_ms", "vanish_after", "logging", "fail_write_after", "spare")] + [("bad_block", ct.c_int64)]


_host = None


def host():
    global _host
    if _host is None:
        _host = ct.CDLL(str(build_host()))
        for name in ("host_process", "host_disk", "host_program"):
            getattr(_host, name).restype = ct.c_void_p
        _host.host_disk_bytes.restype = ct.POINTER(ct.c_uint8)
        _host.host_memory.restype = ct.c_longlong
        for name in ("host_disk_log", "host_faults", "host_calls"):
            getattr(_host, name).restype = ct.c_uint32
    return _host


class Process:
    def __init__(self, name: str, kind: int = PROGRAM, rights: str = "", may_open: str = "*", may_serve: str = "*") -> None:
        self.name = name
        self.pointer = ct.c_void_p(host().host_process(name.encode(), kind, rights.encode(), may_open.encode(), may_serve.encode()))
        self.stopped = False

    def stop(self, restart: bool = False) -> None:
        if not self.stopped:
            self.stopped = True
            left = host().host_stop(self.pointer, int(restart))
            if left:
                raise RuntimeError(f"{self.name}: не закончились потоки: {left}")

    def calls(self) -> int:
        """Сколько раз процесс обращался к ядру."""
        return host().host_calls(self.pointer)

    def faults(self) -> int:
        return host().host_faults(self.pointer)

    def memory(self) -> tuple[int, int]:
        blocks = ct.c_longlong()
        return host().host_memory(self.pointer, ct.byref(blocks)), blocks.value

    def room(self, size: int) -> None:
        """Больше стольких байтов памяти процессу не давать, как на плате; 0 — сколько угодно."""
        host().host_room(self.pointer, ct.c_longlong(size))


class Client(Process):
    """Программа или служба, написанная здесь: вызывает другие и может отвечать сама."""

    def open(self, name: str) -> int:
        handle = host().host_open(self.pointer, name.encode())
        if handle < 0:
            raise OsError(handle)
        return handle

    def call(self, handle: int, code: int, *args: int, data: bytes = b"", room: int = 0, give: int = 0, timeout: int = 60000) -> tuple[list, bytes]:
        """Вызвать службу: вернёт числа ответа и его данные. Отказ — исключение OsError."""
        call = Call(code=code, passed=give, timeout_ms=timeout)
        for index, value in enumerate(args):
            call.arg[index] = value & 0xFFFFFFFF
        source = (ct.c_char * max(len(data), 1)).from_buffer_copy(data or b"\0")
        target = (ct.c_char * max(room, 1))()
        if data:
            call.in_, call.in_size = ct.cast(source, ct.c_void_p), len(data)
        if room:
            call.out, call.out_size = ct.cast(target, ct.c_void_p), room
        status = host().host_call(self.pointer, handle, ct.byref(call))
        if status < 0:
            raise OsError(status, call.ret)
        return list(call.ret), target.raw[:call.out_done]

    def port(self) -> int:
        return host().host_port(self.pointer)

    def serve(self, name: str) -> int:
        handle = host().host_serve(self.pointer, name.encode())
        if handle < 0:
            raise OsError(handle)
        return handle

    def placed(self, bundle: str, copy: str = "", data: str = "") -> "Client":
        """Как будто это приложение с диска: его папка, копия в кэше, папка данных (programs.h)."""
        place = "\0".join((bundle, copy, data)).encode()
        host().host_put_place(self.pointer, place, len(place))
        return self

    def receive(self, port: int = 0, timeout: int = FOREVER) -> tuple[Request, bytes] | None:
        request, buffer = Request(), (ct.c_char * 32768)()                      # запись TLS с добавками длиннее 16 КБ
        status = host().host_receive(self.pointer, port, ct.byref(request), buffer, len(buffer), timeout)
        if status == ABI["OS_E_TIMEOUT"]:
            return None
        if status < 0:
            raise OsError(status)
        return request, buffer.raw[:min(request.in_size, len(buffer))]

    def reply(self, request: Request, status: int = 0, ret=(), data: bytes = b"") -> int:
        values = (ct.c_uint32 * 4)(*[value & 0xFFFFFFFF for value in [*ret, 0, 0, 0, 0][:4]])
        return host().host_reply(self.pointer, request.token, status, values, data, len(data))

    def post(self, handle: int, code: int, *args: int) -> int:
        return host().host_post(self.pointer, handle, code, (ct.c_uint32 * 4)(*[*args, 0, 0, 0, 0][:4]))

    def close(self, handle: int) -> None:
        host().host_close(self.pointer, handle)


class Program(Client):
    """Программа, которую запустил модуль. Говорит за неё проверка: может вызывать службы и закончиться, когда велят."""

    def __init__(self, pointer: int) -> None:
        self.pointer, self.stopped = ct.c_void_p(pointer), False
        self.name, place, self.arguments, self.rights = (self._text(what) for what in range(4))
        self.bundle, self.copy, self.data = place.split("\0") if place else ("", "", "")
        self.number, self.urgent = host().host_program_id(self.pointer), bool(host().host_program_urgent(self.pointer))

    def _text(self, what: int) -> str:
        room = ct.create_string_buffer(8192)
        size = host().host_program_text(self.pointer, what, room, len(room))
        return room.raw[:size].decode("utf-8", "replace")

    def image(self) -> bytes:
        size = host().host_program_image(self.pointer, None, 0)
        room = ct.create_string_buffer(size)
        host().host_program_image(self.pointer, room, size)
        return room.raw

    def end(self, code: int = 0, reason: int = 0) -> None:
        host().host_program_end(self.pointer, reason, code)


def programs() -> list[Program]:
    """Программы, которые сейчас работают."""
    out = []
    while pointer := host().host_program(len(out)):
        out.append(Program(pointer))
    return out


def program_file(name: str = "hello", version: str = "1.2.3", kind: str = "program", rights=(), needs=(), more: str = "", abi: int | None = 1, body: bytes = b"", passport: str | bytes | None = None) -> bytes:
    """Файл программы: ELF из одного описания. Настоящие собирает build.py; служба смотрит только на описание."""
    import struct
    text = ("" if abi is None else f"abi {abi}\n") + f"name {name}\nkind {kind}\nversion {version}\n" + "".join(f"needs {n} 1.0\n" for n in needs) + "".join(f"right {r}\n" for r in rights) + more
    names, note = b"\0.osmodule\0.shstrtab\0", text.encode()
    if passport is not None:                                                            # второй раздел: рассказ программы о себе
        extra = passport if isinstance(passport, bytes) else passport.encode()
        names, at = b"\0.osmodule\0.osabout\0.shstrtab\0", 52 + len(body)
        rest = at + len(note) + len(extra)
        sections = b"".join(struct.pack("<10I", *row) for row in ([0] * 10, (1, 1, 0, 0, at, len(note), 0, 0, 1, 0), (11, 1, 0, 0, at + len(note), len(extra), 0, 0, 1, 0), (20, 3, 0, 0, rest, len(names), 0, 0, 1, 0)))
        head = b"\x7FELF\1\1\1" + bytes(9) + struct.pack("<HHIIIIIHHHHHH", 2, 243, 1, 0x10000000, 0, rest + len(names), 0, 52, 32, 0, 40, 4, 3)
        return head + body + note + extra + names + sections
    at = 52 + len(body)
    table = at + len(note) + len(names)
    sections = struct.pack("<10I", *[0] * 10) + struct.pack("<10I", 1, 1, 0, 0, at, len(note), 0, 0, 1, 0) + struct.pack("<10I", 11, 3, 0, 0, at + len(note), len(names), 0, 0, 1, 0)
    head = b"\x7FELF\1\1\1" + bytes(9) + struct.pack("<HHIIIIIHHHHHH", 2, 243, 1, 0x10000000, 0, table, 0, 52, 32, 0, 40, 3, 2)
    return head + body + note + names + sections


class Service(Client):
    """Служба на Python: handle(request, data) → (status, ret, data) или None — отвечу позже сама, через reply()."""

    def __init__(self, name: str, interface: str, handle, rights: str = "") -> None:
        super().__init__(name, SERVICE, rights)
        host().host_declare(interface.encode())
        self.serve(interface)
        self.handle, self.running = handle, True
        self.thread = threading.Thread(target=self._loop, daemon=True)
        self.thread.start()

    def _loop(self) -> None:
        while self.running:
            try:
                got = self.receive(timeout=50)           # чтобы заметить, что пора закончить
            except OsError:
                return
            if got is None:
                continue
            request, data = got
            if request.token and (answer := self.handle(request, data)) is not None:
                self.reply(request, *answer)

    def stop(self, restart: bool = False) -> None:
        self.running = False
        self.thread.join()
        super().stop(restart)


class Module(Process):
    """Модуль ОС. Имена интерфейсов и права — из его module.txt, как у настоящего ядра."""

    def __init__(self, name: str, dll: Path | None = None, folder: Path | None = None, place: tuple[str, str, str] | None = None, arguments: str = "") -> None:
        folder = folder or MODULES / name
        encoded = arguments.encode()
        if len(encoded) > 4096:
            raise ValueError("параметры запуска длиннее 4096 байт")
        text = (folder / "module.txt").read_text(encoding="utf-8")
        fields = [line.split(" ") for line in text.splitlines() if " " in line and not line.startswith("#")]
        take = lambda *keys: [f[1] for f in fields if f[0] in keys]                     # noqa: E731
        for interface in take("provides"):
            host().host_declare(interface.encode())
        super().__init__(name, SERVICE, " ".join(take("right")), " ".join(take("needs", "wants")), " ".join(take("provides")))
        built = dll or build_module(folder)
        copies = built.parent / "copies"                                                # у каждого процесса — свои переменные, значит и своя копия DLL
        copies.mkdir(exist_ok=True)
        self.file = copies / f"{name}_{os.getpid()}_{id(self):x}.dll"
        shutil.copyfile(built, self.file)
        if place:                                                                       # приложение с диска: его папка, копия в кэше, папка данных
            words = "\0".join(place).encode()
            host().host_put_place(self.pointer, words, len(words))
        if encoded:
            host().host_put_arguments(self.pointer, encoded, len(encoded))
        status = host().host_run(self.pointer, str(self.file))
        if status:
            raise RuntimeError(f"{name}: библиотека не загрузилась, ошибка Windows {status}")

    def stop(self, restart: bool = False) -> None:
        super().stop(restart)
        self.file.unlink(missing_ok=True)


class Disk:
    """Диск в памяти ПК."""

    def __init__(self, blocks: int, block_size: int = 512, flags: int | None = None, kept: int = 0) -> None:
        self.blocks, self.block_size, self.kept = blocks, block_size, kept or blocks    # kept — сколько блоков держать в памяти
        self.pointer = ct.c_void_p(host().host_disk(blocks, block_size, ABI["BLOCK_FLAG_REMOVABLE"] if flags is None else flags, self.kept))
        self.bytes = (ct.c_uint8 * (self.kept * block_size)).from_address(ct.addressof(host().host_disk_bytes(self.pointer).contents))

    def image(self) -> bytes:
        return bytes(self.bytes)

    def load(self, image: bytes, at: int = 0) -> None:
        ct.memmove(ct.addressof(self.bytes) + at * self.block_size, image, len(image))

    def port(self, process: Process, name: str = "") -> int:
        if name:
            host().host_declare(name.encode())
        return host().host_disk_port(process.pointer, self.pointer, name.encode())

    def state(self) -> tuple[DiskState, dict]:
        state, counts = DiskState(), (ct.c_uint32 * 5)()
        host().host_disk_get(self.pointer, ct.byref(state), counts)
        return state, dict(zip(("reads", "read_blocks", "writes", "syncs", "infos"), counts))

    def set(self, **changes) -> None:
        state, _ = self.state()
        for name, value in changes.items():
            setattr(state, name, value)
        host().host_disk_set(self.pointer, ct.byref(state))

    def counts(self) -> dict:
        return self.state()[1]

    def swap(self, image: bytes) -> None:
        """Вставить другой носитель."""
        self.load(image)
        self.set(media=self.state()[0].media + 1, present=1)

    def log(self) -> list[tuple[int, bytes]]:
        out, block, data = [], ct.c_uint32(), ct.POINTER(ct.c_uint8)()
        while size := host().host_disk_log(self.pointer, len(out), ct.byref(block), ct.byref(data)):
            out.append((block.value, ct.string_at(data, size)))
        return out

    def clear_log(self) -> None:
        host().host_disk_log_clear(self.pointer)


def forget() -> None:
    host().host_forget()


def advance(ms: int) -> None:
    """Подвинуть время ОС вперёд."""
    global shift
    shift += ms / 1000
    host().host_advance(ms)


shift = 0.0                                             # на сколько секунд время ОС уже подвинуто


def set_modules(**modules) -> None:
    """Из каких модулей состоит ОС: имя=(состояние, сколько раз запускался)."""
    array = (ModuleInfo * max(len(modules), 1))(*[ModuleInfo(name=name.encode(), kind=SERVICE, state=state, starts=starts) for name, (state, starts) in modules.items()])
    host().host_modules(array, len(modules))


def journal() -> list[str]:
    out, line = [], ct.create_string_buffer(1000)
    while host().host_journal(line, len(line)):
        out.append(line.value.decode("utf-8", "replace"))
    return out


def build_all(*names: str) -> None:
    build_host()
    with ThreadPoolExecutor(4) as pool:
        list(pool.map(lambda name: build_module(MODULES / name), names))
