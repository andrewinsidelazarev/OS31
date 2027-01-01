"""Таблица мнемоник HTML (`&nbsp;`, `&copy;`…) для браузера: одна строка, записи отсортированы. Данные — из Python."""
import html.entities, sys

lines = []
for name, value in html.entities.html5.items():
    # `&copy` без точки с запятой читается лишь у старых мнемоник: они помечены восклицательным знаком.
    if name.endswith(';'):
        old = name[:-1] in html.entities.html5
        lines.append((name[:-1].encode(), ('!' if old else ' ') + value))
lines.sort()
text = ''.join(f'{name.decode()}{value}\n' for name, value in lines if '\n' not in value)
with open(sys.argv[1], 'w', encoding='utf-8', newline='\n') as out:
    out.write(text)
print(len(lines), len(text.encode()))
