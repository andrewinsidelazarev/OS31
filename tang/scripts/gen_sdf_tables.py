#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""
Таблицы блока круглых фигур (rtl/os_sdf.sv) — в блоки BSRAM ПЛИС через $readmemh.

Запуск (из папки tang):  python -I scripts/gen_sdf_tables.py
Пишет rtl/os_sdf_sqrt.hex и rtl/os_sdf_prof.hex и печатает проверку точности.

1. КОРЕНЬ (os_sdf_sqrt.hex, 512 слов по 36 бит). Блок считает ρ = √q, где q — сумма квадратов
   (до 38 бит). Сначала q сдвигается влево на чётное число разрядов 2z, пока два старших разряда
   38-битного числа не станут ненулевыми: m = q · 4^z лежит в [2^36, 2^38). Тогда √q = √m · 2^−z.
   Старшие 9 разрядов m (номер i = 128…511) выбирают слово таблицы, следующие 13 (f = 0…8191) —
   место внутри отрезка. В слове — T(i) ≈ 2·√(i · 2^29) (20 бит, от 2^19 до 2^20) и наклон
   S(i) = T(i+1) − T(i) (11 бит, не больше 2047). Блок берёт 2·√m ≈ T + (S · f + 4096) / 8192 —
   прямая между соседними узлами, с округлением. Слова 0…127 не используются (там нули).

2. ПРОФИЛЬ МЯГКОГО КРАЯ (os_sdf_prof.hex, 512 слов по 9 бит). Покрытие t = 0…256 (линейный
   переход через край шириной w) пересчитывается в плавный, как у размытия Гаусса: P(t) =
   256 · (Φ(z) − Φ(−2,5)) / (Φ(2,5) − Φ(−2,5)), z = (t − 128) / 51,2, Φ — нормальное распределение.
   P(0) = 0, P(256) = 256, переход ровно в той же полосе, только без изломов на краях. Слова
   257…511 — нули.
"""
import math
import os
import sys

sys.stdout.reconfigure(encoding="utf-8")   # консоль Windows — не UTF-8 по умолчанию

HERE = os.path.dirname(os.path.abspath(__file__))
RTL = os.path.join(HERE, '..', 'rtl')


def round_sqrt(n):
    """⌊√n + 1/2⌋ точно, в целых числах: √n ≥ r + 1/2  ⇔  n ≥ r² + r + 1/4  ⇔  n − r² > r."""
    r = math.isqrt(n)
    return r + 1 if n - r * r > r else r


def sqrt_table():
    t = {i: round_sqrt(i << 31) for i in range(128, 513)}      # 2·√(i·2^29) = √(i·2^31)
    # места 0…127 нормированному m не нужны; место 0 должно остаться нулём: при q = 0 (точка на
    # самом центре) os_sdf берёт его и получает ρ = 0 без отдельного признака
    words = [0] * 512
    for i in range(128, 512):
        s = t[i + 1] - t[i]
        assert 0 <= s <= 2047 and (1 << 19) <= t[i] < (1 << 20), (i, t[i], s)
        words[i] = (s << 20) | t[i]
    return words


def sqrt_model(q, words):
    """Как в os_sdf: возвращает 2·√m и z (√q = 2·√m · 2^(−z−1))."""
    if q == 0:
        return 0, 19
    z = 0
    while (q << (2 * z)) >> 36 == 0:
        z += 1
    m = q << (2 * z)
    i, f = m >> 29, (m >> 16) & 8191
    w = words[i]
    return (w & 0xFFFFF) + (((w >> 20) * f + 4096) >> 13), z


def check_sqrt(words):
    """Наибольшая ошибка 2·√m: все номера, доля через 16, младшие разряды m — в худшую сторону."""
    worst = 0.0
    for i in range(128, 512):
        for f in list(range(0, 8192, 16)) + [8191]:
            for low in (0, (1 << 16) - 1):
                m = (i << 29) | (f << 16) | low
                got, _ = sqrt_model(m, words)
                err = abs(got - 2 * math.sqrt(m))
                worst = max(worst, err)
    return worst


def prof_table():
    phi = lambda z: 0.5 * (1 + math.erf(z / math.sqrt(2)))
    lo, hi = phi(-2.5), phi(2.5)
    words = [0] * 512
    for t in range(257):
        p = round(256 * (phi((t - 128) / 51.2) - lo) / (hi - lo))
        words[t] = p
    assert words[0] == 0 and words[256] == 256
    assert all(words[t] <= words[t + 1] for t in range(256))
    return words


def write_hex(path, words, digits):
    with open(path, 'w', newline='\n') as f:
        for w in words:
            f.write('%0*X\n' % (digits, w))


def main():
    sq = sqrt_table()
    worst = check_sqrt(sq)
    # 1 единица 2·√m — это 2^−19…2^−20 величины
    print('корень: наибольшая ошибка 2·√m = %.3f единицы (единица — 1/524288…1/1048576 величины)' % worst)
    # ошибка прямой между узлами — до 1 единицы у слова 128 (там кривизна корня наибольшая), ещё
    # до 0,5 — округление узла, до 0,25 — отброшенные младшие разряды m, до 0,5 — округление доли
    if worst > 2.5:
        sys.exit('ошибка корня больше 2,5 единицы')
    write_hex(os.path.join(RTL, 'os_sdf_sqrt.hex'), sq, 9)
    pr = prof_table()
    write_hex(os.path.join(RTL, 'os_sdf_prof.hex'), pr, 3)
    print('профиль: P(64) = %d, P(128) = %d, P(192) = %d' % (pr[64], pr[128], pr[192]))
    print('записано: rtl/os_sdf_sqrt.hex, rtl/os_sdf_prof.hex')


if __name__ == '__main__':
    main()
