// Быстрое форматирование одного раздела. Разметку диска не меняем.
#pragma once
#include <stdint.h>

namespace files {

// Обе функции принимают номер Slice и FILES_FAT32 или FILES_EXFAT. Первая к диску не обращается.
int format_supported(int number, uint32_t system);
// Перед вызовом отключить том от FatFs, сохранив Slice. Буфер — от одного сектора до 32 КиБ.
int format_volume(int number, uint32_t system, void* buffer, uint32_t bytes, const char* label = nullptr);

}  // namespace files
