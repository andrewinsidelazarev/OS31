"""Сборка ОС для ESP32-S31. Запускать через build.ps1: он готовит среду ESP-IDF 6.1.1.

Что делается:
  1. исходники копируются в папку без пробелов в пути: с пробелами ESP-IDF не собирается;
  2. ядро собирает ESP-IDF;
  3. каждый модуль из modules/ (с --test и из tests/modules/) собирается отдельно, в свой файл .elf;
     есть Cargo.toml — модуль на Rust: его собирает Cargo, а начало программы и память у него те же, что у C.
     Первой строкой в описание встаёт «abi N»: по ней более старая ОС поймёт, что модуль сделан не для неё;
  4. файлы модулей складываются в пакет, который ядро читает из раздела mods0;
  5. ядро и пакет вместе — выпуск os.bin, которым ОС обновляют (abi/release.h). Версия — в файле VERSION. Рядом —
     latest.txt, описание выпуска для сервера: по нему ОС узнаёт, что вышла новая версия. Что нового — в файле NOTES,
     по-английски: эти строки ОС показывает рядом с номером версии.

С ключом --publish выпуск ложится ещё и в папку Release репозитория: оттуда, с GitHub, его берут платы.

С ключом --app вместо этого собирается одно приложение для диска — папка «Имя.app» (см. app.ps1).
"""
import argparse, concurrent.futures, filecmp, hashlib, json, os, re, shutil, struct, subprocess, sys, time, tomllib, zlib
from pathlib import Path
import rust_abi

sys.stdout.reconfigure(encoding="utf-8")
HOME = Path(__file__).resolve().parents[1]
STAGE = Path("E:/zx/cache/tmp/s31os")
SOURCE, BUILD = STAGE / "source", STAGE / "modules"
PACK_ADDRESS, PACK_LIMIT, KERNEL_LIMIT, BOARD_ADDRESS = 0x410000, 0x600000, 0x200000, 0xD000
CHIP = ["-march=rv32imafc_zicsr_zifencei_zaamo_zalrsc", "-mabi=ilp32f"]
# Без буквы a, то есть без атомарных команд: на этом чипе в программах они теряют данные. Вместо них
# компилятор вызывает функции из sdk/atomic.c.
USER = ["-march=rv32imfc_zicsr_zifencei", "-mabi=ilp32f"]
COMMON = ["-Os", "-g", "-ffunction-sections", "-fdata-sections", "-Wall", "-Wextra", "-Wno-missing-field-initializers", "-Wno-unused-parameter"]

def run(command, **options):
    result = subprocess.run([str(c) for c in command], capture_output=True, text=True, encoding="utf-8", errors="replace", **options)
    if result.returncode:
        lines = [l for l in (result.stdout + result.stderr).splitlines() if len(l) < 1500 and "ccache" not in l[:8]]
        errors = [l for l in lines if "error:" in l or "undefined" in l or "ld.exe:" in l or "FAILED" in l]
        sys.exit("\n".join((errors or lines)[-25:]) + f"\nне собралось: {command[0]}")
    return result.stdout

def sync():
    """Копируются только изменившиеся файлы: тогда ninja не пересобирает остальное."""
    wanted = {p.relative_to(HOME) for p in HOME.rglob("*") if p.is_file()}
    for name in wanted:
        target = SOURCE / name
        if not target.exists() or not filecmp.cmp(HOME / name, target, shallow=False):
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(HOME / name, target)
    for old in [p for p in SOURCE.rglob("*") if p.is_file() and p.relative_to(SOURCE) not in wanted]:
        old.unlink()  # только в копии: файла больше нет в проекте

def build_kernel():
    source, build = SOURCE / "kernel", STAGE / "kernel"
    settings = STAGE / "kernel-sdkconfig"
    defaults = source / "sdkconfig.defaults"
    mark = STAGE / "kernel-defaults"
    if not mark.exists() or mark.read_bytes() != defaults.read_bytes():  # настройки изменились — собрать их заново
        settings.unlink(missing_ok=True)
        (build / "build.ninja").unlink(missing_ok=True)
    if not (build / "build.ninja").exists():
        idf = [sys.executable, Path(os.environ["IDF_PATH"]) / "tools/idf.py", "-B", build, "-D", f"SDKCONFIG={settings.as_posix()}", "-D", "IDF_TARGET=esp32s31"]
        run(idf + ["reconfigure"], cwd=source)
        mark.write_bytes(defaults.read_bytes())
    run(["ninja", "-C", build])
    return build

def tool(name):
    return shutil.which(f"riscv32-esp-elf-{name}") or sys.exit("нет компилятора RISC-V: запускайте build.ps1")

CACHE = [c] if (c := shutil.which("ccache")) else []  # помнит собранное: файл, который не менялся, второй раз не собирается

def lossy_atomics(listing):
    """Команды, которые в программах на этом чипе теряют данные: amo…, sc с пометкой rl и lr.w у самого конца страницы.

    Смотрим на число, а не на имя: программы собраны «без атомарных команд», и дизассемблер их имён не пишет."""
    found = []
    for at, word in re.findall(r"^\s*([0-9a-f]+):\s+([0-9a-f]{8})\s", listing, re.M):
        code, place = int(word, 16), int(at, 16)
        if code & 0x7F != 0x2F: continue
        kind = code >> 27                                   # 2 — lr, 3 — sc, остальные — amo
        if kind == 2 and 4096 - place % 4096 < 32: found.append(f"lr.w у конца страницы {at}")
        elif kind == 3 and code & 1 << 25: found.append(f"sc.w.rl {at}")
        elif kind not in (2, 3): found.append(f"amo {at}")
    return found

def driver_flags(kernel):
    """Драйвер собирается с теми же ключами и заголовками, что и само ядро, плюс -fPIC."""
    commands = json.loads((kernel / "compile_commands.json").read_text(encoding="utf-8"))
    command = next(c["command"] for c in commands if c["file"].replace("\\", "/").endswith("main/module.cpp"))
    words = [w.replace('\\"', "\0").replace('"', "").replace("\0", '"') for w in command.split()]  # \" внутри ключа — настоящая кавычка
    words = words[next(i for i, w in enumerate(words) if w.endswith("g++.exe")) + 1:]
    keep, skip = [], False
    for word in words:
        if skip: skip = False; continue
        if word in ("-o", "-c", "-MT", "-MF"): skip = True; continue
        if word == "-MD" or word.startswith("-W"): continue
        keep.append(word)
    return keep + ["-fPIC", "-Wall", "-Wextra", "-Wno-missing-field-initializers", "-Wno-unused-parameter"]

def rust_library():
    """Папка исходников стандартной библиотеки: они и чужие части к ним идут вместе с Rust."""
    root = run([Path(os.environ["CARGO_HOME"]) / "bin/rustc.exe", "--print", "sysroot"], cwd=STAGE).strip()
    return Path(root) / "lib/rustlib/src/rust/library"

def build_rust(folder):
    """Модуль на Rust: Cargo собирает его вместе с библиотекой os в один файл .a."""
    name = folder.name
    if tomllib.loads((folder / "Cargo.toml").read_text(encoding="utf-8"))["package"]["name"] != name: sys.exit(f"{name}: в Cargo.toml должно быть то же имя, что у папки")
    target = STAGE / "rust"
    # Пути в сообщениях о панике — от папки ОС, а не от промежуточной копии. Предупреждение — ошибка.
    flags = [f"--remap-path-prefix={SOURCE}{os.sep}=", f"--remap-path-prefix={rust_library()}=rust", "-Dwarnings"]
    environment = dict(os.environ, CARGO_TARGET_DIR=str(target), CARGO_ENCODED_RUSTFLAGS="\x1f".join(flags), OS_BUILT=BUILD.as_posix(),
                       RUSTC_BOOTSTRAP="1")  # сборка библиотеки из исходников в обычном выпуске Rust ещё закрыта этим ключом
    vendor = (rust_library() / "vendor").as_posix()
    result = subprocess.run([str(Path(os.environ["CARGO_HOME"]) / "bin/cargo.exe"), "build", "--release", "--quiet", "--manifest-path", str(folder / "Cargo.toml"),
                             "--config", str(SOURCE / ".cargo/config.toml"), "--config", 'source.crates-io.replace-with="rust-src"', "--config", f'source.rust-src.directory="{vendor}"'],
                            capture_output=True, text=True, encoding="utf-8", errors="replace", env=environment, cwd=STAGE)
    if result.returncode: sys.exit(result.stderr[-6000:] + f"\nне собралось: {name}")
    return target / "esp32s31/release" / f"lib{name.replace('-', '_')}.a"

def build_module(folder, kernel):
    """Собрать один модуль: его .c и .cpp плюс то, что названо в sources.txt, или пакет Cargo."""
    text = (folder / "module.txt").read_text(encoding="utf-8")
    fields = dict(l.split(" ", 1) for l in text.splitlines() if " " in l and not l.startswith("#"))
    # Тех же границ держится ядро (module.cpp, module.hpp): модуль с негодным описанием оно пропустит, а узнать это лучше сейчас.
    words = [l.split(" ")[0] for l in text.splitlines()]
    long = next((l for l in text.splitlines() if len(l.encode()) > 127), "")
    if long: sys.exit(f"{folder.name}/module.txt: строка длиннее 127 байтов (русская буква — два): {long}")
    if words.count("needs") + words.count("wants") > 32 or words.count("provides") > 8: sys.exit(f"{folder.name}/module.txt: не больше 32 needs и wants и 8 provides")
    if "abi" in words: sys.exit(f"{folder.name}/module.txt: строку abi добавляет сборка")
    driver = fields["kind"] == "driver"
    sources = sorted([*folder.glob("*.c"), *folder.glob("*.cpp"), *folder.glob("*.S")])
    out = BUILD / folder.name
    out.mkdir(parents=True, exist_ok=True)
    extra = [f"-I{SOURCE / 'abi'}"]
    if (folder / "sources.txt").exists():
        for line in (folder / "sources.txt").read_text(encoding="utf-8").splitlines():
            key, _, value = line.partition(" ")
            if key == "source": sources.append((folder / value).resolve())
            elif key == "include": extra.append(f"-I{(folder / value).resolve()}")
            elif key == "flag": extra.append(value)
            elif key == "make":  # сценарий, из чего, что: файл, который делается при сборке
                script, source, target = value.split(" ")
                run([sys.executable, "-B", "-X", "utf8", folder / script, folder / source, out / target])
                extra.append(f"-I{out}")
    if driver: flags = driver_flags(kernel)
    else:
        flags = USER + COMMON + ["--specs=picolibc.specs", f"-I{SOURCE / 'sdk'}", f"-I{BUILD}"]
        sources += [SOURCE / "sdk/runtime.c", SOURCE / "sdk/heap.c", SOURCE / "sdk/atomic.c", SOURCE / "sdk/memory.c"]
    def compile(source):
        target = out / (source.stem + ".o")
        plus = source.suffix == ".cpp"
        own = extra + ([f"-I{BUILD}", "-Wa,-I" + str(BUILD)] if source.suffix == ".S" else [] if driver else ["-std=gnu++23", "-fno-exceptions", "-fno-rtti", "-fno-threadsafe-statics"] if plus else ["-std=gnu17"])
        run([*CACHE, tool("g++" if plus else "gcc"), *flags, *own, "-c", source, "-o", target], cwd=out)
        return target
    if len({s.stem for s in sources}) != len(sources): sys.exit(f"{folder.name}: два исходника с одним именем")
    with concurrent.futures.ThreadPoolExecutor(8) as pool: objects = list(pool.map(compile, sources))
    if (folder / "Cargo.toml").exists():
        if driver: sys.exit(f"{folder.name}: драйверы — только на C++")
        objects.append(build_rust(folder))
    full = out / f"{folder.name}.full.elf"
    if driver:
        run([tool("g++"), *CHIP, "-shared", "-nostdlib", "-nostartfiles", "-Wl,-e,driver_start", "-Wl,--gc-sections", "-Wl,--no-relax",
             "-Wl,-z,max-page-size=4096", *objects, "-lgcc", "-o", full])
        known = {l.strip() for l in (SOURCE / "kernel/main/exports.txt").read_text(encoding="utf-8").splitlines()}
        missing = [l.split()[-1] for l in run([tool("nm"), "-D", "-u", full]).splitlines() if l.split() and l.split()[-1] not in known]
        if missing: sys.exit(f"{folder.name}: ядро не даёт драйверам {', '.join(missing)} (kernel/main/exports.txt)")
    else:
        run([tool("g++"), *USER, "--specs=picolibc.specs", "-nostartfiles", "-static", "-Wl,--gc-sections", "-Wl,-z,max-page-size=4096",
             "-T", SOURCE / "sdk/program.ld", *objects, "-o", full])
        if lossy := lossy_atomics(run([tool("objdump"), "-d", full])):
            sys.exit(f"{folder.name}: попали команды, которые здесь теряют данные (sdk/atomic.c): {', '.join(lossy)}")
    ready = BUILD / f"{folder.name}.elf"
    version = re.search(r"#define OS_ABI_VERSION (\d+)", (SOURCE / "abi/os_abi.h").read_text(encoding="utf-8"))[1]
    (out / "description").write_text(f"abi {version}\n{text}", encoding="utf-8", newline="\n")
    if len((out / "description").read_bytes()) > 4096: sys.exit(f"{folder.name}/module.txt: длиннее 4 КБ")
    run([tool("objcopy"), "--strip-debug", "--add-section", f".osmodule={out / 'description'}", "--set-section-flags", ".osmodule=noload,readonly", full, ready])
    return ready

def pack(files, target, version, kernel):
    entries, data, at = b"", b"", 0
    base = 48 + 36 * len(files)
    base += -base % 64
    for file in files:
        body = file.read_bytes()
        entries += struct.pack("<24sIII", file.stem.encode(), base + at, len(body), zlib.crc32(body))
        data += body + bytes(-len(body) % 64)
        at = len(data)
    build = zlib.crc32(data, zlib.crc32(entries, zlib.crc32(kernel, zlib.crc32(version.encode()))))
    checked = struct.pack("<24sI", version.encode(), build) + entries
    whole = (struct.pack("<8sIII", b"OSMODS2\0", len(files), base + len(data), zlib.crc32(checked)) + checked).ljust(base, b"\0") + data
    if len(whole) > PACK_LIMIT: sys.exit("пакет модулей не помещается в свой раздел")
    target.write_bytes(whole)
    return whole, build

def release(kernel, modules, version, build, target, notes=()):
    """Файл выпуска: заголовок struct os_release (abi/release.h) и части. Ядро — последним: без него новая копия не запустится."""
    if len(kernel) > KERNEL_LIMIT: sys.exit("ядро не помещается в свой раздел")
    parts = [(b"modules", modules), (b"kernel", kernel)]
    table = b"".join(struct.pack("<16sI32s", name, len(body), hashlib.sha256(body).digest()) for name, body in parts)
    head = (struct.pack("<8sII12s24sII", b"VDAC4OS\0", 1, 1, b"esp32s31", version.encode(), build, len(parts)) + table).ljust(508, b"\0")
    whole = head + struct.pack("<I", zlib.crc32(head)) + b"".join(body for _, body in parts)
    target.write_bytes(whole)
    target.with_name("latest.txt").write_text(f"version {version}\nbuild {build:08X}\nfile os-{version}.bin\nsize {len(whole)}\nsha256 {hashlib.sha256(whole).hexdigest()}\n" + "".join(f"note {n}\n" for n in notes), "utf-8", newline="\n")

def publish(version):
    """Положить выпуск в репозиторий. Имя файла — с версией: плата, у которой описание ещё прежнее, не получит чужой файл."""
    folder = HOME.parent / "Release"
    folder.mkdir(exist_ok=True)
    for old in folder.glob("os-*.bin"): old.unlink()
    shutil.copyfile(STAGE / "os.bin", folder / f"os-{version}.bin")
    shutil.copyfile(STAGE / "latest.txt", folder / "latest.txt")
    print(f"выпуск — в {folder}")

def console(port, seconds, stop, log):
    """Перезапустить плату и читать её консоль USB до строки stop."""
    import serial
    link, text, restarted, end = None, "", False, time.time() + seconds
    with open(log, "w", encoding="utf-8", newline="\n") as out:
        while time.time() < end and not (stop in text and "\n" in text[text.index(stop):]):
            try:
                if link is None:
                    link = serial.Serial(); link.port = port; link.timeout = 0.05; link.dtr = False; link.rts = False
                    link.open()
                if not restarted:  # линия RTS моста USB — это кнопка RESET платы
                    for pressed in (True, False):
                        link.rts = pressed
                        link.dtr = False  # драйвер Windows передаёт RTS плате только вместе с DTR
                        time.sleep(0.1)
                    restarted = True
                part = link.read(4096).decode("utf-8", "replace").replace("\r", "")
            except (OSError, serial.SerialException):  # при сбросе USB платы ненадолго пропадает
                if link: link.close()
                link = None
                time.sleep(0.05)
                continue
            text += part; out.write(part)
    if link: link.close()
    return text

def build_app(folder, target):
    """Приложение для диска: папка «Имя.app», в ней program.elf и всё, что лежит в подпапке app рядом с исходниками."""
    folder, target = Path(folder).resolve(), Path(target).resolve()
    if not (folder / "module.txt").is_file(): sys.exit(f"нет описания: {folder / 'module.txt'}")
    fields = [l.split(" ", 1) for l in (folder / "module.txt").read_text(encoding="utf-8").splitlines() if " " in l and not l.startswith("#")]
    keys = dict(fields)
    name = keys.get("name", "")
    if not re.fullmatch(r"[A-Za-z0-9_-]{1,23}", name): sys.exit("module.txt: name — до 23 латинских букв, цифр, знаков - и _")
    if keys.get("kind") != "program": sys.exit("module.txt: приложение — это kind program")
    if wrong := {"start", "restart", "provides"} & keys.keys(): sys.exit(f"module.txt: у приложения не бывает строки {', '.join(sorted(wrong))}")
    if any((HOME / top / name).exists() for top in ("modules", "tests/modules")): sys.exit(f"имя {name} занято модулем ОС")
    # Какие права приложению можно дать, решает служба programs: список — у неё.
    known = re.findall(r'"([a-z.]+)"', re.search(r"const POSSIBLE[^=]*=\s*\[(.*?)\]", (HOME / "modules/programs/src/app.rs").read_text(encoding="utf-8"), re.S)[1])
    for key, value in fields:
        if key == "right" and value not in known: sys.exit(f"module.txt: право {value} приложениям не дают. Можно: {', '.join(known)}")
    themes = re.findall(r'"([a-z]+)"', re.search(r"const THEMES[^=]*=\s*\[(.*?)\]", (HOME / "modules/programs/src/app.rs").read_text(encoding="utf-8"), re.S)[1])
    if keys.get("theme", themes[0]) not in themes: sys.exit(f"module.txt: темы {keys['theme']} нет. Есть: {', '.join(themes)}")
    bundle = target / f"{folder.name}.app"
    if bundle.exists() and not (bundle / "program.elf").is_file(): sys.exit(f"это не прежняя сборка приложения, не трогаю: {bundle}")
    if bundle.is_relative_to(folder): sys.exit("готовое приложение — не внутрь его же исходников")
    copy = SOURCE / "apps" / name             # рядом с папками ОС: отсюда видны ../../abi и ../../sdk
    if copy.exists(): shutil.rmtree(copy)     # осталось от прошлой сборки этого же приложения
    shutil.copytree(folder, copy, ignore=shutil.ignore_patterns("app", "target", ".git"))
    BUILD.mkdir(parents=True, exist_ok=True)
    ready = build_module(copy, None)
    if ready.stat().st_size > 8 << 20: sys.exit("program.elf больше 8 МБ: ОС такой не запустит")
    if bundle.exists(): shutil.rmtree(bundle)  # прежняя сборка этого же приложения
    if (folder / "app").is_dir(): shutil.copytree(folder / "app", bundle)
    else: bundle.mkdir(parents=True)
    if (bundle / "program.elf").exists(): sys.exit("в подпапке app уже есть program.elf: его делает сборка")
    shutil.copyfile(ready, bundle / "program.elf")
    size = sum(p.stat().st_size for p in bundle.rglob("*") if p.is_file())
    print(f"{bundle}: программа {ready.stat().st_size} байт, всего {size}")

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--app", help="собрать приложение из этой папки"); parser.add_argument("--out", default=str(STAGE / "apps"), help="куда положить готовое приложение")
    parser.add_argument("--test", action="store_true"); parser.add_argument("--flash", action="store_true")
    parser.add_argument("--extra", help="папка с дополнительными модулями: путь без пробелов")
    parser.add_argument("--without", default="", help="каких модулей в пакет не класть, через запятую")
    parser.add_argument("--board", help="записать на плату её описание: имя файла из boards без .txt")
    parser.add_argument("--version", default=(HOME / "VERSION").read_text(encoding="ascii").strip(), help="другая версия — для проверки обновления")
    parser.add_argument("--publish", action="store_true", help="положить выпуск в папку Release репозитория")
    parser.add_argument("--port", default="COM15"); parser.add_argument("--run", type=int, default=0); parser.add_argument("--stop", default="=== DONE")
    options = parser.parse_args()
    started = time.time()
    if options.publish and (options.test or options.extra or options.without): sys.exit("выпуск — только полный набор модулей и без проверочных: --publish не вместе с --test, --extra и --without")
    notes = (HOME / "NOTES").read_text(encoding="ascii").splitlines()
    if len("\n".join(notes)) > 999: sys.exit("NOTES длиннее 999 букв: ОС показала бы их не до конца")  # struct update_offer
    rust_abi.update(HOME)
    sync()
    if options.app: return build_app(options.app, options.out)
    kernel = build_kernel()
    BUILD.mkdir(parents=True, exist_ok=True)
    folders = sorted(p.parent for p in (SOURCE / "modules").glob("*/module.txt"))
    if options.test: folders += sorted(p.parent for p in (SOURCE / "tests/modules").glob("*/module.txt"))
    if options.extra: folders += sorted(p.parent for p in Path(options.extra).glob("*/module.txt"))
    folders = [f for f in folders if f.name not in options.without.split(",")]
    victims = [f for name in ("victim", "rusty", "enemy", "soup", "guest", "appcheck") for f in folders if f.name == name]  # их файлы лежат внутри программы check, поэтому собираются первыми
    for folder in victims: build_module(folder, kernel)
    with concurrent.futures.ThreadPoolExecutor(4) as pool: ready = list(pool.map(lambda f: build_module(f, kernel), [f for f in folders if f not in victims]))
    if not re.fullmatch(r"\d{1,3}\.\d{1,3}\.\d{1,3}", options.version): sys.exit("версия — три числа через точку, например 0.2.0")
    core = (kernel / "kernel.bin").read_bytes()
    whole, build = pack(ready, STAGE / "mods0.bin", options.version, core)
    release(core, whole, options.version, build, STAGE / "os.bin", notes)
    if options.publish: publish(options.version)
    print(f"ОС {options.version}, сборка {build:08X}: ядро {len(core)} байт, модулей {len(ready)}, пакет {len(whole)} байт, {time.time() - started:.0f} с")
    if options.flash:
        extra = []
        if options.board:
            board = (SOURCE / f"boards/{options.board}.txt").read_bytes()
            if len(board) >= 4096: sys.exit("описание платы длиннее 4095 байтов")
            if not board.splitlines()[0].isascii(): sys.exit("название платы идёт в журнал и на экран: оно должно быть на английском")
            (STAGE / "board.bin").write_bytes(board.ljust(4096, b"\0"))
            extra = [hex(BOARD_ADDRESS), STAGE / "board.bin"]
        run([sys.executable, "-B", "-m", "esptool", "--chip", "esp32s31", "--port", options.port, "--before", "default-reset", "--after", "watchdog-reset",
             "write-flash", "@flash_args", hex(PACK_ADDRESS), STAGE / "mods0.bin", *extra], cwd=kernel)
    if options.run:
        text = console(options.port, options.run, options.stop, STAGE / "console.log")
        start = text.find("OS kernel")
        print(text[max(0, text.rfind("\n", 0, start)):] if start >= 0 else text[-4000:])

if __name__ == "__main__":
    try: main()
    except SystemExit as stop:  # всё — в один поток вывода: PowerShell портит строки из потока ошибок
        if isinstance(stop.code, str): print(stop.code); sys.exit(1)
        raise
