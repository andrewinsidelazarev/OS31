"""Таблица составных букв для браузера: «é» = «e» + знак ударения. Данные — из Unicode, который знает сам Python."""
import sys, unicodedata

pairs = []
for code in range(0xC0, 0x10000):
    if 0xAC00 <= code < 0xD7A4 or 0xD800 <= code < 0xE000:
        continue
    text = unicodedata.decomposition(chr(code))
    if not text or text.startswith('<'):
        continue
    parts = [int(part, 16) for part in text.split()]
    # Только буквы с одним знаком из общего набора: их и ищут, когда убирают ударения.
    if len(parts) == 2 and 0x300 <= parts[1] < 0x370 and unicodedata.normalize('NFC', chr(code)) == chr(code) and parts[0] < 0x10000:
        pairs.append((code, *parts))
lines, line = [], '   '
for pair in pairs:
    item = ' (0x%X, 0x%X, 0x%X),' % pair
    if len(line) + len(item) > 158:
        lines.append(line)
        line = '   '
    line += item
lines.append(line)
with open(sys.argv[1], 'w', encoding='utf-8', newline='\n') as out:
    out.write('//! Составные буквы: сама буква, основа, знак. Файл создаёт tools/compose.py — руками его не правят.\n')
    out.write('#[rustfmt::skip]\npub const PAIRS: &[(u16, u16, u16)] = &[\n' + '\n'.join(lines) + '\n];\n')
print(len(pairs))
