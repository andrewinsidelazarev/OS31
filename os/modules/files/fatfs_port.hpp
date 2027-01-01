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
  void (*progress)(void*, uint32_t) = nullptr;  // доля записи при форматировании, 0–1000
  void* context = nullptr;
  uint32_t written = 0, total = 0;  // служебные секторы, у exFAT полный объём известен после записи таблицы регистра
};

int slice_take(const Slice& slice);  // номер тома для FatFs, 0–9; -1 — все заняты
void slice_free(int number);
Slice& slice_at(int number);

}  // namespace files
