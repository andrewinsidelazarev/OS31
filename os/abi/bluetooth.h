/*
 * Интерфейс bluetooth, версия 1.1: устройства Bluetooth. Даёт служба bluetooth.
 *
 * Устройства бывают двух видов. Classic — наушники, старые клавиатуры и мыши. LE — новые мыши и клавиатуры, термометры, весы:
 * они экономят батарею. Служба говорит с теми и другими, а различать их приходится только по полю type.
 *
 * Мышь, клавиатуру или геймпад человек один раз сопрягает (BLUETOOTH_PAIR): стороны договариваются о ключе и запоминают его.
 * Дальше служба соединяется с ними сама, а нажатия и сдвиги отдаёт службе input — программе всё равно, откуда они. Нажатия
 * принимаются только от сопряжённых устройств и только по шифрованной связи: чужая клавиатура в ОС ничего не наберёт.
 *
 * Наушники и колонки сопрягают так же, и они становятся выходом службы audio: на них играют все программы, и ни одна об этом не знает.
 * Кнопки наушников — обычные мультимедийные клавиши. Телефон и компьютер, наоборот, присылают звук: он приходит в службу audio ещё одним
 * потоком. Телефон обычно ищет сам, поэтому сначала ОС надо показать другим: BLUETOOTH_VISIBLE.
 *
 * Программе для устройства, о котором ОС не знает, хватает двух вещей:
 *   - слушать объявления (право bluetooth.listen): термометр сам раз в несколько секунд говорит всем вокруг, сколько градусов;
 *   - читать данные через соединение (право bluetooth.data): у устройства есть таблица величин, у каждой — свой номер.
 * Эти права даёт пользователь. Нажатий клавиш так не подслушать: величины клавиатур и мышей служба программам не показывает.
 *
 * Состояние видно всем. Список устройств, поиск и сопряжение — право bluetooth.
 *
 * Настройки службы: bluetooth.on = 0 — Bluetooth выключен, и памяти под него не занято. Сопряжённые устройства: bluetooth.N.device,
 * bluetooth.N.name и bluetooth.N.key (тайная), N от 1 до 16.
 */
#pragma once
#include "os_abi.h"

enum {
  BLUETOOTH_STATE = 1,    /* ret: состояние BLUETOOTH_OFF…, признаки BLUETOOTH_SEARCHING и BLUETOOTH_PAIRING, сколько устройств
                             соединено; out: struct bluetooth_state */
  BLUETOOTH_SWITCH = 2,   /* arg0: 0 — выключить, 1 — включить */
  BLUETOOTH_WATCH = 3,    /* pass — свой порт: события BLUETOOTH_CHANGED, BLUETOOTH_ASKS, BLUETOOTH_PAIRED */
  BLUETOOTH_DEVICES = 4,  /* arg0 — с какого по счёту; out: struct bluetooth_device подряд: сначала сопряжённые, потом услышанные при поиске,
                             сильные первыми; ret0 — сколько их всего */
  BLUETOOTH_SEARCH = 5,   /* arg0 — сколько секунд искать новые устройства, до 60; 0 — хватит. Отвечает сразу. Пока идёт поиск, Wi-Fi вдвое
                             медленнее */
  BLUETOOTH_PAIR = 6,     /* in: struct bluetooth_address — сопрячь. Отвечает сразу, а чем кончилось — событие BLUETOOTH_PAIRED */
  BLUETOOTH_ANSWER = 7,   /* ответ на BLUETOOTH_ASKS. arg0: 1 — да, 0 — нет, сопрягать не надо; arg1 — число для BLUETOOTH_ENTER */
  BLUETOOTH_FORGET = 8,   /* in: struct bluetooth_address — разорвать связь и забыть ключ */
  BLUETOOTH_CONNECT = 9,  /* in: struct bluetooth_address сопряжённых наушников, колонки или телефона. arg0: 1 — соединиться сейчас, 0 — разорвать
                             связь и ждать, пока попросят или пока устройство позовёт само. Отвечает сразу. Мыши и клавиатуры соединяются без просьб */
  BLUETOOTH_VISIBLE = 10, /* arg0 — сколько секунд, до 300, другие устройства могут найти ОС и попросить о сопряжении; 0 — хватит. О каждой просьбе
                             спросят человека: BLUETOOTH_ASKS. После сопряжения ОС снова не видна */

  /* Право bluetooth.listen */
  BLUETOOTH_LISTEN = 16,  /* слушать объявления устройств LE. arg0 — чьи: BLUETOOTH_BY_…, in — образец; pass — порт для события
                             BLUETOOTH_HEARD. arg1 — сколько первых секунд, до 30, слушать без перерыва: быстрее, но Wi-Fi вдвое медленнее.
                             Дальше служба прислушивается на 0,1 с раз в 1,2 с. ret0 — номер. Слушать перестают BLUETOOTH_CLOSE */
  BLUETOOTH_TAKE = 17,    /* arg0 — номер; out: struct bluetooth_record подряд, каждая с адреса, кратного четырём; ret0 — сколько их, ret1 —
                             сколько пропало, потому что их долго не забирали. Ноль — новых нет */

  /* Право bluetooth.data */
  BLUETOOTH_OPEN = 24,    /* in: struct bluetooth_address — соединиться и прочесть таблицу величин. Ждёт до 20 секунд. pass — порт для события
                             BLUETOOTH_HEARD. ret0 — номер связи, ret1 — сколько величин */
  BLUETOOTH_VALUES = 25,  /* arg0 — связь, arg1 — с какой по счёту; out: struct bluetooth_value подряд; ret0 — сколько их всего */
  BLUETOOTH_READ = 26,    /* arg0 — связь, arg1 — номер величины; out: её байты */
  BLUETOOTH_WRITE = 27,   /* arg0 — связь, arg1 — номер величины, arg2 = 1 — не ждать, что устройство подтвердит; in: байты */
  BLUETOOTH_FOLLOW = 28,  /* arg0 — связь, arg1 — номер величины, arg2: 1 — пусть устройство само присылает её при переменах, 0 — хватит.
                             Присланное забирают BLUETOOTH_TAKE */
  BLUETOOTH_CLOSE = 29    /* arg0 — номер от BLUETOOTH_LISTEN или BLUETOOTH_OPEN */
};

/* События. */
enum {
  BLUETOOTH_CHANGED = 1,  /* что-то переменилось: состояние или список. arg: состояние, признаки, сколько соединено */
  BLUETOOTH_ASKS = 2,     /* вопрос при сопряжении. arg0: BLUETOOTH_SHOW…, arg1 — число из шести цифр */
  BLUETOOTH_PAIRED = 3,   /* сопряжение кончилось. arg0 — BLUETOOTH_WHY_… */
  BLUETOOTH_HEARD = 4,    /* есть что забрать. arg0 — номер от BLUETOOTH_LISTEN или BLUETOOTH_OPEN, arg1 = 1 — связь кончилась */
};
enum { BLUETOOTH_OFF = 0, BLUETOOTH_STARTING = 1, BLUETOOTH_READY = 2, BLUETOOTH_BROKEN = 3 /* адаптер не отвечает или его нет */ };
enum { BLUETOOTH_SEARCHING = 1, BLUETOOTH_PAIRING = 2, BLUETOOTH_SHOWN = 4 /* другие нас видят */ };
/* Что спросить у человека. */
enum {
  BLUETOOTH_NOTHING = 0,
  BLUETOOTH_SHOW = 1,     /* «наберите это число на клавиатуре, которую подключаете, и нажмите Enter»; отвечать не надо */
  BLUETOOTH_CONFIRM = 2,  /* «на устройстве то же число?» */
  BLUETOOTH_ENTER = 3,    /* «какое число показывает устройство?» */
  BLUETOOTH_ALLOW = 4     /* «устройство просит сопрячь его: разрешить?» Сверять у него нечего */
};
enum {
  BLUETOOTH_WHY_NONE = 0,       /* получилось */
  BLUETOOTH_WHY_SILENT = 1,     /* устройство не отвечает: выключено, далеко или не в режиме сопряжения */
  BLUETOOTH_WHY_REFUSED = 2,    /* устройство отказало */
  BLUETOOTH_WHY_CODE = 3,       /* число не совпало */
  BLUETOOTH_WHY_PERSON = 4,     /* отказался человек, или он не ответил за минуту */
  BLUETOOTH_WHY_LOST = 5,       /* связь пропала на полпути */
  BLUETOOTH_WHY_STRANGE = 6,    /* устройство ответило не по стандарту */
  BLUETOOTH_WHY_FULL = 7,       /* шестнадцать устройств уже есть: сначала забыть лишнее */
  BLUETOOTH_WHY_FORGOTTEN = 8,  /* устройство забыло ключ: его надо сопрячь заново */
  BLUETOOTH_WHY_OFF = 9         /* Bluetooth выключен */
};

/* Адрес устройства. Младший байт — первый, как в эфире; человеку показывают наоборот. */
enum { BLUETOOTH_CLASSIC = 0, BLUETOOTH_LE = 1 /* адрес от производителя */, BLUETOOTH_LE_RANDOM = 2 /* устройство придумало его само */ };
struct bluetooth_address { uint8_t address[6]; uint8_t type; };

/* Что это за устройство. */
enum {
  BLUETOOTH_UNKNOWN = 0, BLUETOOTH_KEYBOARD = 1, BLUETOOTH_MOUSE = 2, BLUETOOTH_GAMEPAD = 3, BLUETOOTH_COMBO = 4 /* клавиатура с мышью */,
  BLUETOOTH_SOUND = 5 /* наушники, колонки */, BLUETOOTH_PHONE = 6, BLUETOOTH_COMPUTER = 7, BLUETOOTH_SENSOR = 8 /* термометр, весы */
};
enum {
  BLUETOOTH_KNOWN = 1 /* сопряжено */, BLUETOOTH_CONNECTED = 2, BLUETOOTH_CHECKED = 4 /* при сопряжении сверяли число */,
  BLUETOOTH_PLAYS = 8 /* играет звук ОС */, BLUETOOTH_SENDS = 16 /* присылает свой */
};
enum { BLUETOOTH_NAME_SIZE = 64 };

struct bluetooth_device {
  uint8_t address[6];
  uint8_t type;
  uint8_t kind;
  uint8_t flags;
  int8_t signal;          /* дБм, 127 — неизвестен */
  uint8_t battery;        /* проценты, 255 — неизвестна */
  uint8_t why;            /* сопряжённое не соединяется: BLUETOOTH_WHY_… */
  char name[64];          /* UTF-8, нуль в конце; имени нет — пустое */
};
struct bluetooth_state {
  uint8_t address[6];     /* свой адрес */
  uint8_t question;       /* BLUETOOTH_NOTHING или вопрос, на который ещё не ответили */
  uint8_t kind;           /* какое устройство сопрягается */
  uint32_t code;          /* число к вопросу */
  uint8_t device[6];      /* какое устройство сопрягается: его адрес */
  uint8_t type;
  uint8_t reserved;
};

/* Чьи объявления слушать. */
enum {
  BLUETOOTH_BY_ALL = 0,
  BLUETOOTH_BY_ADDRESS = 1,  /* in: struct bluetooth_address */
  BLUETOOTH_BY_NAME = 2,     /* in: начало имени */
  BLUETOOTH_BY_SERVICE = 3,  /* in: номер вида данных из реестра Bluetooth, два байта, младший первым */
  BLUETOOTH_BY_COMPANY = 4   /* in: номер производителя, так же */
};
/* Запись BLUETOOTH_TAKE: объявление или присланная величина. За ней — size байтов. Объявление — это части: длина, вид, содержимое
 * (Core Specification Supplement, часть A); вид 0xFF — данные производителя, 0x16 — данные службы. */
struct bluetooth_record {
  uint8_t address[6];
  uint8_t type;
  int8_t signal;          /* у величины — 127 */
  uint32_t time;          /* мс с включения */
  uint16_t value;         /* номер величины; у объявления — 0 */
  uint16_t size;
};
/* Величина из таблицы устройства (в стандарте — characteristic). Короткий номер из реестра, например 0x2A6E «температура», записан
 * внутри длинного: байты 12 и 13, а остальные — 0000xxxx-0000-1000-8000-00805F9B34FB. Младший байт — первый. */
enum { BLUETOOTH_CAN_READ = 2, BLUETOOTH_CAN_WRITE_FAST = 4 /* без подтверждения */, BLUETOOTH_CAN_WRITE = 8, BLUETOOTH_CAN_FOLLOW = 48 /* хватит любого из двух разрядов */ };
struct bluetooth_value {
  uint8_t uuid[16];
  uint8_t service[16];    /* раздел таблицы, где она лежит */
  uint16_t number;
  uint16_t abilities;     /* BLUETOOTH_CAN_… */
};
enum { BLUETOOTH_VALUE_LIMIT = 512, BLUETOOTH_DATA_LIMIT = 1600 /* хватит места на любую запись BLUETOOTH_TAKE */ };
