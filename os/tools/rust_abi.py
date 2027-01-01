"""Договоры ОС для Rust: из заголовков abi/*.h делает sdk/rust/src/abi.rs.

Числа и структуры записаны один раз — в заголовках C. Здесь они только переводятся, поэтому Rust и C не
могут разойтись. Понимает ровно то, что в заголовках есть: #define с числом или строкой, enum и простые структуры.
Встретил незнакомое — останавливает сборку, а не пропускает молча.
"""
import re, sys

FILES = ("os_abi.h", "block.h", "files.h", "settings.h", "evo.h", "xmem.h", "evo_spi.h", "input.h", "clock.h", "evo_sound.h", "wc.h", "evorun.h", "link.h", "radio.h", "wifi.h", "hci.h", "bluetooth.h", "net.h", "tls.h", "crypto.h", "release.h", "slots.h", "update.h", "led.h", "light.h", "serial.h", "journal.h", "share.h", "programs.h", "pcm.h", "audio.h", "tang.h", "screen.h", "app.h", "shell.h", "picture.h", "lastlog.h", "nettime.h", "clipboard.h", "weather.h", "formats.h", "codec.h", "archive.h", "text.h", "music.h", "library.h", "shelf.h", "inside.h", "thermometer.h", "video.h")  # os_driver.h — только для драйверов, они на C++
TYPES = {"uint8_t": "u8", "uint16_t": "u16", "int16_t": "i16", "uint32_t": "u32", "int8_t": "i8", "int32_t": "i32", "char": "u8", "const void*": "*const c_void", "void*": "*mut c_void"}
WIDTHS = {"u8": 1, "i8": 1, "u16": 2, "i16": 2, "u32": 4, "i32": 4}
KEYWORDS = {"in", "type", "move", "ref", "match", "loop", "box"}

def number(text):
    return int(text.rstrip("uU"), 0)

def translate(folder):
    out = ["// Сделано из abi/*.h программой tools/rust_abi.py. Руками не править: сборка перепишет.",
           "// Что значит каждое число и поле — написано в заголовках.",
           "#![allow(non_camel_case_types, missing_docs)]", "use core::ffi::c_void;", ""]
    known, errors = {}, []
    plain = dict(WIDTHS)  # структуры из одних чисел и без пустых мест внутри: имя -> размер; выравнивание — в whole
    whole = dict(WIDTHS)
    for file in FILES:
        text = (folder / file).read_text(encoding="utf-8")
        text = re.sub(r"/\*.*?\*/|//[^\n]*", "", text, flags=re.S)
        text = re.sub(r"#ifdef __cplusplus.*?#endif", "", text, flags=re.S)
        out.append(f"// ---- {file} ----")
        def define(match):
            name, value = match[1], match[2].strip()
            if value[0] == '"':
                out.append(f"pub const {name}: &str = {value};")
                return ""
            known[name] = number(value)
            out.append(f"pub const {name}: u32 = {value.rstrip('uU')};")
            return ""
        text = re.sub(r"#(pragma|include)[^\n]*|#define \w+\([^\n]*", "", text)  # макросы с параметрами Rust не нужны
        text = re.sub(r"#define (\w+)[ \t]+([^\n]+)", define, text)
        def enum(match):
            items, value = [], -1
            for item in filter(None, (i.strip() for i in match[1].split(","))):
                name, _, given = (p.strip() for p in item.partition("="))
                value = number(given) if given else value + 1
                items.append((name, value))
            kind = "i32" if any(v < 0 for _, v in items) else "u32"
            for name, value in items:
                known[name] = value
                out.append(f"pub const {name}: {kind} = {value};")
                if name.startswith("OS_E_"): errors.append(name)
            return ""
        text = re.sub(r"enum \{(.*?)\};", enum, text, flags=re.S)
        def struct(match):
            fields, open_end, size_now, widest = [], False, 0, 1  # size_now = None — есть указатель или пустое место
            for line in filter(None, (l.strip() for l in match[2].split(";"))):
                kind, names = re.fullmatch(r"((?:const |struct )?\w+\*?)\s+(.+)", line, flags=re.S).groups()
                for name in names.split(","):
                    name, size = re.fullmatch(r"(\w+)(\[\w*\])?", name.strip()).groups()
                    rust = kind.split()[1] if kind.startswith("struct ") else TYPES[kind]
                    count = 1
                    if rust not in plain or (size_now or 0) % whole[rust]: size_now = None
                    elif size == "[]": size_now = None
                    else:
                        count = (known.get(size[1:-1]) or number(size[1:-1])) if size else 1
                        if size_now is not None: size_now, widest = size_now + plain[rust] * count, max(widest, whole[rust])
                    if size == "[]": rust, open_end = f"[{rust}; 0]", True
                    elif size: rust = f"[{rust}; {known.get(size[1:-1]) or number(size[1:-1])}]"
                    fields.append(f"    pub {'r#' if name in KEYWORDS else ''}{name}: {rust},")
            out.extend(["#[repr(C)]", "#[derive(Clone, Copy)]", f"pub struct {match[1]} {{", *fields, "}"])
            if not open_end:  # все поля — числа и указатели, нули для них годятся
                out.append(f"impl Default for {match[1]} {{ fn default() -> Self {{ unsafe {{ core::mem::zeroed() }} }} }}")
            if size_now and size_now % widest == 0:
                plain[match[1]], whole[match[1]] = size_now, widest
                out.append(f"unsafe impl crate::Plain for {match[1]} {{}}")
            return ""
        text = re.sub(r"struct (\w+) \{(.*?)\};", struct, text, flags=re.S)
        if text.strip(): sys.exit(f"{file}: tools/rust_abi.py не понимает: {text.strip()[:200]}")
        out.append("")
    out.append("pub(crate) const ERRORS: &[(i32, &str)] = &[")
    out.extend(f'    ({name}, "{name}"),' for name in errors)
    out.append("];")
    return "\n".join(out) + "\n"

def update(home):
    """Переписать abi.rs, если заголовки изменились."""
    target, text = home / "sdk/rust/src/abi.rs", translate(home / "abi")
    if not target.exists() or target.read_text(encoding="utf-8") != text: target.write_text(text, encoding="utf-8", newline="\n")
