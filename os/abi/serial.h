/*
 * Интерфейс serial.*, версия 1.0: линия, по которой байты идут по порядку в обе стороны. Имя говорит, какая она:
 * serial.usb — кабель USB, которым плата подключена к компьютеру; serial.net — домашняя сеть, служба netserial;
 * serial.screen — экран и клавиатура Evo, служба terminal.
 *
 * Линией пользуется кто-то один: тот, кто первым прислал вызов. Остальным — OS_E_DENIED.
 */
#pragma once
#include "os_abi.h"

enum {
  SERIAL_READ = 1,  /* out: пришедшие байты. Ждёт хотя бы одного, не дольше timeout_ms вызова */
  SERIAL_WRITE = 2  /* in: до SERIAL_BLOCK байтов. Байт 0A превращается в 0D 0A. По другую сторону никто не слушает —
                       байты пропадают */
};
enum { SERIAL_BLOCK = 4096 };
enum { SERIAL_NET_PORT = 5078 };  /* здесь netserial ждёт компьютер; разговор — в modules/netserial/src/lib.rs */
