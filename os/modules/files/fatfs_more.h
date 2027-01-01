/* То, чего FatFs наружу не отдаёт. */
#pragma once
#include "ff.h"
#ifdef __cplusplus
extern "C" {
#endif

/* Сколько байтов файла на exFAT действительно записано. Программы для ПК умеют отвести файлу место заранее; дальше
 * записанного там лежит мусор, а читаться должны нули. FatFs этого не учитывает. */
FRESULT fat_valid_size(FIL* file, FSIZE_t* valid);

/* Первый блок кластера от начала тома; 0 — такого кластера нет. */
LBA_t fat_cluster_block(FATFS* fs, DWORD cluster);

/* Заменить записанное при изменении тома «неизвестно» проверенным числом. */
FRESULT fat_save_count(FATFS* fs);

#ifdef __cplusplus
}
#endif
