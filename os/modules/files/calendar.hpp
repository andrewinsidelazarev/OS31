// Время файлов на FAT и exFAT. Там записано местное время, а ОС живёт по Гринвичу; пояс знает служба clock.
#pragma once
#include <stdint.h>

namespace files {

void calendar_open();                                   // найти службу clock; нет её — время файлов неизвестно
uint32_t calendar_now();                                // местное время в записи FAT: дата в старших 16 разрядах
uint32_t calendar_utc(uint16_t date, uint16_t time);    // дата и время файла → секунды с 1970 года; 0 — неизвестно

uint32_t calendar_local(uint32_t utc);                  // обратно: секунды с 1970 года → запись FAT

}  // namespace files
