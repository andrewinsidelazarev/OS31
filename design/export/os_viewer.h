/* Просмотр в OS31. Подключать после cmd_theme.h. Размеры в точках клиента,
 * без рамки и полей HDMI. Начало слева вверху, конец прямоугольника не входит.
 * Суффикс — размер рабочей области в процентах. Краски выбираются по теме. */
#ifndef OS_VIEWER_H
#define OS_VIEWER_H

/* SCREEN_OPEN. При нехватке места вычесть из SCREEN_ROOM рамку 16 × 40.
 * Для SCREEN_FULL взять всю рабочую область. */
#define OS_VIEWER_W_100 1120
#define OS_VIEWER_H_100 600
#define OS_VIEWER_W_95 1056
#define OS_VIEWER_H_95 564
#define OS_VIEWER_W_90 992
#define OS_VIEWER_H_90 528
#define OS_VIEWER_FRAME_W 16
#define OS_VIEWER_FRAME_H 40
#define OS_VIEWER_MIN_W 520
#define OS_VIEWER_MIN_H 320
#define OS_VIEWER_COMPACT_W 840

/* Liberation Sans. Для SCREEN_TEXT от центра отнять половину высоты строки.
 * Размеры букв при смене рабочей области остаются прежними. */
#define OS_VIEWER_TITLE 24
#define OS_VIEWER_LABEL 18
#define OS_VIEWER_BODY 16
#define OS_VIEWER_KEY_FONT 14
#define OS_VIEWER_LINE_24 30
#define OS_VIEWER_LINE_18 22
#define OS_VIEWER_LINE_16 20
#define OS_VIEWER_LINE_14 18

/* Обе полосы. Для кнопок со значком и словом центрировать всю пару. */
#define OS_VIEWER_PAD 16
#define OS_VIEWER_GAP 10
#define OS_VIEWER_GROUP_GAP 16
#define OS_VIEWER_RULE 1
#define OS_VIEWER_FILE_ICON 28
#define OS_VIEWER_FILE_GAP 12
#define OS_VIEWER_CELL 44
#define OS_VIEWER_BUTTON_H 40
#define OS_VIEWER_BUTTON_R 9
#define OS_VIEWER_ICON 22
#define OS_VIEWER_ICON_GAP 8
#define OS_VIEWER_MARK_W 24
#define OS_VIEWER_MARK_H 2
#define OS_VIEWER_MARK_BOTTOM 2
#define OS_VIEWER_FOCUS_OUT 4
#define OS_VIEWER_FOCUS_LINE 2
#define OS_VIEWER_HOVER_INSET 3
#define OS_VIEWER_SHADOW_DY 8
#define OS_VIEWER_SHADOW_BLUR 60
#define OS_VIEWER_SHADOW_ALPHA 0x90

/* Картинка. Полоса снизу, в узком окне две строки. В полном экране
 * положить полосу поверх картинки, после скрытия восстановить фон и точки. */
#define OS_VIEWER_BAR_H_100 72
#define OS_VIEWER_BAR_H_95 68
#define OS_VIEWER_BAR_H_90 64
#define OS_VIEWER_FILE_H 60
#define OS_VIEWER_ACTIONS_H 56
#define OS_VIEWER_META_DY 12
#define OS_VIEWER_COUNT_W 104
#define OS_VIEWER_COUNT_PAD 12
#define OS_VIEWER_NAV_ICON 24
#define OS_VIEWER_WALL_W 188
#define OS_VIEWER_FULL_W 84
#define OS_VIEWER_FLOAT_BOTTOM 20
#define OS_VIEWER_FLOAT_R 16
#define OS_VIEWER_FLOAT_ALPHA 0xF5
#define OS_VIEWER_HIDE_MS 2500

/* Текст. Верхняя строка, снизу номер и клавиши. В узком окне у переноса,
 * крупных букв и поиска остаётся только знак, у кодировки всегда видно имя. */
#define OS_VIEWER_HEAD_H_100 64
#define OS_VIEWER_HEAD_H_95 62
#define OS_VIEWER_HEAD_H_90 60
#define OS_VIEWER_WRAP_W 124
#define OS_VIEWER_LETTERS_W 118
#define OS_VIEWER_CODE_W 152
#define OS_VIEWER_CODE_ARROW 18
#define OS_VIEWER_FIND_W 110
#define OS_VIEWER_FOOT_H 44
#define OS_VIEWER_KEY_H 24
#define OS_VIEWER_KEY_R 6
#define OS_VIEWER_KEY_PAD 7
#define OS_VIEWER_KEY_LABEL 8
#define OS_VIEWER_KEY_GAP 18
#define OS_VIEWER_NOTICE_ICON 20
#define OS_VIEWER_NOTICE_GAP 8

/* Строка файла получает один номер, даже если на экране заняла несколько.
 * Для ширины номера взять максимум из GUTTER_MIN и ширины числа с полями. */
#define OS_VIEWER_STEP 28
#define OS_VIEWER_STEP_LARGE 36
#define OS_VIEWER_TEXT_PAD_Y 12
#define OS_VIEWER_GUTTER_MIN 56
#define OS_VIEWER_GUTTER_PAD 14
#define OS_VIEWER_TEXT_LEFT 20
#define OS_VIEWER_TEXT_RIGHT 30
#define OS_VIEWER_TAB_SPACES 4
#define OS_VIEWER_SCROLL_RIGHT 10
#define OS_VIEWER_SCROLL_W 4
#define OS_VIEWER_SCROLL_GRAB_W 8
#define OS_VIEWER_SCROLL_MIN_H 28
#define OS_VIEWER_SCROLL_HIT 20
#define OS_VIEWER_SCROLL_GAP 10
#define OS_VIEWER_SCROLL_X_STEP 48

/* Ctrl+F. Поле занимает место от PAD до левого края области счётчика. */
#define OS_VIEWER_SEARCH_H 60
#define OS_VIEWER_FIELD_H 44
#define OS_VIEWER_FIELD_R 9
#define OS_VIEWER_FIELD_PAD 12
#define OS_VIEWER_SEARCH_ICON 20
#define OS_VIEWER_SEARCH_CX 21
#define OS_VIEWER_SEARCH_TEXT 40
#define OS_VIEWER_CARET_W 2
#define OS_VIEWER_CARET_H 22
#define OS_VIEWER_RESULT_W 182
#define OS_VIEWER_BACK_W 110
#define OS_VIEWER_FORWARD_W 124
#define OS_VIEWER_HIT_R 4
#define OS_VIEWER_HIT_PAD 2
#define OS_VIEWER_HIT_LINE 2

/* Кодировки рисует общий список оболочки. */

/* Чтение, пустой файл, ошибка. Смещения от центра клиента по Y. */
#define OS_VIEWER_WAIT_MS 500
#define OS_VIEWER_STATE_ICON 56
#define OS_VIEWER_STATE_ICON_DY -44
#define OS_VIEWER_STATE_TITLE_DY 16
#define OS_VIEWER_STATE_NAME_DY 52
#define OS_VIEWER_STATE_NAME_W 640
#define OS_VIEWER_ERROR_SHIFT 48
#define OS_VIEWER_ERROR_DETAIL_DY 38
#define OS_VIEWER_RETRY_DY 100
#define OS_VIEWER_RETRY_W 164

/* FILL и TEXT берут младшие 24 бита. BOX и PATH используют AARRGGBB.
 * Для тени и плавающей полосы заменить старший байт на заданную альфу. */
#define OS_VIEWER_CANVAS cmd_argb_bg
#define OS_VIEWER_PAPER cmd_argb_panel
#define OS_VIEWER_BAR cmd_argb_head
#define OS_VIEWER_FLOAT cmd_argb_pop
#define OS_VIEWER_LINE cmd_argb_line
#define OS_VIEWER_EDGE cmd_argb_edge
#define OS_VIEWER_SHADOW cmd_argb_shadow
#define OS_VIEWER_FG cmd_argb_ink
#define OS_VIEWER_TEXT cmd_argb_soft
#define OS_VIEWER_NOTE cmd_argb_dim
#define OS_VIEWER_FOCUS cmd_argb_accent
#define OS_VIEWER_BUTTON_BG cmd_argb_lift
#define OS_VIEWER_BUTTON_FG cmd_argb_ink
#define OS_VIEWER_HOVER cmd_argb_hover
#define OS_VIEWER_PRESS cmd_argb_accent
#define OS_VIEWER_PRESS_FG cmd_argb_deep
#define OS_VIEWER_DISABLED cmd_argb_muted
#define OS_VIEWER_FIELD_BG cmd_argb_field
#define OS_VIEWER_FIELD_EDGE cmd_argb_edge
#define OS_VIEWER_FIELD_FG cmd_argb_ink
#define OS_VIEWER_PLACEHOLDER cmd_argb_dim
#define OS_VIEWER_CARET cmd_argb_accent
#define OS_VIEWER_KEY_BG cmd_argb_head
#define OS_VIEWER_KEY_EDGE cmd_argb_edge
#define OS_VIEWER_KEY_FG cmd_argb_accent
#define OS_VIEWER_SCROLL_BASE cmd_argb_rail
#define OS_VIEWER_SCROLL_GRIP cmd_argb_muted
#define OS_VIEWER_SCROLL_HOT cmd_argb_accent
#define OS_VIEWER_HIT_BG cmd_argb_mark
#define OS_VIEWER_HIT_MARK cmd_argb_green
#define OS_VIEWER_CURRENT_BG cmd_argb_accent
#define OS_VIEWER_CURRENT_FG cmd_argb_deep
#define OS_VIEWER_ALERT cmd_argb_red
#define OS_VIEWER_WARNING cmd_argb_yellow
#define OS_VIEWER_DOCUMENT cmd_argb_blue

#endif /* OS_VIEWER_H */
