/* Свёрнутая «Музыка» в оболочке OS31. Подключить после cmd_theme.h.
 * Точки до полей HDMI. Начало в левом верхнем углу, правый и нижний
 * края исключены. CX, CY — центры. Краски с индексом темы и пары
 * OS_PLAYING_PAINT(SIGNAL, theme) заданы в AARRGGBB. */
#ifndef OS_PLAYING_H_INCLUDED
#define OS_PLAYING_H_INCLUDED

/* Liberation Sans и высота строки в атласе. */
#define OS_PLAYING_TITLE 24
#define OS_PLAYING_LABEL 18
#define OS_PLAYING_BODY 16
#define OS_PLAYING_SMALL 14
#define OS_PLAYING_LINE_24 30
#define OS_PLAYING_LINE_18 22
#define OS_PLAYING_LINE_16 20
#define OS_PLAYING_LINE_14 18

/* На обеих панелях одна кнопка слева от погоды. */
#define OS_PLAYING_PANEL_H 52
#define OS_PLAYING_PANEL_PAD_Y 6
#define OS_PLAYING_PANEL_W 116
#define OS_PLAYING_PANEL_CELL 40
#define OS_PLAYING_PANEL_R 8
#define OS_PLAYING_PANEL_ICON 24
#define OS_PLAYING_PANEL_FONT 18
#define OS_PLAYING_PANEL_GAP 8
#define OS_PLAYING_PANEL_PAD_X 8
#define OS_PLAYING_BAR_H 34
#define OS_PLAYING_BAR_PAD_Y 3
#define OS_PLAYING_BAR_W 64
#define OS_PLAYING_BAR_CELL 28
#define OS_PLAYING_BAR_R 7
#define OS_PLAYING_BAR_ICON 18
#define OS_PLAYING_BAR_STATE 18
#define OS_PLAYING_BAR_GAP 8
#define OS_PLAYING_CELL_GAP 4
#define OS_PLAYING_MARK_W 24
#define OS_PLAYING_MARK_H 2
#define OS_PLAYING_MARK_BOTTOM 2

/* Одна раскладка на стекле и на плите. */
#define OS_PLAYING_W 368
#define OS_PLAYING_H 208
#define OS_PLAYING_FREE_MARGIN 12
#define OS_PLAYING_FREE_GAP 12
#define OS_PLAYING_FREE_R 10
#define OS_PLAYING_GLASS_ALPHA 0xB8
#define OS_PLAYING_PLATE_R 16
#define OS_PLAYING_PANEL_GAP_Y 6
#define OS_PLAYING_SCREEN_GAP 8
#define OS_PLAYING_SHADOW_DY 8
#define OS_PLAYING_SHADOW_BLUR 60
#define OS_PLAYING_SHADOW_ALPHA 0x90
#define OS_PLAYING_RULE 1
#define OS_PLAYING_PAD 16

/* Верхний блок целиком возвращает окно. Квадрат обложки начинается
 * в (PAD, PAD). У пластинки все радиусы в точках. */
#define OS_PLAYING_RESTORE_PAD 12
#define OS_PLAYING_RESTORE_H 96
#define OS_PLAYING_RESTORE_R 8
#define OS_PLAYING_COVER 88
#define OS_PLAYING_COVER_R 6
#define OS_PLAYING_RIM_W 2
#define OS_PLAYING_DISC_R 36
#define OS_PLAYING_RINGS 5
#define OS_PLAYING_RING_STEP 4
#define OS_PLAYING_LABEL_R 10
#define OS_PLAYING_HOLE_R 3
#define OS_PLAYING_META_X 120
#define OS_PLAYING_STATE_CY 27
#define OS_PLAYING_STATE_ICON 20
#define OS_PLAYING_ICON_GAP 6
#define OS_PLAYING_ROUTE_GAP 12
#define OS_PLAYING_NAME_CY 60
#define OS_PLAYING_ARTIST_CY 91
#define OS_PLAYING_SINGLE_CY 74

/* Шкала от PAD до W-PAD, ход ручки на GRIP короче. */
#define OS_PLAYING_RAIL_CY 126
#define OS_PLAYING_HIT_H 36
#define OS_PLAYING_TRACK_H 6
#define OS_PLAYING_GRIP 18
#define OS_PLAYING_HALO 24
#define OS_PLAYING_PRESS_DOT 8
#define OS_PLAYING_RAIL_FOCUS_H 32
#define OS_PLAYING_TIME_W 74
#define OS_PLAYING_LEAP_S 10
#define OS_PLAYING_VOLUME_STEP 5
#define OS_PLAYING_TICK_MS 1000

/* Кнопки и время стоят на одной оси. Два боковых центра от W/2. */
#define OS_PLAYING_CONTROL_CY 168
#define OS_PLAYING_PLAY_W 64
#define OS_PLAYING_PLAY_H 48
#define OS_PLAYING_PLAY_R 12
#define OS_PLAYING_PLAY_ICON 28
#define OS_PLAYING_SKIP_DX 64
#define OS_PLAYING_BUTTON_W 44
#define OS_PLAYING_BUTTON_H 40
#define OS_PLAYING_BUTTON_R 9
#define OS_PLAYING_NAV_ICON 24
#define OS_PLAYING_HOVER_INSET 3
#define OS_PLAYING_FOCUS_OUT 4
#define OS_PLAYING_FOCUS_LINE 2

/* Оболочка. На панелях music_app оставляет родные цвета. */
#define OS_PLAYING_PANEL_BG cmd_argb_head
#define OS_PLAYING_GLASS cmd_argb_bg
#define OS_PLAYING_OPEN cmd_argb_lift
#define OS_PLAYING_MARK cmd_argb_accent
#define OS_PLAYING_PLATE_BG cmd_argb_pop
#define OS_PLAYING_EDGE cmd_argb_edge
#define OS_PLAYING_SHADOW cmd_argb_shadow
#define OS_PLAYING_FG cmd_argb_ink
#define OS_PLAYING_TEXT cmd_argb_soft
#define OS_PLAYING_TRACK_BG cmd_argb_edge
#define OS_PLAYING_BUTTON_BG cmd_argb_lift
#define OS_PLAYING_PLAY_FG cmd_argb_play_ink
#define OS_PLAYING_HOVER cmd_argb_hover
#define OS_PLAYING_PRESS cmd_argb_accent
#define OS_PLAYING_PRESS_FG cmd_argb_deep
#define OS_PLAYING_DISABLED_BG cmd_argb_field
#define OS_PLAYING_DISABLED cmd_argb_muted
#define OS_PLAYING_FOCUS cmd_argb_accent

/* На стекле и на выделенной кнопке у цветных надписей своя краска.
 * SIGNAL оставлен для пуска, шкалы и этикетки, как в os_music.h. */
#define OS_PLAYING_PAINT(name, theme) ((theme) == CMD_THEME_LIGHT ? OS_PLAYING_##name##_LIGHT : OS_PLAYING_##name##_DARK)
#define OS_PLAYING_LIVE_DARK 0xFF5CE2C6
#define OS_PLAYING_LIVE_LIGHT 0xFF00523E
#define OS_PLAYING_WAIT_DARK 0xFFFFC465
#define OS_PLAYING_WAIT_LIGHT 0xFF723900
#define OS_PLAYING_ERROR_DARK 0xFFFF9095
#define OS_PLAYING_ERROR_LIGHT 0xFF8B102A
#define OS_PLAYING_SIGNAL_DARK 0xFF5CE2C6
#define OS_PLAYING_SIGNAL_LIGHT 0xFF007964
#define OS_PLAYING_RIM_DARK 0xFF050C13
#define OS_PLAYING_RIM_LIGHT 0xFFD7DCE9
#define OS_PLAYING_SLEEVE_DARK 0xFF102230
#define OS_PLAYING_SLEEVE_LIGHT 0xFFE9F1F5
#define OS_PLAYING_DISC_DARK 0xFF172F40
#define OS_PLAYING_DISC_LIGHT 0xFFD4E6EB
#define OS_PLAYING_GROOVE_DARK 0xFF305365
#define OS_PLAYING_GROOVE_LIGHT 0xFFA0C2CC

#endif /* OS_PLAYING_H_INCLUDED */
