/*
 * Интерфейс evo, версия 1.3: приказы программе OS.SPG, которая работает на ZX Evolution. Даёт служба evo.
 *
 * Через него работают службы дисков, ввода, часов и звуковых карт Evo. Что значат приказы и их данные —
 * в evo/PROTOCOL.md; здесь те же числа.
 *
 * СЕАНС начинается, когда OS.SPG здоровается: после включения и после каждого сброса Evo. У сеанса есть
 * номер, ноль — Evo не на связи. Сменился номер — карту могли вынуть, а музыка уже не играет: всё сначала.
 * Приказу можно назвать сеанс, в котором он имеет смысл; в другом он не уйдёт. Так запись, начатая для
 * одной карты, не попадёт на другую, вставленную за время сброса.
 *
 * Приказы идут строго по одному, в порядке поступления. Потерянный кадр служба посылает снова сама.
 *
 * Результат вызова: OS_OK — исполнено; OS_E_IO — нет, и почему — говорит ret[0] (EVO_E_...).
 * Для XMEM_DEVICE_* (xmem.h) нужна служба xmem с правом xmem.device.
 * Остальные вызовы, кроме EVO_STATE и EVO_WATCH, — только модулям с правом evo.
 */
#pragma once
#include "os_abi.h"

enum {
  EVO_STATE = 1,  /* ret: номер сеанса, загрузочное устройство, версия OS.SPG (1.2 — 0x0102), мс с начала сеанса */
  EVO_WATCH = 2,  /* pass — свой порт: при начале и конце сеанса придёт событие EVO_CHANGED */
  EVO_ORDER = 3,  /* arg: код приказа, сеанс (0 — любой); in — данные приказа после его номера; ответ — ответ Evo */
  EVO_READ = 4,   /* arg: устройство, первый сектор, сколько (1–15), сеанс; ответ — секторы, по умолчанию с проверкой сумм */
  EVO_WRITE = 5,  /* arg те же; in — секторы */
  EVO_STORE = 7,  /* запись со сверкой. SD в OS.SPG 0.8 до 16 секторов, с 0.9 до 32. Nemo с 0.16 до 32. Не то — EVO_E_VERIFY */
  EVO_INPUT = 6   /* ждать ввода. arg: номер кадра, с которого отдавать (0 — со следующего).
                     Ответ — кадры подряд: [длина LE16][данные кадра INPUT]. Длина 0 — новый сеанс: все клавиши
                     отпущены. ret: номер для следующего вызова, сколько кадров пропущено */
};
enum { EVO_CHANGED = 1 };  /* arg: номер сеанса, загрузочное устройство */

/* Устройства — как «Boot Device» в TS-BIOS Setup (ячейка NVRAM B2). */
enum {
  EVO_SD = 0, EVO_NEMO_MASTER = 1, EVO_NEMO_SLAVE = 2, EVO_SERIAL = 3 /* RS-232: не диск */,
  EVO_SMUC_MASTER = 4, EVO_SMUC_SLAVE = 5, EVO_SD2 = 6, EVO_DEVICES = 7
};
/* EVO_READ: только для потока с Nemo на OS.SPG 0.13 и новее.
   В arg0 ставится бит 7. На проводе этот бит в числе секторов. */
enum { EVO_READ_FAST = 128, EVO_READ_FAST_SINCE = 13 };
enum { EVO_SECTOR = 512, EVO_SECTORS = 15 /* за один приказ */, EVO_ANSWER = 513 /* самый длинный ответ: INFO диска IDE */ };
enum { EVO_SD_STORE_08_SECTORS = 16, EVO_SD_STORE_SECTORS = 32 };  /* STORE_SD: 8 КБ в 0.8, с 0.9 — 16 КБ */
enum { EVO_NEMO_STORE_SECTORS = 32 };  /* STORE_NEMO: 16 КБ, весь диапазон должен помещаться в LBA28 */

/* Приказы. READ и WRITE отдаёт сама служба: EVO_READ, EVO_WRITE. */
enum {
  EVO_ORDER_READ = 0xCA, EVO_ORDER_WRITE = 0xCB, EVO_ORDER_SYNC = 0xCC, EVO_ORDER_INFO = 0xCD,
  EVO_ORDER_CELLS_GET = 0xCE, EVO_ORDER_CELLS_SET = 0xCF, EVO_ORDER_PORTS = 0xD0,
  EVO_ORDER_SOUND_OPEN = 0xD1, EVO_ORDER_SOUND_PUT = 0xD2, EVO_ORDER_SOUND_CONTROL = 0xD3,
  EVO_ORDER_SCREEN = 0xD4, EVO_ORDER_RUN_WC = 0xD5,
  EVO_ORDER_TEXT = 0xD6 /* только OS.SPG версии 0.2 и новее: старая на него не отвечает */,
  /* Запуск программ Evo — только OS.SPG 0.3 и новее; к старой служба их не посылает, итог — EVO_E_ORDER. */
  EVO_ORDER_PUT = 0xD7,      /* байты — в страницу памяти Evo */
  EVO_ORDER_FETCH = 0xD8,    /* байты с её диска — туда же */
  EVO_ORDER_CALL = 0xD9,     /* выполнить на Z80 уже положенное */
  EVO_ORDER_START = 0xDA,    /* отдать компьютер положенной программе. Сеанс на этом кончается, как после RUN_WC */
  /* Записать и сверить одним приказом — только OS.SPG 0.5 и новее. Его, как READ и WRITE, отдаёт сама служба: EVO_STORE. */
  EVO_ORDER_STORE = 0xDB,
  /* С OS.SPG 0.8 на картах SD Evo: передать все секторы приказа одной порцией DMA и сверить до и после записи. */
  EVO_ORDER_STORE_SD = 0xDC,
  /* Команды драйвера памяти. Через общий EVO_ORDER недоступны. */
  EVO_ORDER_RAM_READ = 0xDD,
  EVO_ORDER_RAM_WRITE = 0xDE,
  /* С OS.SPG 0.16 для Nemo Master и Slave. То же подтверждение порции и обратная сверка, что у STORE_SD. */
  EVO_ORDER_STORE_NEMO = 0xDF
};
enum { EVO_RAM_SINCE = 0x000A };
enum { EVO_PROGRAMS_SINCE = 0x0003 };  /* с этой версии OS.SPG (0.3) есть PUT, FETCH, CALL и START */
enum { EVO_STORE_SINCE = 0x0005 };     /* с этой (0.5) — STORE; с прежней служба пишет и сверяет двумя приказами */
enum { EVO_FORGET_SINCE = 0x0006 };    /* с этой (0.6) — EVO_SOUND_FORGET */
enum { EVO_MIDI_SINCE = 0x0007 };      /* с этой (0.7) — музыка для синтезатора MIDI */
enum { EVO_STORE_SD_SINCE = 0x0008 };  /* с этой (0.8) — STORE_SD */
enum { EVO_STORE_SD_16K_SINCE = 0x0009 };  /* с этой (0.9) — STORE_SD на всю страницу */
enum { EVO_STORE_NEMO_SINCE = 0x0010 };    /* с этой (0.16) — STORE_NEMO */

/* Итог приказа. D1…F3 отвечает OS.SPG, 01…09 добавляет эта сторона. */
enum {
  EVO_OK = 0,
  EVO_E_TIMEOUT = 0x01,      /* Evo не ответила */
  EVO_E_SUM = 0x02,          /* данные пришли испорченными */
  EVO_E_SESSION = 0x03,      /* Evo не на связи, или её сбросили посреди приказа */
  EVO_E_PARAM = 0x04,        /* неверный вызов */
  EVO_E_READ_ONLY = 0x05,    /* запись на диск закрыта */
  EVO_E_CHANGED = 0x06,      /* диск сменили */
  EVO_E_VERIFY = 0x07,       /* записалось не то */
  EVO_E_MEMORY = 0x08,       /* не хватило памяти ESP */
  EVO_E_CLOCK = 0x09,        /* в часах Evo не время */
  EVO_E_NO_DEVICE = 0xD1, EVO_E_COUNT = 0xD2, EVO_E_NO_DMA = 0xD3, EVO_E_PULL = 0xD4, EVO_E_ORDER = 0xD5,
  EVO_E_WAIT = 0xD6,         /* сценарий портов: ожидание кончилось */
  EVO_E_FULL = 0xD7,         /* в буфере музыки нет места */
  EVO_E_WC_FILE = 0xD8,
  EVO_E_SD_SILENT = 0xE1, EVO_E_SD_ANSWER = 0xE2, EVO_E_SD_RANGE = 0xE3,
  EVO_E_IDE_SILENT = 0xF1, EVO_E_IDE_ANSWER = 0xF2, EVO_E_IDE_RANGE = 0xF3
};

/* Звуковые карты — по тому, какую музыку они играют. Каждая музыка — свой разряд, и одна плата бывает сразу несколькими: TurboSound FM
 * играет музыку AY, двух AY и свою, MoonSound — музыку OPL3 и свою. Поэтому песне довольно назвать один разряд — тот, что ей нужен.
 * Первые пять чисел понимает и OS.SPG (приказ SND_OPEN). */
enum {
  EVO_CARD_AY = 0x01,        /* AY */
  EVO_CARD_FM = 0x02,        /* TurboSound FM: две YM2203 */
  EVO_CARD_SAA = 0x04,       /* SAA1099 */
  EVO_CARD_OPL4 = 0x08,      /* MoonSound: OPL4 */
  EVO_CARD_GS = 0x10,        /* General Sound: модули MOD */
  EVO_CARD_TURBO = 0x20,     /* TurboSound: две AY */
  EVO_CARD_OPL3 = 0x40,      /* OPL3; она же играет музыку OPL2 и OPL */
  EVO_CARD_MIDI = 0x80,      /* синтезатор MIDI (SAM2695 на ZX-MultiSound): файлы MIDI. OS.SPG 0.7 и новее */
  /* Эти карты только слушают: прочитать из них нечего, и узнать, стоят ли они в Evo, можно лишь тогда, когда они — часть
   * платы ZX-MultiSound: её саму узнать можно. Иначе скажет пользователь (SOUND_CARDS, ret3). */
  EVO_CARDS_BLIND = 0x84     /* SAA и MIDI */
};
enum { EVO_SOUND_STOP = 0, EVO_SOUND_PLAY = 1, EVO_SOUND_PAUSE = 2, EVO_SOUND_ASK = 3, EVO_SOUND_FORGET = 4 };  /* EVO_ORDER_SOUND_CONTROL */
enum { EVO_SOUND_CLOSED = 0, EVO_SOUND_PAUSED = 1, EVO_SOUND_PLAYING = 2, EVO_SOUND_FINISHED = 3, EVO_SOUND_BAD = 4 };  /* ответ на него */
