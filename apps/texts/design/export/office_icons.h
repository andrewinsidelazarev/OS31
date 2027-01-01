/* Создано texts.py. Сначала подключайте общие типы Commander или ОС. */
#ifndef OFFICE_ICONS_H
#define OFFICE_ICONS_H
#if defined(__has_include)
#  if __has_include("cmd_icons.h")
#    include "cmd_icons.h"
#  elif __has_include("os_icons.h")
#    include "os_icons.h"
#  endif
#endif
#if !defined(CMD_ICONS_H) && !defined(OS_ICONS_H)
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
    OFFICE_ICON_TEXTS = 0,  /* Тексты */
    OFFICE_ICON_UNDO = 1,  /* Отменить */
    OFFICE_ICON_REDO = 2,  /* Вернуть */
    OFFICE_ICON_BOLD = 3,  /* Жирный */
    OFFICE_ICON_ITALIC = 4,  /* Курсив */
    OFFICE_ICON_UNDERLINE = 5,  /* Подчёркнутый */
    OFFICE_ICON_STRIKE = 6,  /* Зачёркнутый */
    OFFICE_ICON_SUPERSCRIPT = 7,  /* Верхний индекс */
    OFFICE_ICON_SUBSCRIPT = 8,  /* Нижний индекс */
    OFFICE_ICON_INK_COLOR = 9,  /* Цвет букв */
    OFFICE_ICON_MARKER = 10,  /* Маркер */
    OFFICE_ICON_CLEAR_FORMAT = 11,  /* Снять оформление */
    OFFICE_ICON_ALIGN_LEFT = 12,  /* Слева */
    OFFICE_ICON_ALIGN_CENTER = 13,  /* По центру */
    OFFICE_ICON_ALIGN_RIGHT = 14,  /* Справа */
    OFFICE_ICON_ALIGN_JUSTIFY = 15,  /* По ширине */
    OFFICE_ICON_NUMBERED = 16,  /* Нумерация */
    OFFICE_ICON_INDENT = 17,  /* Увеличить отступ */
    OFFICE_ICON_OUTDENT = 18,  /* Уменьшить отступ */
    OFFICE_ICON_SPACING = 19,  /* Интервалы и отступы */
    OFFICE_ICON_PILCROW = 20,  /* Знаки абзаца */
    OFFICE_ICON_RULER = 21,  /* Линейка */
    OFFICE_ICON_TABLE = 22,  /* Таблица */
    OFFICE_ICON_PAGE_BREAK = 23,  /* Разрыв страницы */
    OFFICE_ICON_LINK = 24,  /* Ссылка */
    OFFICE_ICON_SYMBOL = 25,  /* Особый знак */
    OFFICE_ICON_PAGE_GAP = 26,  /* Поля между страницами */
    OFFICE_ICON_THEME = 27,  /* Тема программы */
    OFFICE_ICON_PAGES = 28,  /* Страницы */
    OFFICE_ICON_CONTENTS = 29,  /* Содержание */
    OFFICE_ICON_CLIPBOARD = 30,  /* Буфер обмена */
    OFFICE_ICON_DOWNLOAD = 31,  /* Скачать шрифт */
    OFFICE_ICON_MORNING = 32,  /* Утро */
    OFFICE_ICON_NOON = 33,  /* День */
    OFFICE_ICON_EVENING = 34,  /* Вечер */
    OFFICE_ICON_NIGHT = 35,  /* Ночь */
    OFFICE_ICON_COUNT
} office_icon_id_t;

extern const cmd_icon_t office_icons[OFFICE_ICON_COUNT];

#endif /* OFFICE_ICONS_H */
