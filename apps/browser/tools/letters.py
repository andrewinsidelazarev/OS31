"""Таблицы знаков Unicode для `\\p{…}` в регулярных выражениях: разряд каждого знака и его письменность. Данные — из Python.

Письменностей в Python нет, но она стоит первым словом в имени знака: `CYRILLIC SMALL LETTER A`."""
import sys, unicodedata

KINDS = 'Lu Ll Lt Lm Lo Mn Mc Me Nd Nl No Pc Pd Ps Pe Pi Pf Po Sm Sc Sk So Zs Zl Zp Cc Cf Cs Co Cn'.split()
SCRIPTS = 'Latin Greek Cyrillic Armenian Hebrew Arabic Devanagari Bengali Tamil Thai Georgian Ethiopic Hiragana Katakana Han Hangul'.split()
FIRST = {name.upper(): at for at, name in enumerate(SCRIPTS)} | {'CJK': SCRIPTS.index('Han'), 'KANGXI': SCRIPTS.index('Han')}


def script(code):
    letter = chr(code)
    if unicodedata.category(letter)[0] not in 'LMN':
        return None
    words = unicodedata.name(letter, '').split()
    if words[:1] in (['HALFWIDTH'], ['FULLWIDTH'], ['MODIFIER'], ['OLD']):
        words = words[1:]
    if 0x2160 <= code <= 0x2188:                          # римские цифры — латиница, хотя слова этого в имени нет
        return SCRIPTS.index('Latin')
    return FIRST.get(words[0]) if words else None


def runs(value):
    """Отрезки одинаковых значений: (начало, значение)."""
    out = []
    for code in range(0x110000):
        now = value(code)
        if not out or out[-1][1] != now:
            out.append((code, now))
    return out


kinds = runs(lambda code: KINDS.index(unicodedata.category(chr(code))))
scripts = runs(script)
lines = ['// Собрано программой tools/letters.py, руками не править.', '', '/// Начало отрезка << 5 | разряд всех его знаков (место в `KINDS`).', f'pub const LETTERS: [u32; {len(kinds)}] = [']
text = [str(start << 5 | kind) for start, kind in kinds]
lines += ['    ' + ', '.join(text[at:at + 16]) + ',' for at in range(0, len(text), 16)] + ['];']
lines += [f'pub const KINDS: [&str; {len(KINDS)}] = [' + ', '.join(f'"{one}"' for one in KINDS) + '];']
parts = [(start, scripts[at + 1][0] - 1, kind) for at, (start, kind) in enumerate(scripts[:-1]) if kind is not None]
lines += ['/// Письменность: первый знак, последний, номер в `SCRIPTS`.', f'pub const WRITINGS: [(u32, u32, u8); {len(parts)}] = [']
text = [str(one) for one in parts]
lines += ['    ' + ', '.join(text[at:at + 8]) + ',' for at in range(0, len(text), 8)] + ['];']
lines += [f'pub const SCRIPTS: [&str; {len(SCRIPTS)}] = [' + ', '.join(f'"{one}"' for one in SCRIPTS) + '];']
with open(sys.argv[1], 'w', encoding='utf-8', newline='\n') as out:
    out.write('\n'.join(lines) + '\n')
print(len(kinds), 'отрезков разрядов,', len(parts), 'письменностей, Unicode', unicodedata.unidata_version)
