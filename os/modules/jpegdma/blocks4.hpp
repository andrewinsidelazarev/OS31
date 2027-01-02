#pragma once
#include <stdint.h>
#include <string.h>

// Порядок в канале LINK: два RGB565, затем 16 двухбитовых индексов.
// На один ряд блоков нужны 2 * (width / 4) слов выхода. Без аллокаций.
namespace blocks4 {
struct Block { uint32_t colors, map; };

// Два пикселя на слово. Поля яркости не превышают 219 и не дают
// переносов между половинами. Порядок при равной яркости задаёт RGB565.
static inline unsigned pair_y(const uint16_t *src, unsigned &lo, unsigned &hi) {
    uint32_t c;
#if defined(__GNUC__)
    memcpy(&c, __builtin_assume_aligned(src, 4), sizeof c);
#else
    memcpy(&c, src, sizeof c);
#endif
    const unsigned y = ((c >> 10) & 0x003e003eu) + ((c >> 4) & 0x007e007eu)
                     + (c & 0x001f001fu);
    const unsigned a = (y << 16) | (c & 65535u);
    const unsigned b = (y & 0xffff0000u) | (c >> 16);
    const unsigned small = a < b ? a : b, large = a > b ? a : b;
    lo = small < lo ? small : lo;
    hi = large > hi ? large : hi;
    return y;
}

static inline unsigned threshold(unsigned k) { return (32767u - k) * 65537u; }

static inline Block pack(const uint16_t *src, unsigned stride) {
    unsigned lo = 0xffffffffu, hi = 0;
    uint32_t ys[8];
#if defined(__GNUC__)
#pragma GCC unroll 4
#endif
    for (unsigned j = 0; j < 4; ++j) {
        ys[2*j] = pair_y(src + stride*j,lo,hi);
        ys[2*j+1] = pair_y(src + stride*j + 2,lo,hi);
    }
    const unsigned a = lo >> 16, b = hi >> 16, range = b-a;
    if (!range) return {lo & 65535,0};
    const unsigned delta = (3*range+8)>>4;
    const unsigned x = threshold(a + delta), y = threshold((a+b)>>1), z = threshold(b - delta);
    // Старший бит каждой половины даёт строгое сравнение. Для кода
    // 0,1,2,3 старший бит совпадает со средним порогом, младший — XOR.
    uint32_t mask = 0;
#if defined(__GNUC__)
#pragma GCC unroll 8
#endif
    for (unsigned i=0;i<8;++i) {
        const unsigned v=ys[i], mid=v+y;
        const unsigned odd=(v+x)^mid^(v+z);
        const unsigned pair=(mid & 0x80008000u) | ((odd>>1)&0x40004000u);
        mask |= (((pair >> 14)&3) | ((pair >> 28)&12)) << (4*i);
    }
    return {(lo&65535)|(hi<<16),mask};
}

inline void band(const uint16_t* src, unsigned width, Block* dst) {
    for (unsigned x=0;x<width;x+=4) *dst++=pack(src+x,width);
}
}
