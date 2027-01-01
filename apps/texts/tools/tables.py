"""Таблицы однобайтных кодировок для ядра: engine/src/codepages.rs.

    python tools/tables.py

Простой текст программа читает в трёх русских кодировках; остальные нужны RTF: старые файлы пишут ими буквы.

В CP1251 (Windows), CP866 (DOS) и KOI8-R (Unix) буква — один байт. Байты до 128 у всех одинаковы (латиница, цифры), а
старшие 128 у каждой свои. Таблицы берём у Python: он знает эти кодировки точно. Байты, которым знак не назначен,
становятся U+FFFD («знак вопроса в ромбе»).
"""
from pathlib import Path

OUT = Path(__file__).resolve().parents[1] / "engine" / "src" / "codepages.rs"
PAGES = [("CP1251", "cp1251", "Windows-1251: русская Windows"), ("CP866", "cp866", "DOS 866: русская MS-DOS, с рамками из чёрточек"), ("KOI8R", "koi8_r", "KOI8-R: Unix и старая почта"),
         ("CP1250", "cp1250", "Windows-1250: Центральная Европа"), ("CP1252", "cp1252", "Windows-1252: Западная Европа"), ("CP1253", "cp1253", "Windows-1253: греческая"),
         ("CP1254", "cp1254", "Windows-1254: турецкая"), ("CP1257", "cp1257", "Windows-1257: Балтия"), ("CP437", "cp437", "DOS 437: США"), ("CP850", "cp850", "DOS 850: Западная Европа"),
         ("CP852", "cp852", "DOS 852: Центральная Европа"), ("MACROMAN", "mac_roman", "Mac: Западная Европа"), ("MACCYR", "mac_cyrillic", "Mac: кириллица")]

text = ["//! Создано tools/tables.py — не править руками.\n//!\n//! Старшие половины однобайтных кодировок: какой знак Unicode стоит за байтами 128–255.\n"]
for name, codec, about in PAGES:
    codes = [ord(bytes([byte]).decode(codec, errors="replace")) for byte in range(128, 256)]
    rows = "\n".join("    " + " ".join(f"0x{code:04X}," for code in codes[row:row + 12]) for row in range(0, 128, 12))
    text.append(f"\n/// {about}.\npub static {name}: [u16; 128] = [\n{rows}\n];\n")
OUT.write_text("".join(text), encoding="utf-8", newline="\n")
print(OUT, sum(len(part) for part in text), "байтов")
