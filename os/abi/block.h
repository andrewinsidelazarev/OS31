/*
 * Интерфейс «блочное устройство», версия 1.4: диск как ряд блоков одного размера.
 *
 * Служба files строит на таких устройствах файловые системы. У каждого устройства своё имя интерфейса:
 *   block.system — раздел flash самой ОС (драйвер flash);
 *   block.evo.sd, block.evo.sd2 — карты SD Evo, block.evo.nemo1, .nemo2, .smuc1, .smuc2 — её диски IDE
 *   (служба evodisk).
 *
 * СМЕННЫЙ НОСИТЕЛЬ. Работу с устройством клиент начинает с BLOCK_INFO: она находит носитель и закрепляет
 * его за клиентом. Носитель вынули, сменили или Evo сбросили — все вызовы этого клиента отвечают
 * OS_E_NO_MEDIA, пока он снова не спросит BLOCK_INFO и не прочитает диск заново. Поэтому данные одной
 * карты не могут лечь на другую. Старшие 16 разрядов признаков — номер носителя: стал другим — прочитанное раньше уже
 * не годится.
 */
#pragma once
#include "os_abi.h"

enum {
  BLOCK_INFO = 1,   /* ret: размер блока, число блоков, шаг записи, признаки BLOCK_FLAG_... и номер носителя; ответ — название (UTF-8) */
  BLOCK_READ = 2,   /* arg: блок, смещение в нём; ответ — данные (могут продолжаться в следующих блоках) */
  BLOCK_WRITE = 3,  /* arg: блок, смещение в нём; in — данные */
  BLOCK_ERASE = 4,  /* arg: блок, сколько блоков */
  BLOCK_SYNC = 5,   /* дождаться, пока всё записанное ляжет на носитель */
  BLOCK_SMART = 6,  /* необязательно, результат struct block_smart. Только чтение, не включать SMART */
  BLOCK_READ_DIRECT = 7  /* как BLOCK_READ, минуя кэш драйвера. Нет поддержки — OS_E_NO_OPERATION */
};
/* BLOCK_READ arg2. Результат быстрого чтения не помещать в общий кэш. */
enum { BLOCK_READ_EXACT = 0, BLOCK_READ_FAST = 1 };
enum { BLOCK_SMART_UNSUPPORTED = 0, BLOCK_SMART_DISABLED = 1, BLOCK_SMART_LEGACY = 2, BLOCK_SMART_READY = 3 };
enum { BLOCK_HEALTH_UNKNOWN = 0, BLOCK_HEALTH_OK = 1, BLOCK_HEALTH_FAIL = 2 };
struct block_smart {
  uint32_t state, health, thresholds; /* BLOCK_SMART_*, BLOCK_HEALTH_*, есть ли пороги */
  uint8_t data[512], limits[512];     /* ATA SMART READ DATA и READ THRESHOLDS после проверки контрольной суммы */
};
enum { BLOCK_MEDIA_SHIFT = 16 };
enum {
  BLOCK_FLAG_ERASE = 1,      /* flash: перед записью блок надо стереть (BLOCK_ERASE) */
  BLOCK_FLAG_READ_ONLY = 2,  /* запись закрыта: BLOCK_WRITE ответит OS_E_READ_ONLY */
  BLOCK_FLAG_REMOVABLE = 4,  /* носитель сменный */
  BLOCK_FLAG_SLOW = 8        /* медленный: читает меньше мегабайта в секунду. Большое ОС с него лучше прочитает один раз. С версии 1.3 */
};
