#pragma once
#include <stdint.h>

namespace tiles {
// 16 × 8 RGB565. Операнды — целые 32-битные слова из выровненной строки DMA.
// Внутренний цикл развёрнут: восемь lw/xor, свёртка or, один переход на строку.
struct Row { uint32_t v[8]; };

inline __attribute__((always_inline)) bool equal(const Row& a, const Row& b) {
  const auto* x = a.v;
  const auto* y = b.v;
  return ((x[0] ^ y[0]) | (x[1] ^ y[1]) | (x[2] ^ y[2]) | (x[3] ^ y[3]) |
          (x[4] ^ y[4]) | (x[5] ^ y[5]) | (x[6] ^ y[6]) | (x[7] ^ y[7])) == 0;
}

// Сначала дешёвая проверка первой строки. Весь блок сравнивается точно,
// без контрольных сумм. Размер выхода ограничен 65 словами на плитку.
inline __attribute__((optimize("O3"))) unsigned pack(const Row* src, unsigned columns, uint32_t* dst) {
  auto* out = dst;
  for (unsigned x = 0; x < columns; ++x) {
    const Row* p = src + x;
    unsigned y = 1;
    while (y < 8 && equal(*p, p[y * columns])) ++y;
    if (y == 8) {
      const uint32_t c = p->v[0];
      if ((c >> 16) == (c & 65535) && equal(*p, Row{{c,c,c,c,c,c,c,c}})) {
        *out++ = c & 65535;
        continue;
      }
      *out++ = 0x10000;
      __builtin_memcpy(out, p, sizeof(Row));
      out += 8;
    } else {
      *out++ = 0x20000;
      for (unsigned row = 0; row < 8; ++row, out += 8)
        __builtin_memcpy(out, p + row * columns, sizeof(Row));
    }
  }
  return unsigned(out - dst);
}
}  // namespace tiles
