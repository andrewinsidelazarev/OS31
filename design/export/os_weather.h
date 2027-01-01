/* Погода в оболочке OS31. Подключать после cmd_theme.h.
 * Размеры в точках рабочей области. Текст и значки заданы по центру Y.
 * Суффиксы 100, 95 и 90 — размер рабочей области, индекс цвета — тема.
 * У прямоугольников правая и нижняя границы не входят в заливку. */
#ifndef OS_WEATHER_H
#define OS_WEATHER_H

/* Liberation Sans, высоты строк атласа. */
#define OS_WEATHER_TITLE 24
#define OS_WEATHER_LABEL 18
#define OS_WEATHER_BODY 16
#define OS_WEATHER_LINE_24 30
#define OS_WEATHER_LINE_18 22
#define OS_WEATHER_LINE_16 20

/* Виджет. Ширина постоянна и при ошибке поверх прежнего прогноза.
 * На панели и полосе вся группа стоит по центру, зазоры одинаковы. */
#define OS_WEATHER_PANEL_H 52
#define OS_WEATHER_PANEL_PAD_Y 6
#define OS_WEATHER_PANEL_W 108
#define OS_WEATHER_PANEL_CELL 40
#define OS_WEATHER_PANEL_ICON 24
#define OS_WEATHER_PANEL_FONT 18
#define OS_WEATHER_PANEL_GAP 8
#define OS_WEATHER_PANEL_ALERT 20
#define OS_WEATHER_PANEL_R 8
#define OS_WEATHER_BAR_H 34
#define OS_WEATHER_BAR_PAD_Y 3
#define OS_WEATHER_BAR_W 94
#define OS_WEATHER_BAR_CELL 28
#define OS_WEATHER_BAR_ICON 18
#define OS_WEATHER_BAR_FONT 16
#define OS_WEATHER_BAR_GAP 6
#define OS_WEATHER_BAR_ALERT 18
#define OS_WEATHER_BAR_R 7
#define OS_WEATHER_PAD_X 6
#define OS_WEATHER_CELL_GAP 4
#define OS_WEATHER_MARK_W 24
#define OS_WEATHER_MARK_H 2
#define OS_WEATHER_MARK_BOTTOM 2

/* Отдельная плитка под часами. Один слой стекла на обоях. */
#define OS_WEATHER_FREE_MARGIN 12
#define OS_WEATHER_FREE_GAP 12
#define OS_WEATHER_FREE_MIN_W 160
#define OS_WEATHER_FREE_MAX_W 268
#define OS_WEATHER_FREE_H 68
#define OS_WEATHER_FREE_R 10
#define OS_WEATHER_GLASS_ALPHA 0x70
#define OS_WEATHER_FREE_ICON 44
#define OS_WEATHER_FREE_CX 34
#define OS_WEATHER_FREE_PAD 12
#define OS_WEATHER_FREE_TEXT_X 68
#define OS_WEATHER_FREE_TOP_CY 21
#define OS_WEATHER_FREE_BOTTOM_CY 51
#define OS_WEATHER_FREE_ALERT 22
#define OS_WEATHER_FREE_ALERT_GAP 8

/* Корпус и привязка. Зазор от панели, полосы или всей правой колонки. */
#define OS_WEATHER_W 480
#define OS_WEATHER_R 16
#define OS_WEATHER_PAD 24
#define OS_WEATHER_INSET 16
#define OS_WEATHER_RULE 1
#define OS_WEATHER_SCREEN_GAP 8
#define OS_WEATHER_PANEL_GAP_Y 6
#define OS_WEATHER_SIDE_GAP 12
#define OS_WEATHER_SHADOW_DY 8
#define OS_WEATHER_SHADOW_BLUR 60
#define OS_WEATHER_SHADOW_ALPHA 0x90

/* Сейчас. Размеры шестерёнки включают поле для нажатия. */
#define OS_WEATHER_NOW_ICON 72
#define OS_WEATHER_NOW_CX 60
#define OS_WEATHER_NOW_CY 52
#define OS_WEATHER_NOW_X 114
#define OS_WEATHER_PLACE_CY 34
#define OS_WEATHER_TEMP_CY 70
#define OS_WEATHER_SKY_GAP 16
#define OS_WEATHER_GEAR_CX 444
#define OS_WEATHER_GEAR_CY 34
#define OS_WEATHER_GEAR_CELL 40
#define OS_WEATHER_GEAR_ICON 24
#define OS_WEATHER_GEAR_R 9
#define OS_WEATHER_GEAR_GAP 12

/* Три показателя. Отсчёт от угла плиты, включая центры надписей. */
#define OS_WEATHER_FACT_Y 104
#define OS_WEATHER_FACT_H 76
#define OS_WEATHER_FACT_R 12
#define OS_WEATHER_FACT_ICON 20
#define OS_WEATHER_FACT_GAP 6
#define OS_WEATHER_FACT_PAD 8
#define OS_WEATHER_FACT_TITLE_CY 126
#define OS_WEATHER_FACT_VALUE_CY 155
#define OS_WEATHER_FACT_LINE_PAD 14
#define OS_WEATHER_WIND_END 142
#define OS_WEATHER_PRESSURE_END 306

/* Дни. Отступ до строки i = DAYS_Y + i * STEP. Ноль дней — без заголовков.
 * Границы отрезка температур заданы центрами его круглых концов. */
#define OS_WEATHER_DAYS_MAX 6
#define OS_WEATHER_COLUMNS_CY 206
#define OS_WEATHER_DAYS_Y 224
#define OS_WEATHER_STEP_100 42
#define OS_WEATHER_STEP_95 40
#define OS_WEATHER_STEP_90 38
#define OS_WEATHER_DAY_W 82
#define OS_WEATHER_DATE_X 54
#define OS_WEATHER_DAY_ICON 26
#define OS_WEATHER_DAY_CX 124
#define OS_WEATHER_RAIN_CX 190
#define OS_WEATHER_RAIN_W 88
#define OS_WEATHER_LOW_RIGHT 286
#define OS_WEATHER_DEGREE_W 50
#define OS_WEATHER_SCALE_X 300
#define OS_WEATHER_SCALE_W 94
#define OS_WEATHER_SCALE_H 6

/* Подвал. Ординаты от верхней линии подвала. */
#define OS_WEATHER_FOOT_H 76
#define OS_WEATHER_FOOT_CY 38
#define OS_WEATHER_FOOT_GAP 14
#define OS_WEATHER_FOOT_DY 12
#define OS_WEATHER_REFRESH_W 148
#define OS_WEATHER_REFRESH_ICON 20
#define OS_WEATHER_REFRESH_GAP 8
#define OS_WEATHER_BUTTON_H 38
#define OS_WEATHER_BUTTON_R 9

/* Место не задано, первый запрос, ошибка без сохранённых данных. */
#define OS_WEATHER_EMPTY_H 184
#define OS_WEATHER_EMPTY_ICON 44
#define OS_WEATHER_EMPTY_CX 46
#define OS_WEATHER_EMPTY_CY 56
#define OS_WEATHER_EMPTY_X 86
#define OS_WEATHER_EMPTY_TITLE_CY 38
#define OS_WEATHER_EMPTY_NOTE_CY 73
#define OS_WEATHER_CHOOSE_CY 139
#define OS_WEATHER_FOCUS_OUT 4
#define OS_WEATHER_FOCUS_LINE 2
#define OS_WEATHER_HOVER_INSET 3

/* Роли красок. У значков неба — родные пары цветов из таблиц C. */
#define OS_WEATHER_PANEL_BG cmd_argb_head
#define OS_WEATHER_GLASS cmd_argb_bg
#define OS_WEATHER_HOVER cmd_argb_hover
#define OS_WEATHER_OPEN cmd_argb_lift
#define OS_WEATHER_MARK cmd_argb_accent
#define OS_WEATHER_SHADOW cmd_argb_shadow
#define OS_WEATHER_PLATE_BG cmd_argb_pop
#define OS_WEATHER_PLATE_EDGE cmd_argb_edge
#define OS_WEATHER_LINE cmd_argb_line
#define OS_WEATHER_FG cmd_argb_ink
#define OS_WEATHER_TEXT cmd_argb_soft
#define OS_WEATHER_NOTE cmd_argb_dim
#define OS_WEATHER_TEMP cmd_argb_accent
#define OS_WEATHER_GEAR cmd_argb_soft
#define OS_WEATHER_FACT_BG cmd_argb_head
#define OS_WEATHER_FACT_INK cmd_argb_blue
#define OS_WEATHER_RAIN cmd_argb_blue
#define OS_WEATHER_TODAY cmd_argb_accent
#define OS_WEATHER_WEEKEND cmd_argb_red
#define OS_WEATHER_TRACK cmd_argb_lift
#define OS_WEATHER_RANGE cmd_argb_accent
#define OS_WEATHER_ALERT cmd_argb_red
#define OS_WEATHER_CHOOSE cmd_argb_accent
#define OS_WEATHER_MAIN_FG cmd_argb_deep
#define OS_WEATHER_BUTTON_BG cmd_argb_lift
#define OS_WEATHER_BUTTON_FG cmd_argb_ink
#define OS_WEATHER_BUTTON_EDGE cmd_argb_edge
#define OS_WEATHER_FOCUS cmd_argb_accent

#endif /* OS_WEATHER_H */
