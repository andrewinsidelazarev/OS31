/*
 * Как записана ОС: пакет модулей во flash и файл выпуска, которым ОС обновляют.
 *
 * ВЫПУСК — один файл: заголовок os_release, а за ним части подряд, без промежутков. Делает его tools/build.py. Части:
 *   modules — пакет модулей, kernel — образ ядра. Часть с незнакомым именем обновление пропускает: новый выпуск может
 *   нести и то, чего прежняя ОС ещё не знала.
 *
 * ПАКЕТ МОДУЛЕЙ — заголовок os_pack, за ним count записей os_pack_entry, дальше файлы модулей. По нему же ОС знает свою
 * версию: ядро и модули — всегда одной сборки.
 */
#pragma once
#include "os_abi.h"

#define OS_TITLE "OS31"               /* как система зовёт себя на экране, в консоли и в сети: O + S31 */
#define OS_HOST "os31"                /* имя платы в домашней сети, если человек не выбрал своё */
#define OS_VERSION_SIZE 24            /* «0.2.0» с нулём в конце */
#define OS_CHIP "esp32s31"
enum { OS_FLASH_LAYOUT = 1 };         /* как flash поделена на разделы (kernel/partitions.csv). Обновление разделов не меняет, поэтому
                                         выпуск для другой разметки не подойдёт */

#define OS_PACK_MAGIC "OSMODS2"
struct os_pack {
  char magic[8];
  uint32_t count, size, crc;          /* файлов; байтов во всём пакете; CRC-32 всего, что после crc и до первого файла */
  char version[OS_VERSION_SIZE];
  uint32_t build;                     /* номер сборки — CRC-32 версии, ядра и модулей: у разных сборок одной версии он разный */
};
struct os_pack_entry { char name[OS_NAME_SIZE]; uint32_t offset, size, crc; };

#define OS_RELEASE_MAGIC "VDAC4OS"
enum { OS_RELEASE_FORMAT = 1, OS_RELEASE_PARTS = 6 };
struct os_release_part { char name[16]; uint32_t size; uint8_t sha256[32]; };
struct os_release {                   /* 512 байтов */
  char magic[8];
  uint32_t format, layout;            /* OS_RELEASE_FORMAT, OS_FLASH_LAYOUT */
  char chip[12];                      /* OS_CHIP */
  char version[OS_VERSION_SIZE];
  uint32_t build, count;              /* номер сборки; сколько частей */
  struct os_release_part part[OS_RELEASE_PARTS];
  uint8_t spare[136];
  uint32_t crc;                       /* CRC-32 всего, что выше */
};
