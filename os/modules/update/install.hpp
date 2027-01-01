// Записать выпуск в другую копию ОС и велеть запустить её.
#pragma once
#include "base.hpp"

struct Source {                                   // откуда берутся байты выпуска, по порядку от первого до последнего
  // Прочитать до size байтов: сколько прочитано, 0 — конец, меньше нуля — отказ, причина в failure.
  int (*read)(void* self, uint8_t* to, uint32_t size);
  void* self;
  Result failure;
};
// size и sha256 — каким должен быть файл целиком; 0 и nullptr — неизвестно. Вернулась удача — осталось вызвать restart().
// Вместо выпуска может прийти ядро для Tang: тогда restart() не нужен, это скажет core в ответе.
Result install(Source& source, uint32_t size, const uint8_t* sha256);
Result install_file(const char* path);
Result go_back();                                 // вернуться к другой копии
