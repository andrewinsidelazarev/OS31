// Что FatFs видит вместо диска: кусок устройства — раздел.
#pragma once
#include <stdint.h>
#include "block_client.hpp"
#include "cache.hpp"

namespace files {

struct Slice {
  BlockClient* disk;       // nullptr — номер свободен
  uint32_t start;          // первый блок раздела на диске
  uint32_t readable;       // сколько блоков от него можно читать
  uint32_t writable;       // …и писать; 0 — том только для чтения
  uint32_t block_size;
  SectorCache* cache;
  const uint8_t* window;   // сектор, через который FatFs смотрит на папки и таблицы: читает в него — это работа для кэша
};

int slice_take(const Slice& slice);  // номер тома для FatFs, 0–9; -1 — все заняты
void slice_free(int number);
Slice& slice_at(int number);

}  // namespace files
