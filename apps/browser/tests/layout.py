"""Раскладка против настоящего браузера.

Страницы из tests/pages/layout открывает пробная программа и отвечает, где стоит каждый элемент. Рядом лежат ответы настоящего браузера
(tests/pages/layout/expect/*.json, их сохраняет функция keep из rects.js). Расхождение больше полуточки — ошибка.

    python tests/layout.py [страница…]        нужен посредник: python tools/webcache.py папка
"""
import json, os, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
PROBE = os.environ.get('PROBE', os.path.join(HERE, '..', 'target', 'release', 'probe.exe' if os.name == 'nt' else 'probe'))
EXPECT = os.path.join(HERE, 'pages/layout/expect')
PORT = os.environ.get('TSAFARI_TEST_PORT', '8737')
pages = sys.argv[1:] or ['block', 'inline', 'flex', 'grid', 'table', 'place']


def run(page):
    return page, subprocess.Popen([PROBE, '-p', PORT, '-t', '10', '-e', 'JSON.stringify(rects())', f'http://test/layout/{page}.html'], stdout=subprocess.PIPE, stderr=subprocess.STDOUT)


bad = 0
for page, process in [run(page) for page in pages]:
    text = process.communicate(timeout=60)[0].decode('utf-8', 'replace')
    line = next((line for line in text.splitlines() if line.startswith('[[')), None)
    if not line:
        print(page, 'FAILED\n', text[-1500:])
        bad += 1
        continue
    ours = json.loads(line)
    with open(f'{EXPECT}/{page}.json', encoding='utf-8') as file:
        theirs = json.load(file)
    wrong, seen = 0, {}
    if [one[0] for one in ours] != [one[0] for one in theirs]:
        print(page, 'different elements', len(ours), len(theirs))
        bad += 1
        continue
    shift = 0
    for mine, real in zip(ours, theirs):
        # Сдвиг всей страницы вниз из-за прежней ошибки за новую ошибку не считаем.
        if mine[0].startswith('section#') or mine[0].startswith('table#t') or mine[0].startswith('div#t'):
            shift = mine[2] - real[2]
        off = [a - b for a, b in zip(mine[1:], real[1:])]
        off[1] -= shift
        if max(map(abs, off)) > 0.6:
            wrong += 1
            print(f'  {page} {mine[0][:60]:60} ours {mine[1:]}  real {real[1:]}')
    bad += wrong
    print(f'{page}: {len(ours)} elements, {wrong} wrong')
sys.exit(bool(bad))
