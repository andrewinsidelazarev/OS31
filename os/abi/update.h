/*
 * Интерфейс update, версия 1.0: обновление ОС. Даёт служба update.
 *
 * Новая версия — ядро и все модули — берётся с сервера, из файла или приходит с компьютера по домашней сети. Она пишется
 * во вторую копию (slots.h), рабочая при этом не меняется. Записанное сверяется, плата перезапускается, и новая версия
 * работает на пробу: все модули должны запуститься, а сеть, если она была, — вернуться. Не вышло — снова запускается
 * прежняя. Настройки, сети и сертификаты остаются.
 *
 * СЕРВЕР — настройка update.source: адрес описания последнего выпуска, https. Описание — строки «слово значение»:
 *   version 0.2.0 / build 1A2B3C4D / file os-0.2.0.bin / size 1770000 / sha256 … / note что нового (таких может быть несколько)
 * Файл лежит рядом с описанием.
 *
 * ДОМАШНЯЯ СЕТЬ. Пока приём включён, плата ждёт на порту UPDATE_PORT, tools/send.ps1 отправляет ей выпуск с любого
 * компьютера. Нужен код: его даёт UPDATE_LAN. Как они говорят — в modules/update/lan.cpp.
 *
 * Право system.update — ставить, возвращать прежнее и управлять приёмом. Остальное можно всем.
 */
#pragma once
#include "release.h"

enum {
  UPDATE_STATE = 1,   /* out: struct update_state */
  UPDATE_CHECK = 2,   /* спросить сервер; out: struct update_offer; ret0: 1 — там новее, чем у нас. Отказ OS_E_IO: ret0 — причина,
                         ret1 — подробность */
  UPDATE_INSTALL = 3, /* in: путь к файлу выпуска; пусто — с сервера, даже если там та же версия. Отвечает сразу, дальше —
                         UPDATE_STATE. В конце плата перезапустится сама */
  UPDATE_BACK = 4,    /* вернуться к другой копии, тоже на пробу. OS_E_NOT_FOUND — годной там нет */
  UPDATE_LAN = 5      /* arg0: UPDATE_LAN_...; ret0: 1 — приём включён, ret1 — порт; ответ — код, если включён */
};
enum { UPDATE_LAN_SHOW = 0, UPDATE_LAN_ON = 1 /* был включён — код прежний */, UPDATE_LAN_OFF = 2, UPDATE_LAN_NEW = 3 /* включить с новым кодом: старый больше не годится */ };
enum { UPDATE_PORT = 5077 };

enum {                /* чем занята служба. Не UPDATE_IDLE — на остальное OS_E_BUSY */
  UPDATE_IDLE = 0,
  UPDATE_ASKING = 1,  /* спрашивает сервер */
  UPDATE_LOADING = 2, /* принимает и пишет: done из total */
  UPDATE_CHECKING = 3,/* сверяет записанное */
  UPDATE_RESTARTING = 4,
  UPDATE_TRIAL = 5    /* эта версия — новая и работает на пробу */
};
enum {                /* чем кончилось последнее обновление */
  UPDATE_NEVER = 0,
  UPDATE_KEPT = 1,    /* новая версия осталась */
  UPDATE_RETURNED = 2,/* пробу не прошла, вернулась прежняя; почему — last_text */
  UPDATE_STOPPED = 3  /* плата перезапустилась раньше, чем новая версия была готова */
};
enum {                /* причины отказа OS_E_IO вдобавок к NET_E_... и TLS_E_... */
  UPDATE_E_SERVER = 128,       /* сервер ответил отказом: подробность — его код, например 503 */
  UPDATE_E_NOTHING = 129,      /* на сервере ничего нет: 404 */
  UPDATE_E_ANSWER = 130,       /* ответ сервера не похож на описание выпуска */
  UPDATE_E_NOT_RELEASE = 131,  /* это не выпуск ОС, или заголовок испорчен */
  UPDATE_E_OTHER_CHIP = 132,   /* выпуск для другой платы */
  UPDATE_E_OTHER_LAYOUT = 133, /* выпуску нужна другая разметка flash: его ставят только по кабелю */
  UPDATE_E_SHORT = 134,        /* файл кончился раньше времени */
  UPDATE_E_SPOILED = 135,      /* контрольная сумма не сошлась */
  UPDATE_E_FLASH = 136,        /* flash не пишется или читается не то, что записано */
  UPDATE_E_FILE = 137,         /* файл не читается: подробность — ошибка OS_E_... без минуса */
  UPDATE_E_SOURCE = 138        /* update.source — не адрес https */
};

struct update_state {
  uint32_t phase, done, total;
  int32_t status;              /* чем кончилось последнее дело: OS_OK или ошибка */
  uint32_t why, more;          /* причина и подробность, если OS_E_IO */
  char text[120];              /* то же словами, по-английски */
  char version[OS_VERSION_SIZE];
  uint32_t build;
  uint32_t other_build, other_state;   /* другая копия: SLOTS_... из slots.h */
  char other_version[OS_VERSION_SIZE];
  uint32_t last, last_build;   /* последнее обновление: UPDATE_NEVER ... */
  char last_version[OS_VERSION_SIZE];
  char last_text[120];
};
struct update_offer {
  char version[OS_VERSION_SIZE];
  uint32_t build, size;
  char notes[1000];            /* строки note */
};
