/* Commander. Создано render.py. Координаты в сетке самого значка.
 * Для вывода используйте x_экрана = x_начала + x * размер / grid, так же по Y.
 * Части обходите по порядку, каждую заливайте одним общим контуром.
 * Отдельно обводить границы не нужно. Цвет хранится без предумножения.
 */
#ifndef CMD_ICONS_H
#define CMD_ICONS_H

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

typedef enum {
    CMD_ICON_PARENT = 0,  /* ..   Вверх */
    CMD_ICON_FOLDER = 1,  /* Папка */
    CMD_ICON_GAME = 2,  /* SPG · SNA · Z80 */
    CMD_ICON_TAPE = 3,  /* TAP */
    CMD_ICON_FLOPPY = 4,  /* TRD · SCL · A: */
    CMD_ICON_CODE = 5,  /* $C · ELF · BIN */
    CMD_ICON_TEXT = 6,  /* TXT · INI */
    CMD_ICON_FILE = 7,  /* WMF · файл */
    CMD_ICON_PICTURE = 8,  /* JPG · PNG */
    CMD_ICON_MOVIE = 9,  /* AVI */
    CMD_ICON_MUSIC = 10,  /* Звук */
    CMD_ICON_ARCHIVE = 11,  /* ZIP · RAR */
    CMD_ICON_DISC = 12,  /* Образ */
    CMD_ICON_NETWORK = 13,  /* Сеть */
    CMD_ICON_USB = 14,  /* USB */
    CMD_ICON_SD = 15,  /* SD */
    CMD_ICON_CHIP = 16,  /* Система */
    CMD_ICON_FOLDERPLUS = 17,  /* Создать */
    CMD_ICON_VIEW = 18,  /* Просмотр */
    CMD_ICON_LIST = 19,  /* Подробно */
    CMD_ICON_BRIEF = 20,  /* Кратко */
    CMD_ICON_SORT = 21,  /* Сортировка */
    CMD_ICON_FILTER = 22,  /* Фильтр */
    CMD_ICON_TRASH = 23,  /* Удалить */
    CMD_ICON_COPY = 24,  /* Копия */
    CMD_ICON_MOVE = 25,  /* Перенос */
    CMD_ICON_RENAME = 26,  /* Имя */
    CMD_ICON_EXTRACT = 27,  /* Открыть с… */
    CMD_ICON_TICK = 28,  /* Отметить */
    CMD_ICON_PLAY = 29,  /* Пуск */
    CMD_ICON_PAUSE = 30,  /* Пауза */
    CMD_ICON_SOUND = 31,  /* Громкость */
    CMD_ICON_BARS = 32,  /* Играет */
    CMD_ICON_NEXT = 33,  /* Далее */
    CMD_ICON_PREV = 34,  /* Назад */
    CMD_ICON_MENU = 35,  /* Меню */
    CMD_ICON_TUNE = 36,  /* Настройки */
    CMD_ICON_SEARCH = 37,  /* Поиск */
    CMD_ICON_LOCK = 38,  /* Чтение */
    CMD_ICON_RESTART = 39,  /* Повтор */
    CMD_ICON_MORE = 40,  /* Ещё */
    CMD_ICON_WARNING = 41,  /* Ошибка */
    CMD_ICON_INFO = 42,  /* Сведения */
    CMD_ICON_HEX = 43,  /* Байты */
    CMD_ICON_DOWN = 44,  /* Раскрыть */
    CMD_ICON_RIGHT = 45,  /* Далее */
    CMD_ICON_BACK = 46,  /* Вернуться */
    CMD_ICON_CLOSE = 47,  /* Закрыть */
    CMD_ICON_SUN = 48,  /* Ясно */
    CMD_ICON_PARTLY = 49,  /* Малооблачно */
    CMD_ICON_CLOUD = 50,  /* Облачно */
    CMD_ICON_SNOW = 51,  /* Снег */
    CMD_ICON_RAIN = 52,  /* Дождь */
    CMD_ICON_WIFI0 = 53,  /* Нет сети */
    CMD_ICON_WIFI1 = 54,  /* Слабый */
    CMD_ICON_WIFI2 = 55,  /* Средний */
    CMD_ICON_WIFI3 = 56,  /* Сильный */
    CMD_ICON_POINTER = 57,  /* Стрелка */
    CMD_ICON_HAND = 58,  /* Рука */
    CMD_ICON_BUSY = 59,  /* Ожидание */
    CMD_ICON_COUNT
} cmd_icon_id_t;

typedef struct {
    const char *extension;  /* нижний регистр ASCII без начальной точки */
    cmd_icon_id_t icon;
} cmd_icon_ext_t;

#define CMD_ICON_EXT_COUNT 24

extern const cmd_icon_t cmd_icons[CMD_ICON_COUNT];
extern const cmd_icon_ext_t cmd_icon_extensions[CMD_ICON_EXT_COUNT];

/* Допускается начальная точка и любой регистр. При отсутствии совпадения
 * возвращает CMD_ICON_FILE. Для папки и .. выбирайте FOLDER и PARENT явно. */
cmd_icon_id_t cmd_icon_for_extension(const char *extension);

#endif /* CMD_ICONS_H */
