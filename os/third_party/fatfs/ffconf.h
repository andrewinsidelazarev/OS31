/*
 * Настройки FatFs для службы files. Что значит каждая — http://elm-chan.org/fsw/ff/doc/config.html
 */
#pragma once
#include <stddef.h>       /* size_t: ff.h берёт его, но сам не подключает */
#define FFCONF_DEF 80386  /* для какого выпуска FatFs эти настройки: R0.16 */

/* Что нужно от библиотеки */
#define FF_FS_READONLY 0
#define FF_FS_MINIMIZE 0
#define FF_USE_FIND 0
#ifndef FF_USE_MKFS
#define FF_USE_MKFS 1       /* быстрое форматирование существующего раздела */
#endif
#define FF_GET_SLICE_START 0x80  /* VDAC4 OS: disk_ioctl возвращает физический LBA начала раздела для BPB */
#define FF_FORMAT_LEFT 0x81      /* VDAC4 OS: сколько секторов осталось записать при форматировании */
#define FF_USE_FASTSEEK 1   /* карта файла: переход в любое место без чтения FAT; она же говорит, где файл лежит на диске */
#define FF_USE_EXPAND 0
#define FF_USE_CHMOD 1
#define FF_USE_LABEL 1
#define FF_USE_FORWARD 0
#define FF_USE_STRFUNC 0
#define FF_PRINT_LLI 0
#define FF_PRINT_FLOAT 0
#define FF_STRF_ENCODE 3

/* Имена: снаружи UTF-8, внутри коротких имён 8.3 — кодовая страница 866 */
#define FF_CODE_PAGE 866
#define FF_USE_LFN 3        /* рабочая память для имён — из кучи */
#define FF_MAX_LFN 255
#define FF_LFN_UNICODE 2
#define FF_LFN_BUF 768      /* 255 букв, до трёх байтов каждая; пара UTF-16 — это 4 байта на две */
#define FF_SFN_BUF 26
#define FF_FS_RPATH 0       /* текущей папки нет: пути приходят полными и уже без точек */
#define FF_PATH_DEPTH 10

/* Диски */
#define FF_VOLUMES 10       /* больше FatFs не умеет: номер тома — одна цифра */
#define FF_STR_VOLUME_ID 0
#define FF_MULTI_PARTITION 0  /* разделы находит partitions.cpp, для FatFs каждый — отдельный диск */
#define FF_MIN_SS 512
#define FF_MAX_SS 4096
#define FF_LBA64 0
#define FF_MIN_GPT 0x10000000
#define FF_USE_TRIM 0

/* Прочее */
#define FF_FS_TINY 0
#define FF_FS_EXFAT 1
#define FF_FS_NORTC 0
#define FF_NORTC_MON 1
#define FF_NORTC_MDAY 1
#define FF_NORTC_YEAR 2026
#define FF_FS_CRTIME 0
#define FF_FS_NOFSINFO 1    /* files считает по FAT даже на чистом томе. Подсказку, где искать свободный кластер, оставляем */
#define FF_FS_LOCK 0        /* кто какой файл открыл, следит fat.cpp: таблица FatFs одна на все диски, а потоки у дисков разные */
#define FF_FS_REENTRANT 0   /* с томом работает только поток его диска */
#define FF_FS_TIMEOUT 1000

/* Добавлено Espressif */
#define FF_USE_DYN_BUFFER 0
