/* Создано icons.py. Заливки идут по порядку. Масштаб равен размеру / grid.
 * В совместной сборке добавьте каталог Commander/ui_design/export в путь заголовков. */
#ifndef OS_ICONS_H
#define OS_ICONS_H

#if defined(__has_include)
#  if __has_include("cmd_icons.h")
#    include "cmd_icons.h"
#  endif
#endif
#ifndef CMD_ICONS_H
#include <stdint.h>

typedef enum {
    CMD_PATH_MOVE, CMD_PATH_LINE, CMD_PATH_QUAD, CMD_PATH_CUBIC, CMD_PATH_CLOSE
} cmd_path_op_t;

typedef enum {
    CMD_FILL_NONZERO, CMD_FILL_EVEN_ODD
} cmd_fill_rule_t;

/* MOVE, LINE используют первую пару. QUAD — контрольную точку и конец.
 * CUBIC — две контрольные точки и конец. У CLOSE все поля координат нулевые. */
typedef struct {
    cmd_path_op_t op;
    float x1, y1, x2, y2, x3, y3;
} cmd_icon_cmd_t;

typedef struct {
    const cmd_icon_cmd_t *commands;
    uint16_t command_count;
    uint8_t fill_rule;  /* значение cmd_fill_rule_t */
    uint8_t tintable;   /* 1 — основной цвет можно заменить, например на курсоре */
    uint32_t argb;      /* AARRGGBB, тёмная тема */
    uint32_t light_argb;
} cmd_icon_part_t;

typedef struct {
    const cmd_icon_part_t *parts;
    uint16_t part_count;
    uint16_t grid;      /* сторона квадрата, начало в левом верхнем углу */
} cmd_icon_t;
#endif

typedef enum {
    OS_ICON_MONITOR = 0,  /* Монитор */
    OS_ICON_KEYBOARD = 1,  /* Клавиатура */
    OS_ICON_MOUSE = 2,  /* Мышь */
    OS_ICON_BLUETOOTH = 3,  /* Bluetooth */
    OS_ICON_CLOCK = 4,  /* Часы */
    OS_ICON_CALENDAR = 5,  /* Календарь */
    OS_ICON_GLOBE = 6,  /* Язык и интернет */
    OS_ICON_SHIELD = 7,  /* Защита */
    OS_ICON_UPDATE = 8,  /* Обновление */
    OS_ICON_APPS = 9,  /* Приложения */
    OS_ICON_DESKTOP = 10,  /* Рабочий стол */
    OS_ICON_GEAR = 11,  /* Настройки */
    OS_ICON_HEADPHONES = 12,  /* Наушники */
    OS_ICON_PHONE = 13,  /* Телефон */
    OS_ICON_COMPUTER = 14,  /* Компьютер */
    OS_ICON_THERMOMETER = 15,  /* Температура */
    OS_ICON_BATTERY = 16,  /* Заряд */
    OS_ICON_ROUTER = 17,  /* Роутер */
    OS_ICON_PROXY = 18,  /* Прокси-сервер */
    OS_ICON_SHARE = 19,  /* Общие папки */
    OS_ICON_POWER = 20,  /* Питание */
    OS_ICON_WIDGET = 21,  /* Виджет */
    OS_ICON_HDD = 22,  /* Жёсткий диск */
    OS_ICON_MOON = 23,  /* Ясная ночь */
    OS_ICON_PARTLY_NIGHT = 24,  /* Облака ночью */
    OS_ICON_FOG = 25,  /* Туман */
    OS_ICON_DRIZZLE = 26,  /* Морось */
    OS_ICON_SLEET = 27,  /* Дождь со снегом */
    OS_ICON_STORM = 28,  /* Гроза */
    OS_ICON_WIND = 29,  /* Ветер */
    OS_ICON_PRESSURE = 30,  /* Давление */
    OS_ICON_DROP = 31,  /* Осадки */
    OS_ICON_PIN = 32,  /* Место */
    OS_ICON_VIEWER = 33,  /* Просмотр */
    OS_ICON_FULLSCREEN = 34,  /* На весь экран */
    OS_ICON_WINDOW = 35,  /* Вернуть в окно */
    OS_ICON_WRAP = 36,  /* Перенос строк */
    OS_ICON_ENCODING = 37,  /* Кодировка */
    OS_ICON_LETTERS = 38,  /* Величина букв */
    OS_ICON_MUSIC_APP = 39,  /* Музыка */
    OS_ICON_REPEAT = 40,  /* Повтор списка */
    OS_ICON_REPEAT_ONE = 41,  /* Повтор песни */
    OS_ICON_SHUFFLE = 42,  /* Вперемешку */
    OS_ICON_MUTE = 43,  /* Без звука */
    OS_ICON_DAC = 44,  /* ЦАП */
    OS_ICON_EVO_CARD = 45,  /* Карта в Evo */
    OS_ICON_LEVEL = 46,  /* Нормализатор */
    OS_ICON_MINIMIZE = 47,  /* Свернуть */
    OS_ICON_COUNT
} os_icon_id_t;

/* music в общем словаре — файл Commander. Для программы искать music_app. */
#define OS_ICON_MUSIC OS_ICON_MUSIC_APP

extern const cmd_icon_t os_icons[OS_ICON_COUNT];

#endif /* OS_ICONS_H */
