// Запускаем на ПК тот же цикл, который работает после DMA на S31.
#ifdef _MSC_VER
#include <cstring>
#define __attribute__(x)
#define __builtin_memcpy std::memcpy
#endif
#include "tiles.hpp"

extern "C" __declspec(dllexport) unsigned encode_band(const tiles::Row* pixels, unsigned columns, uint32_t* words) {
    return tiles::pack(pixels, columns, words);
}
