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
import argparse, concurrent.futures, datetime, filecmp, hashlib, json, os, re, shutil, struct, subprocess, sys, time, tomllib, zlib
from pathlib import Path
import rust_abi

sys.stdout.reconfigure(encoding="utf-8")
HOME = Path(__file__).resolve().parents[1]
STAGE = Path("E:/zx/cache/tmp/s31os")
SOURCE, BUILD = STAGE / "source", STAGE / "modules"
# Большие программы — «Тексты» из OS31-Office, браузер из TSafari-OS31 — в ОС не входят: их место на карте, в папке SYSTEM31/APPS, а собирает
# их app.ps1. На диске самой ОС лежит то, без чего она не живёт без карт, и при обновлении там должны встать рядом два набора: прежний и новый.
# Взять программу из соседней папки в эту сборку всё же можно: переменная OS_OUTSIDE, пути через точку с запятой. В выпуск (--publish) она не пойдёт.
OUTSIDE = [Path(one) for one in os.environ["OS_OUTSIDE"].split(";")] if os.environ.get("OS_OUTSIDE") else []
PACK_ADDRESS, PACK_LIMIT, KERNEL_LIMIT, BOARD_ADDRESS = 0x410000, 0x600000, 0x200000, 0xD000
CHIP = ["-march=rv32imafcb_zicsr_zifencei_zaamo_zalrsc_zcb", "-mabi=ilp32f"]
# Без буквы a, то есть без атомарных команд: на этом чипе в программах они теряют данные. Вместо них
# компилятор вызывает функции из sdk/atomic.c.
USER = ["-march=rv32imfcb_zicsr_zifencei_zcb", "-mabi=ilp32f"]
COMMON = ["-Os", "-g", "-ffunction-sections", "-fdata-sections", "-Wall", "-Wextra", "-Wno-missing-field-initializers", "-Wno-unused-parameter"]

def run(command, **options):
    result = subprocess.run([str(c) for c in command], capture_output=True, text=True, encoding="utf-8", errors="replace", **options)
    if result.returncode:
        lines = [l for l in (result.stdout + result.stderr).splitlines() if len(l) < 1500 and "ccache" not in l[:8]]
        errors = [l for l in lines if "error:" in l or "undefined" in l or "ld.exe:" in l or "FAILED" in l]
        sys.exit("\n".join((errors or lines)[-25:]) + f"\nне собралось: {command[0]}")
    return result.stdout

def sync(outside=()):
    """Копируются только изменившиеся файлы: тогда ninja не пересобирает остальное. Программы из соседних репозиториев (outside) ложатся в
    копию рядом со своими, в apps: оттуда им видны ../../sdk и ../../abi. В сам репозиторий ОС их исходники не попадают."""
    wanted = {p.relative_to(HOME): p for p in HOME.rglob("*") if p.is_file()}
    for folder in outside:
        if (HOME / "apps" / folder.name).exists(): sys.exit(f"apps/{folder.name} уже есть в ОС: программу с тем же именем из {folder} взять нельзя")
        skip = {"target", ".git", "app"}       # то же, что не берёт и сборка одного приложения (build_app)
        wanted |= {Path("apps") / folder.name / p.relative_to(folder): p for p in folder.rglob("*") if p.is_file() and not skip & set(p.relative_to(folder).parts[:-1])}
    for name, source in wanted.items():
        target = SOURCE / name
        if not target.exists() or not filecmp.cmp(source, target, shallow=False):
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, target)
    for old in [p for p in SOURCE.rglob("*") if p.is_file() and p.relative_to(SOURCE) not in wanted]:
        old.unlink()  # только в копии: файла больше нет в проекте

def outside_apps(publish):
    """Какие программы из соседних репозиториев войдут в эту сборку."""
    found = []
    for folder in OUTSIDE:
        if not (folder / "module.txt").is_file(): print(f"нет {folder}: ОС собирается без программы {folder.name}")
        elif publish: print(f"выпуск: программа {folder.name} из {folder.parent.name} в него не входит")
        else: found.append(folder)
    return found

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

def deepest_stack(listing):
    """Сколько стека займёт самая длинная цепочка вызовов — и какие функции в ней самые прожорливые.

    Считаем по командам, которые отодвигают указатель стека. Вызовов по указателю здесь не видно, поэтому нужен запас. На ПК такой
    ошибки не заметить: стек там в десятки раз просторнее."""
    frames, calls, names, number, here = {}, {}, {}, {}, 0
    for line in listing.splitlines():
        if start := re.match(r"([0-9a-f]+) <(.*)>:$", line):
            here, number = int(start[1], 16), {}
            names[here], frames[here], calls[here] = start[2], 0, set()
            continue
        words = line.split("\t")
        if len(words) < 4: continue
        code, rest = words[2].strip(), words[3].split()[0].split(",")
        if code == "addi" and rest[:2] == ["sp", "sp"] and rest[2][0] == "-": frames[here] -= int(rest[2])
        elif code == "lui": number[rest[0]] = int(rest[1], 16) << 12
        elif code == "li": number[rest[0]] = int(rest[1])
        elif code == "addi" and rest[1] in number: number[rest[0]] = number[rest[1]] + int(rest[2])
        elif code == "sub" and rest[:2] == ["sp", "sp"]: frames[here] += number.get(rest[2], 0)
        elif code in ("jal", "j") and re.fullmatch(r"[0-9a-f]+", rest[-1]): calls[here].add(int(rest[-1], 16))
    ready, busy = {}, set()
    def go(at):
        if at in ready: return ready[at]
        if at in busy or at not in frames: return 0, ()
        busy.add(at)
        below = max(map(go, calls[at]), key=lambda way: way[0], default=(0, ()))
        busy.remove(at)
        ready[at] = frames[at] + below[0], (at, *below[1])
        return ready[at]
    size, way = max(map(go, frames), key=lambda way: way[0], default=(0, ()))
    return size, [f"{names[at]} — {frames[at]}" for at in sorted(way, key=lambda at: -frames[at])[:3]]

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
    if result.returncode: sys.exit(result.stderr[:6000] + f"\nне собралось: {name}")
    return target / "esp32s31/release" / f"lib{name.replace('-', '_')}.a"

# Паспорт программы: что она рассказывает о себе человеку. Пишут его в том же module.txt, а в файл программы он ложится своим разделом: ядро
# незнакомых слов в описании не прощает, и в прежних выпусках ОС программа с паспортом не запустилась бы (abi/programs.h, PROGRAMS_PASSPORT).
PASSPORT = {"title", "tags", "genre", "icon", "opens", "author", "license", "repository", "download", "date"}
ICONS = ("files", "settings", "console", "music", "viewer", "texts")               # собственные знаки программ: design/export/app_icons.c, app_…

def split_passport(name, text):
    """Разделить module.txt на описание для ядра и паспорт. Ошибку автору лучше увидеть при сборке, чем человеку на экране."""
    own, passport = [], {}
    for line in text.splitlines():
        # Лишний пробел или табуляцию ядро и сборщик могли бы понять по-разному, а права — не то место, где это можно.
        if line.strip() and not line.startswith("#") and not re.match(r"[a-z.0-9-]+ \S", line): sys.exit(f"{name}/module.txt: «{line}» — нужно слово, один пробел и значение")
        key, _, value = line.partition(" ")
        if key.split(".")[0] not in PASSPORT or line.startswith("#"): own.append(line); continue
        value = value.strip()
        if not value: sys.exit(f"{name}/module.txt: у {key} нет значения")
        if key in passport: sys.exit(f"{name}/module.txt: {key} написано дважды")
        if "." in key and not re.fullmatch(r"(title|tags)\.[a-z0-9-]{1,16}", key): sys.exit(f"{name}/module.txt: непонятная строка {key}")
        if len(line.encode()) > 500: sys.exit(f"{name}/module.txt: строка {key} длиннее 500 байтов")
        passport[key] = value
    if not passport: return text, {}
    if "title" not in passport: sys.exit(f"{name}/module.txt: в паспорте нужно имя программы — строка title")
    english = passport.get("title.en", passport["title"])
    if not english.isascii(): sys.exit(f"{name}/module.txt: имя «{passport['title']}» не английское — нужна и строка title.en с английским")
    if (genre := passport.get("genre", "a")) and not re.fullmatch(r"[a-z][a-z0-9-]{0,22}", genre): sys.exit(f"{name}/module.txt: genre — одно слово малыми латинскими буквами")
    if not re.fullmatch(r"[a-z0-9]{1,8}( [a-z0-9]{1,8})*", passport.get("opens", "x")): sys.exit(f"{name}/module.txt: opens — расширения имён через пробел, малыми буквами и без точек")
    if passport.get("icon", ICONS[0]) not in ICONS: sys.exit(f"{name}/module.txt: icon — один из значков программ: {', '.join(ICONS)}")
    for key in ("repository", "download"):
        # Скачивать без защиты можно только у себя дома: так же решает и служба programs, когда сверяет (check.rs, trusted).
        home = key == "download" and re.match(r"http://[a-z0-9.-]+\.local[:/]", passport.get(key, ""))
        if not home and not passport.get(key, "https://x").startswith("https://"): sys.exit(f"{name}/module.txt: {key} — адрес, который начинается с https://")
    if "date" in passport: datetime.date.fromisoformat(passport["date"])
    return "\n".join(own) + "\n", passport

def stamp(name, passport, ready):
    """Дописать номер сборки и дату. Номер — сумма готового файла: тот же код — тот же номер. Дату выпуска автор может назвать сам, иначе это день,
    когда программа стала такой: пока код прежний, не меняется и дата, а с ней и файл."""
    known, build = STAGE / "dates" / f"{name}.txt", f"{zlib.crc32(ready.read_bytes() + repr(sorted(passport.items())).encode()):08X}"
    before = known.read_text(encoding="ascii").split() if known.exists() else []
    date = passport.get("date") or (before[1] if before and before[0] == build else datetime.date.today().isoformat())
    known.parent.mkdir(parents=True, exist_ok=True)
    known.write_text(f"{build} {date}", encoding="ascii")
    return "".join(f"{key} {value}\n" for key, value in {**passport, "date": date, "build": build}.items())

def kernel_limit(what):
    """Граница из самого ядра (kernel/main/module.hpp): need_limit, provide_limit, interface_limit."""
    return int(re.search(rf"\b{what}_limit = (\d+)", (HOME / "kernel/main/module.hpp").read_text(encoding="utf-8")).group(1))

def build_module(folder, kernel):
    """Собрать один модуль: его .c и .cpp плюс то, что названо в sources.txt, или пакет Cargo."""
    text, passport = split_passport(folder.name, (folder / "module.txt").read_text(encoding="utf-8"))
    fields = dict(l.split(" ", 1) for l in text.splitlines() if " " in l and not l.startswith("#"))
    # Тех же границ держится ядро (module.cpp, module.hpp): модуль с негодным описанием оно пропустит, а узнать это лучше сейчас.
    words = [l.split(" ")[0] for l in text.splitlines()]
    long = next((l for l in text.splitlines() if len(l.encode()) > 127), "")
    if long: sys.exit(f"{folder.name}/module.txt: строка длиннее 127 байтов (русская буква — два): {long}")
    if words.count("needs") + words.count("wants") > kernel_limit("need") or words.count("provides") > kernel_limit("provide"):
        sys.exit(f"{folder.name}/module.txt: не больше {kernel_limit('need')} needs и wants и {kernel_limit('provide')} provides")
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
        listing = run([tool("objdump"), "-d", full])
        need, greedy = deepest_stack(listing)
        stack = int(fields.get("stack", "16K").rstrip("K")) * 1024
        if need > stack * 6 // 10:
            sys.exit(f"{folder.name}: цепочка вызовов займёт {need} байтов стека из {stack}, а нужен запас. Больше всех берут: {'; '.join(greedy)}")
        if lossy := lossy_atomics(listing):
            sys.exit(f"{folder.name}: попали команды, которые здесь теряют данные (sdk/atomic.c): {', '.join(lossy)}")
    ready = BUILD / f"{folder.name}.elf"
    version = re.search(r"#define OS_ABI_VERSION (\d+)", (SOURCE / "abi/os_abi.h").read_text(encoding="utf-8"))[1]
    (out / "description").write_text(f"abi {version}\n{text}", encoding="utf-8", newline="\n")
    if len((out / "description").read_bytes()) > 4096: sys.exit(f"{folder.name}/module.txt: длиннее 4 КБ")
    # Службы — статические ELF. Загрузчику нужны PT_LOAD и .osmodule, а таблицы
    # символов для отладки остаются на ПК в .full.elf. У драйверов есть импорты.
    strip = "--strip-all" if fields["kind"] == "service" else "--strip-debug"
    run([tool("objcopy"), strip, "--add-section", f".osmodule={out / 'description'}", "--set-section-flags", ".osmodule=noload,readonly", full, ready])
    if passport:
        (out / "passport").write_text(stamp(folder.name, passport, ready), encoding="utf-8", newline="\n")
        if len((out / "passport").read_bytes()) > 8192: sys.exit(f"{folder.name}/module.txt: паспорт длиннее 8 КБ")
        run([tool("objcopy"), "--add-section", f".osabout={out / 'passport'}", "--set-section-flags", ".osabout=noload,readonly", ready])
    return ready

def pack(files, target, version, kernel, system=b""):
    entries, data, at = b"", b"", 0
    base = 48 + 36 * len(files)
    base += -base % 64
    for file in files:
        body = file.read_bytes()
        entries += struct.pack("<24sIII", file.stem.encode(), base + at, len(body), zlib.crc32(body))
        data += body + bytes(-len(body) % 64)
        at = len(data)
    build = zlib.crc32(data, zlib.crc32(entries, zlib.crc32(kernel, zlib.crc32(version.encode()))))
    # Файлы для диска ОС (модули форматов, приложения) — тоже часть сборки: изменились они — номер сборки другой. Иначе после
    # правки одного «Просмотра» ОС сказала бы «та же сборка», хотя на диск легло новое.
    if system: build = zlib.crc32(system, build)
    checked = struct.pack("<24sI", version.encode(), build) + entries
    whole = (struct.pack("<8sIII", b"OSMODS2\0", len(files), base + len(data), zlib.crc32(checked)) + checked).ljust(base, b"\0") + data
    if len(whole) > PACK_LIMIT: sys.exit("пакет модулей не помещается в свой раздел")
    target.write_bytes(whole)
    return whole, build

def format_files(folders, kernel, taken):
    """Модули форматов (os/formats): что должно лежать на диске ОС, путь от корня /sys → содержимое.

    Модуль формата — программа без прав: ей можно только то, что даёт служба formats (abi/codec.h). Здесь это проверяется до сборки."""
    files = {}
    for folder in folders:
        name = folder.name
        lines = [l.split() for l in (folder / "module.txt").read_text(encoding="utf-8").splitlines() if l.strip() and not l.startswith("#")]
        keys = {l[0]: l[1] for l in lines}
        if keys.get("name") != name or keys.get("kind") != "program": sys.exit(f"formats/{name}/module.txt: name {name} и kind program")
        if name in taken: sys.exit(f"formats/{name}: так уже зовут модуль ОС")
        if wrong := [" ".join(l) for l in lines if l[0] in ("right", "provides", "start", "restart", "wants") or (l[0] == "needs" and not l[1].startswith("codec."))]:
            sys.exit(f"formats/{name}/module.txt: модулю формата этого нельзя: {'; '.join(wrong)}")
        if not any(l[0] == "needs" for l in lines): sys.exit(f"formats/{name}/module.txt: нужна строка needs codec.<вид> 1.0")
        ready = build_module(folder, kernel)
        if ready.stat().st_size > 8 << 20: sys.exit(f"formats/{name}: program.elf больше 8 МБ: ОС такой не запустит")
        home = f"SYSTEM31/FORMATS/{name.upper()}.format"
        files[f"{home}/format.txt"] = (folder / "format.txt").read_bytes()
        files[f"{home}/program.elf"] = ready.read_bytes()
        for extra in sorted(folder.glob("disk/*")): files[f"{home}/{extra.name}"] = extra.read_bytes()    # свои файлы модуля: CODEC_FILE
    return files

def app_files(folders, kernel, taken):
    """Приложения самой ОС (os/apps): папка «Имя.app» на диске ОС, в SYSTEM31/APPS. Всё большое, без чего ОС запустится, лежит
    не в пакете модулей, а файлами: место во flash-пакете кончается. Служба programs таким приложениям доверяет без вопросов."""
    known = re.findall(r'"([a-z.]+)"', re.search(r"const POSSIBLE[^=]*=\s*\[(.*?)\]", (SOURCE / "modules/programs/src/app.rs").read_text(encoding="utf-8"), re.S)[1])
    files = {}
    for folder in folders:
        name = folder.name
        lines = [l.split() for l in (folder / "module.txt").read_text(encoding="utf-8").splitlines() if l.strip() and not l.startswith("#")]
        keys = {l[0]: l[1] for l in lines}
        if keys.get("name") != name or keys.get("kind") != "program": sys.exit(f"apps/{name}/module.txt: name {name} и kind program")
        if name in taken: sys.exit(f"apps/{name}: так уже зовут модуль ОС")
        allowed = known + (["disk.format"] if name == "checkdisk" else [])
        if wrong := [" ".join(l) for l in lines if l[0] in ("provides", "start", "restart") or (l[0] == "right" and l[1] not in allowed)]:
            sys.exit(f"apps/{name}/module.txt: приложению этого нельзя: {'; '.join(wrong)}")
        ready = build_module(folder, kernel)
        if ready.stat().st_size > 8 << 20: sys.exit(f"apps/{name}: program.elf больше 8 МБ: ОС такой не запустит")
        bundle = "CheckDisk" if name == "checkdisk" else name.capitalize()
        files[f"SYSTEM31/APPS/{bundle}.app/program.elf"] = ready.read_bytes()
    return files

def core_file():
    """Ядро ОС для Tang: каждый выпуск везёт его с собой. Само оно в Tang не пишется: ОС сравнит его с тем, что там лежит, и предложит записать."""
    image = (HOME.parent / "tang/firmware/os_core.bin").read_bytes()
    # То же, что проверяет перед записью служба экрана (modules/screen/src/flash.rs, is_os_core).
    if len(image) > 1 << 20 or bytes.fromhex("a5c3 0600 0000 0000 081b") not in image[:80] or b"\x0a\0\0\0VD4\x10" not in image[-64:]:
        sys.exit("tang/firmware/os_core.bin — не ядро ОС для Tang")
    return {"SYSTEM31/TANG/os_core.bin": image}

def system_part(files):
    """Часть выпуска system (abi/release.h): файлы для диска ОС. Обновление раскладывает их по /sys."""
    if len(files) > 128: sys.exit("в части system больше 128 файлов (OS_FILES_LIMIT)")
    body = b""
    for path, data in sorted(files.items()):
        raw = path.encode()
        if len(raw) > 200 or not path.startswith("SYSTEM31/"): sys.exit(f"часть system: негодный путь {path}")
        # Проверяем сами байты для образа: при одновременной сборке файл на диске уже мог измениться.
        if path.endswith("/program.elf") and (len(data) < 52 or not data.startswith(b"\x7fELF\x01\x01\x01")):
            sys.exit(f"часть system: {path} — нет заголовка ELF32 ({len(data)} байт)")
        body += struct.pack("<II", len(raw), len(data)) + raw + data
    return struct.pack("<8sI", b"OSFILES\0", len(files)) + body

def release(kernel, modules, version, build, target, notes=(), system=b""):
    """Файл выпуска: заголовок struct os_release (abi/release.h) и части. Ядро — последним: без него новая копия не запустится."""
    if len(kernel) > KERNEL_LIMIT: sys.exit("ядро не помещается в свой раздел")
    parts = [(b"modules", modules), *([(b"system", system)] if system else []), (b"kernel", kernel)]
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
    # Больших букв в именах нет: имя программы — начало ключей её настроек («radio.volume»), а там их не бывает (abi/settings.h).
    if not re.fullmatch(r"[a-z0-9_-]{1,23}", name): sys.exit("module.txt: name — до 23 малых латинских букв, цифр, знаков - и _")
    if keys.get("kind") != "program": sys.exit("module.txt: приложение — это kind program")
    if wrong := {"start", "restart", "provides"} & keys.keys(): sys.exit(f"module.txt: у приложения не бывает строки {', '.join(sorted(wrong))}")
    if any((HOME / top / name).exists() for top in ("modules", "tests/modules", "formats", "apps")): sys.exit(f"имя {name} занято модулем ОС")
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
    outside = [] if options.app else outside_apps(options.publish)
    sync(outside)
    if options.app: return build_app(options.app, options.out)
    kernel = build_kernel()
    BUILD.mkdir(parents=True, exist_ok=True)
    folders = sorted(p.parent for p in (SOURCE / "modules").glob("*/module.txt"))
    if options.test: folders += sorted(p.parent for p in (SOURCE / "tests/modules").glob("*/module.txt"))
    if options.extra: folders += sorted(p.parent for p in Path(options.extra).glob("*/module.txt"))
    folders = [f for f in folders if f.name not in options.without.split(",")]
    victims = [f for name in ("victim", "rusty", "enemy", "soup", "guest", "appcheck") for f in folders if f.name == name]  # их файлы лежат внутри программы check, поэтому собираются первыми
    names = [line for folder in folders for line in (folder / "module.txt").read_text(encoding="utf-8").splitlines() if line.startswith("provides ")]
    if len(names) > kernel_limit("interface"): sys.exit(f"интерфейсов у модулей {len(names)}, а ядро знает не больше {kernel_limit('interface')}")
    for folder in victims: build_module(folder, kernel)
    with concurrent.futures.ThreadPoolExecutor(4) as pool: ready = list(pool.map(lambda f: build_module(f, kernel), [f for f in folders if f not in victims]))
    if not re.fullmatch(r"\d{1,3}\.\d{1,3}\.\d{1,3}", options.version): sys.exit("версия — три числа через точку, например 0.2.0")
    core = (kernel / "kernel.bin").read_bytes()
    # Модули форматов в пакет не идут: они лежат файлами на диске ОС и приезжают частью system (abi/release.h).
    files = format_files(sorted(p.parent for p in (SOURCE / "formats").glob("*/format.txt")), kernel, {f.name for f in folders})
    files |= app_files(sorted(p.parent for p in (SOURCE / "apps").glob("*/module.txt") if (HOME / "apps" / p.parent.name / "module.txt").is_file() or p.parent.name in {f.name for f in outside}), kernel, {f.name for f in folders})
    files |= core_file()
    system = system_part(files)
    whole, build = pack(ready, STAGE / "mods0.bin", options.version, core, system)
    release(core, whole, options.version, build, STAGE / "os.bin", notes, system)
    if options.publish: publish(options.version)
    print(f"ОС {options.version}, сборка {build:08X}: ядро {len(core)} байт, модулей {len(ready)}, пакет {len(whole)} байт, "
          f"файлов для /sys {len(files)} на {len(system)} байт, {time.time() - started:.0f} с")
    if options.flash: print("Файлы для /sys кабель не пишет: после него отправьте этот же выпуск обновлением (tools/send.ps1).")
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
