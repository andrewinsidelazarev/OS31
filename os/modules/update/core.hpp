// Ядро ОС для ПЛИС Tang, которое приехало вместе с этой версией ОС: то ли лежит в слоте 4 flash Tang, и что об этом решил человек.
#pragma once
#include "base.hpp"

// Файл ядра на диске ОС. Его кладёт обновление, в части system (abi/release.h).
inline constexpr char core_file[] = "/sys/SYSTEM31/TANG/os_core.bin";

struct CoreFacts {
  uint32_t state = 0;                             // UPDATE_TANG_UNKNOWN…
  uint32_t written = 0;                           // сколько раз с запуска службы ядро писали: сменилось — есть о чём сказать
  bool good = false;                              // чем кончилось в последний раз
};
CoreFacts core_facts();
void core_keep();                                 // эту пару — ядро в Tang и ядро этой ОС — больше не предлагать
// Ядро записывали: сумма CRC-32 присланного файла и чем кончилось. Зовут, когда экран уже ответил.
void core_written(uint32_t sum, bool good);
