// MD5 (RFC 1321). Для защиты он давно не годится; здесь — только отпечаток внутри файла ссылки XSym, так решила macOS.
#pragma once
#include <stdint.h>
#include <string.h>

inline void md5(const void* data, uint32_t size, uint8_t (&out)[16]) {
  static constexpr uint32_t add[64] = {
      0xD76AA478, 0xE8C7B756, 0x242070DB, 0xC1BDCEEE, 0xF57C0FAF, 0x4787C62A, 0xA8304613, 0xFD469501, 0x698098D8, 0x8B44F7AF, 0xFFFF5BB1, 0x895CD7BE, 0x6B901122,
      0xFD987193, 0xA679438E, 0x49B40821, 0xF61E2562, 0xC040B340, 0x265E5A51, 0xE9B6C7AA, 0xD62F105D, 0x02441453, 0xD8A1E681, 0xE7D3FBC8, 0x21E1CDE6, 0xC33707D6,
      0xF4D50D87, 0x455A14ED, 0xA9E3E905, 0xFCEFA3F8, 0x676F02D9, 0x8D2A4C8A, 0xFFFA3942, 0x8771F681, 0x6D9D6122, 0xFDE5380C, 0xA4BEEA44, 0x4BDECFA9, 0xF6BB4B60,
      0xBEBFBC70, 0x289B7EC6, 0xEAA127FA, 0xD4EF3085, 0x04881D05, 0xD9D4D039, 0xE6DB99E5, 0x1FA27CF8, 0xC4AC5665, 0xF4292244, 0x432AFF97, 0xAB9423A7, 0xFC93A039,
      0x655B59C3, 0x8F0CCC92, 0xFFEFF47D, 0x85845DD1, 0x6FA87E4F, 0xFE2CE6E0, 0xA3014314, 0x4E0811A1, 0xF7537E82, 0xBD3AF235, 0x2AD7D2BB, 0xEB86D391};
  static constexpr uint8_t turn[4][4] = {{7, 12, 17, 22}, {5, 9, 14, 20}, {4, 11, 16, 23}, {6, 10, 15, 21}};
  uint32_t state[4] = {0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476};
  const uint32_t whole = (size + 8) / 64 + 1;     // блоков вместе с хвостом: единица, нули, длина в битах
  for (uint32_t n = 0; n < whole; ++n) {
    uint8_t block[64] = {};
    const uint32_t at = n * 64;
    if (at < size) memcpy(block, static_cast<const uint8_t*>(data) + at, size - at < 64 ? size - at : 64);
    if (at <= size && size - at < 64) block[size - at] = 0x80;
    if (n == whole - 1) { const uint64_t bits = static_cast<uint64_t>(size) * 8; memcpy(block + 56, &bits, 8); }
    uint32_t x[16], a = state[0], b = state[1], c = state[2], d = state[3];
    memcpy(x, block, sizeof x);
    for (uint32_t i = 0; i < 64; ++i) {
      const uint32_t mix = i < 16 ? (b & c) | (~b & d) : i < 32 ? (d & b) | (~d & c) : i < 48 ? b ^ c ^ d : c ^ (b | ~d);
      const uint32_t from = i < 16 ? i : i < 32 ? 5 * i + 1 : i < 48 ? 3 * i + 5 : 7 * i;
      const uint32_t next = a + mix + x[from % 16] + add[i], by = turn[i / 16][i % 4];
      a = d; d = c; c = b;
      b += next << by | next >> (32 - by);
    }
    state[0] += a; state[1] += b; state[2] += c; state[3] += d;
  }
  memcpy(out, state, 16);
}
