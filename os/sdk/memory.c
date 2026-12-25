/*
 * memcpy, memmove, memset и memcmp для программ и служб.
 *
 * В библиотеке компилятора они работают по одному байту: 52 МБ/с. Здесь — словами по 4 байта, по восемь слов
 * за раз. Замер на плате, данные в кэше: 512 МБ/с, а если адреса не кратны четырём — 284 МБ/с. Куски больше
 * кэша (64 КБ) копируются со скоростью самой PSRAM, 54 МБ/с: быстрее её не обогнать.
 *
 * Два приёма, на которых всё держится:
 *   - ESP32-S31 сам читает и пишет слово с любого адреса, даже если оно лежит на границе двух страниц.
 *     Компилятор об этом не знает и разбил бы такое чтение на байты, поэтому команды lw и sw записаны явно;
 *   - первое и последнее слово куска берутся отдельно и могут перекрываться с серединой. Тогда не нужны
 *     хвосты по одному байту: у куска в 9 байтов первое слово — байты 0–3, последнее — 5–8, а между ними
 *     одно слово середины.
 */
#include <stddef.h>
#include <stdint.h>

/* Программы собираются «покороче» (-Os), этот файл — «побыстрее». Второй ключ запрещает компилятору узнать в
 * цикле копирования memcpy и вызвать её — то есть саму себя. */
#pragma GCC optimize("O2", "no-tree-loop-distribute-patterns")

typedef unsigned char byte;
#define ALWAYS static inline __attribute__((always_inline))

ALWAYS uint32_t load(const byte* from) {
  uint32_t word;
  __asm__ volatile("lw %0, 0(%1)" : "=r"(word) : "r"(from) : "memory");
  return word;
}
ALWAYS void store(byte* to, uint32_t word) { __asm__ volatile("sw %0, 0(%1)" : : "r"(word), "r"(to) : "memory"); }

/* Восемь слов: сначала все прочитать, потом все записать. Так куски могут и перекрываться. */
enum { block = 32 };
ALWAYS void copy_block(byte* to, const byte* from) {
  uint32_t a, b, c, d, e, f, g, h;
  __asm__ volatile(
      "lw %0,  0(%9)\n lw %1,  4(%9)\n lw %2,  8(%9)\n lw %3, 12(%9)\n"
      "lw %4, 16(%9)\n lw %5, 20(%9)\n lw %6, 24(%9)\n lw %7, 28(%9)\n"
      "sw %0,  0(%8)\n sw %1,  4(%8)\n sw %2,  8(%8)\n sw %3, 12(%8)\n"
      "sw %4, 16(%8)\n sw %5, 20(%8)\n sw %6, 24(%8)\n sw %7, 28(%8)\n"
      : "=&r"(a), "=&r"(b), "=&r"(c), "=&r"(d), "=&r"(e), "=&r"(f), "=&r"(g), "=&r"(h) : "r"(to), "r"(from) : "memory");
}

/* Меньше четырёх байтов: первый, средний и последний. У одного и двух байтов они совпадают — это не мешает. */
ALWAYS void copy_few(byte* to, const byte* from, size_t size) {
  if (!size) return;
  const byte first = from[0], middle = from[size / 2], last = from[size - 1];
  to[0] = first;
  to[size / 2] = middle;
  to[size - 1] = last;
}

/* От начала к концу. Годится и для перекрытых кусков, если приёмник лежит раньше источника: крайние слова
 * прочитаны заранее, а середина пишется только туда, откуда уже прочитано. */
ALWAYS void forward(byte* to, const byte* from, size_t size) {
  if (size < 4) { copy_few(to, from, size); return; }
  byte* const end = to + size - 4;                      /* место последнего слова */
  const uint32_t first = load(from), last = load(from + size - 4);
  const size_t skip = 4 - ((uintptr_t)to & 3);          /* дальше приёмник выровнен: так записи быстрее */
  byte* at = to + skip;
  from += skip;
  for (; at + block <= end; at += block, from += block) copy_block(at, from);
  for (; at < end; at += 4, from += 4) store(at, load(from));
  store(to, first);
  store(end, last);
}

void* memcpy(void* restrict to, const void* restrict from, size_t size) {
  forward(to, from, size);
  return to;
}

void* memmove(void* to, const void* from, size_t size) {
  byte* const target = to;
  const byte* source = from;
  /* Приёмник не попадает внутрь источника (разность без знака: «раньше» — это очень большое число). */
  if ((uintptr_t)target - (uintptr_t)source >= size || size < 4) { forward(target, source, size); return to; }
  /* Иначе — то же самое, но от конца к началу. */
  const uint32_t first = load(source), last = load(source + size - 4);
  byte* at = (byte*)(((uintptr_t)target + size - 1) & ~(uintptr_t)3);
  source += at - target;
  for (; at >= target + block; at -= block, source -= block) copy_block(at - block, source - block);
  for (; at > target + 4; ) { at -= 4; source -= 4; store(at, load(source)); }
  store(target + size - 4, last);
  store(target, first);
  return to;
}

void* memset(void* to, int value, size_t size) {
  byte* at = to;
  if (size < 4) {
    if (size) at[0] = at[size / 2] = at[size - 1] = (byte)value;
    return to;
  }
  const uint32_t word = (byte)value * 0x01010101u;      /* один и тот же байт четыре раза */
  byte* const end = at + size - 4;
  store(at, word);
  store(end, word);
  at += 4 - ((uintptr_t)at & 3);
  for (; at + block <= end; at += block)
    __asm__ volatile("sw %0,  0(%1)\n sw %0,  4(%1)\n sw %0,  8(%1)\n sw %0, 12(%1)\n"
                     "sw %0, 16(%1)\n sw %0, 20(%1)\n sw %0, 24(%1)\n sw %0, 28(%1)\n" : : "r"(word), "r"(at) : "memory");
  for (; at < end; at += 4) store(at, word);
  return to;
}

/* Слова сравниваются на равенство. Какой байт отличился первым, выясняем только в том слове, где это случилось. */
int memcmp(const void* one, const void* two, size_t size) {
  const byte *a = one, *b = two;
  if (size >= 4) {
    const byte* const end = a + size - 4;
    while (a < end && load(a) == load(b)) { a += 4; b += 4; }
    if (a >= end) { b -= a - end; a = end; }            /* последнее слово: оно может перекрыть прошлое */
    size = 4;
  }
  for (; size; --size, ++a, ++b) if (*a != *b) return *a - *b;
  return 0;
}
