/* Commander. Создано render.py. Все расстояния в точках рабочей области.
 * Ноль по X и Y — её левый верхний угол. Поля HDMI добавляет само ядро.
 * Сначала выбирают размер, затем обращаются, например, к cmd_panel_w[area].
 */
#ifndef CMD_THEME_H
#define CMD_THEME_H

#define CMD_AREA_100 0
#define CMD_AREA_95  1
#define CMD_AREA_90  2
#define CMD_AREA_COUNT 3
#define CMD_THEME_DARK  0
#define CMD_THEME_LIGHT 1
#define CMD_THEME_COUNT 2

/* Исходные цвета AARRGGBB и готовые слова FILL. Порядок — тёмная, светлая.
 * dim — вторичный текст, muted — слабый индикатор, accent — фокус,
 * deep — текст на фокусе, mark — фон отметки, green — галочка,
 * folder — язычок папки, face — лицевая сторона, sky — облако. */
static const unsigned int cmd_argb_bg[] = { 0xFF10121Bu, 0xFFE6EAF4u };
static const unsigned short cmd_rgb565_bg[] = { 0x1083u, 0xE75Eu };
static const unsigned int cmd_argb_panel[] = { 0xFF1A1E2Bu, 0xFFFFFFFFu };
static const unsigned short cmd_rgb565_panel[] = { 0x18E5u, 0xFFFFu };
static const unsigned int cmd_argb_head[] = { 0xFF202536u, 0xFFF6F7FCu };
static const unsigned short cmd_rgb565_head[] = { 0x2127u, 0xF7BFu };
static const unsigned int cmd_argb_line[] = { 0xFF32394Cu, 0xFFD7DCE9u };
static const unsigned short cmd_rgb565_line[] = { 0x31C9u, 0xD6DCu };
static const unsigned int cmd_argb_rail[] = { 0xFF272E40u, 0xFFE6EBF4u };
static const unsigned short cmd_rgb565_rail[] = { 0x2968u, 0xE75Eu };
static const unsigned int cmd_argb_dim[] = { 0xFFA2AEC6u, 0xFF54647Cu };
static const unsigned short cmd_rgb565_dim[] = { 0xA578u, 0x532Fu };
static const unsigned int cmd_argb_soft[] = { 0xFFC4CDE1u, 0xFF384863u };
static const unsigned short cmd_rgb565_soft[] = { 0xC67Bu, 0x3A4Cu };
static const unsigned int cmd_argb_ink[] = { 0xFFF3F5FFu, 0xFF181E34u };
static const unsigned short cmd_rgb565_ink[] = { 0xF7BFu, 0x18E6u };
static const unsigned int cmd_argb_muted[] = { 0xFF78859Fu, 0xFF6E7C96u };
static const unsigned short cmd_rgb565_muted[] = { 0x7C33u, 0x6BF2u };
static const unsigned int cmd_argb_pop[] = { 0xFF272E42u, 0xFFFFFFFFu };
static const unsigned short cmd_rgb565_pop[] = { 0x2968u, 0xFFFFu };
static const unsigned int cmd_argb_lift[] = { 0xFF394158u, 0xFFE4E6F4u };
static const unsigned short cmd_rgb565_lift[] = { 0x3A0Bu, 0xE73Eu };
static const unsigned int cmd_argb_field[] = { 0xFF151A29u, 0xFFF4F6FBu };
static const unsigned short cmd_rgb565_field[] = { 0x18C5u, 0xF7BFu };
static const unsigned int cmd_argb_edge[] = { 0xFF515B76u, 0xFFADB6CFu };
static const unsigned short cmd_rgb565_edge[] = { 0x52CEu, 0xADB9u };
static const unsigned int cmd_argb_accent[] = { 0xFFB5ACFFu, 0xFF5544C5u };
static const unsigned short cmd_rgb565_accent[] = { 0xB55Fu, 0x5238u };
static const unsigned int cmd_argb_deep[] = { 0xFF201B40u, 0xFFFFFFFFu };
static const unsigned short cmd_rgb565_deep[] = { 0x20E8u, 0xFFFFu };
static const unsigned int cmd_argb_mark[] = { 0xFF203839u, 0xFFDCF5EFu };
static const unsigned short cmd_rgb565_mark[] = { 0x21C7u, 0xDFBDu };
static const unsigned int cmd_argb_green[] = { 0xFF61E4BCu, 0xFF007964u };
static const unsigned short cmd_rgb565_green[] = { 0x6717u, 0x03CCu };
static const unsigned int cmd_argb_yellow[] = { 0xFFFFC769u, 0xFFAC6007u };
static const unsigned short cmd_rgb565_yellow[] = { 0xFE2Du, 0xAB01u };
static const unsigned int cmd_argb_red[] = { 0xFFFF898Bu, 0xFFB73047u };
static const unsigned short cmd_rgb565_red[] = { 0xFC51u, 0xB189u };
static const unsigned int cmd_argb_blue[] = { 0xFF80C4FFu, 0xFF226ABEu };
static const unsigned short cmd_rgb565_blue[] = { 0x861Fu, 0x2357u };
static const unsigned int cmd_argb_pink[] = { 0xFFF39CD6u, 0xFFAC337Du };
static const unsigned short cmd_rgb565_pink[] = { 0xF4FAu, 0xA9AFu };
static const unsigned int cmd_argb_hover[] = { 0xFF30374Bu, 0xFFE4E8F6u };
static const unsigned short cmd_rgb565_hover[] = { 0x31C9u, 0xE73Eu };
static const unsigned int cmd_argb_on[] = { 0xFFFFFFFFu, 0xFFFFFFFFu };
static const unsigned short cmd_rgb565_on[] = { 0xFFFFu, 0xFFFFu };
static const unsigned int cmd_argb_shadow[] = { 0xFF060712u, 0xFF313A69u };
static const unsigned short cmd_rgb565_shadow[] = { 0x0842u, 0x31CDu };
static const unsigned int cmd_argb_folder[] = { 0xFFD58C43u, 0xFFB07121u };
static const unsigned short cmd_rgb565_folder[] = { 0xD468u, 0xAB84u };
static const unsigned int cmd_argb_face[] = { 0xFFFFCA68u, 0xFFEFA937u };
static const unsigned short cmd_rgb565_face[] = { 0xFE4Du, 0xED47u };
static const unsigned int cmd_argb_sky[] = { 0xFFDCEAFFu, 0xFF739ACCu };
static const unsigned short cmd_rgb565_sky[] = { 0xDF5Fu, 0x74D9u };
static const unsigned int cmd_argb_play_ink[] = { 0xFF101B20u, 0xFFFFFFFFu };
static const unsigned short cmd_rgb565_play_ink[] = { 0x10E4u, 0xFFFFu };
static const unsigned int cmd_argb_tick_ink[] = { 0xFF101E27u, 0xFFFFFFFFu };
static const unsigned short cmd_rgb565_tick_ink[] = { 0x10E5u, 0xFFFFu };
static const unsigned int cmd_argb_danger_ink[] = { 0xFF221323u, 0xFFFFFFFFu };
static const unsigned short cmd_rgb565_danger_ink[] = { 0x20A4u, 0xFFFFu };
static const unsigned int cmd_argb_card_ink[] = { 0xFFD5CDFFu, 0xFF201B40u };
static const unsigned short cmd_rgb565_card_ink[] = { 0xD67Fu, 0x20E8u };
static const unsigned int cmd_argb_pointer_edge[] = { 0xFF0A0C17u, 0xFF0A0C17u };
static const unsigned short cmd_rgb565_pointer_edge[] = { 0x0863u, 0x0863u };

/* Liberation Sans. Номер указывает кегль в точках. */
#define CMD_FONT_SMALL 14
#define CMD_FONT_BODY 16
#define CMD_FONT_LABEL 18
#define CMD_FONT_TITLE 24

/* Общие поля и геометрия панелей. Суффикс RIGHT означает отступ справа. */
#define CMD_TOP_H 64
#define CMD_BOTTOM_H 64
#define CMD_SIDE 16
#define CMD_GAP 12
#define CMD_PANEL_Y 64
#define CMD_PANEL_RADIUS 16
#define CMD_HEAD_H 57
#define CMD_COLS_H 35
#define CMD_ROW_H 32
#define CMD_ROW_ICON_X 31
#define CMD_ROW_ICON_SIZE 20
#define CMD_ROW_TEXT_BASELINE 21
#define CMD_NAME_X 58
#define CMD_SIZE_RIGHT 145
#define CMD_DATE_RIGHT 35
#define CMD_ROW_FOCUS_X 10
#define CMD_ROW_FOCUS_H 30
#define CMD_ROW_FOCUS_RADIUS 7
#define CMD_SCROLL_RIGHT 9
#define CMD_SCROLL_W 4
#define CMD_SCROLL_GRAB_W 8
#define CMD_SCROLL_MIN_H 28
#define CMD_MINI_Y 10
#define CMD_MINI_H 42
#define CMD_MINI_RADIUS 13
#define CMD_KEY_H 26
#define CMD_KEY_RADIUS 6
#define CMD_BUTTON_H 38
#define CMD_BUTTON_RADIUS 9
#define CMD_FIELD_H 44
#define CMD_FIELD_RADIUS 9
#define CMD_POINTER_W 24
#define CMD_POINTER_H 24

/* Слева направо — 100, 95, 90 %. rows включает .. вне корня.
 * data_rows — число обычных строк под .., в корне доступны все rows.
 * margin_x и margin_y относятся к HDMI. Остальные координаты внутри рабочей области.
 * driver_x, fs_x и device_state_x — начало столбцов страницы устройств.
 * device_pitch_x2 — удвоенный шаг строки. group_x, version_x, state_x — «Система». */
static const unsigned short cmd_screen_w[] = { 1280, 1216, 1152 };
static const unsigned short cmd_screen_h[] = { 720, 684, 648 };
static const unsigned short cmd_margin_x[] = { 0, 32, 64 };
static const unsigned short cmd_margin_y[] = { 0, 18, 36 };
static const unsigned short cmd_panel_w[] = { 618, 586, 554 };
static const unsigned short cmd_panel_h[] = { 592, 556, 520 };
static const unsigned short cmd_panel_right_x[] = { 646, 614, 582 };
static const unsigned short cmd_rows[] = { 14, 13, 12 };
static const unsigned short cmd_data_rows[] = { 13, 12, 11 };
static const unsigned short cmd_status_h[] = { 52, 48, 44 };
static const unsigned short cmd_name_w[] = { 315, 283, 251 };
static const unsigned short cmd_brief_col_w[] = { 298, 282, 266 };
static const unsigned short cmd_mini_w[] = { 344, 344, 308 };
static const unsigned short cmd_player_x[] = { 200, 168, 136 };
static const unsigned short cmd_player_y[] = { 96, 78, 60 };
static const unsigned short cmd_dialog_x[] = { 424, 392, 360 };
static const unsigned short cmd_page_h[] = { 516, 480, 444 };
static const unsigned short cmd_devices_w[] = { 810, 746, 682 };
static const unsigned short cmd_devices_side_x[] = { 838, 774, 710 };
static const unsigned short cmd_driver_x[] = { 353, 321, 289 };
static const unsigned short cmd_fs_x[] = { 512, 464, 416 };
static const unsigned short cmd_device_state_x[] = { 626, 562, 498 };
static const unsigned short cmd_device_pitch_x2[] = { 112, 103, 94 };
static const unsigned short cmd_system_w[] = { 827, 763, 699 };
static const unsigned short cmd_system_side_x[] = { 855, 791, 727 };
static const unsigned short cmd_group_x[] = { 221, 205, 189 };
static const unsigned short cmd_version_x[] = { 413, 381, 349 };
static const unsigned short cmd_state_x[] = { 515, 467, 419 };
static const unsigned short cmd_system_pitch[] = { 37, 34, 31 };
static const unsigned short cmd_log_pitch[] = { 37, 33, 29 };

/* Служебные страницы. Колонки и строки отсчитываются от начала области. */
#define CMD_PAGE_X 16
#define CMD_PAGE_Y 140
#define CMD_DEVICES_SIDE_W 426
#define CMD_DEVICES_ROWS 8
#define CMD_DEVICES_LIST_Y 194
#define CMD_SYSTEM_SIDE_W 409
#define CMD_SYSTEM_ROWS 12
#define CMD_SYSTEM_LIST_Y 196

/* Плеер RGB565. Координаты внутри плоскости, шаг памяти в словах по 32 бита. */
#define CMD_PLAYER_W 880
#define CMD_PLAYER_H 528
#define CMD_PLAYER_STRIDE 440
#define CMD_PLAYER_RADIUS 0
#define CMD_PLAYER_DIVIDER_X 351
#define CMD_PLAYER_COVER_X 48
#define CMD_PLAYER_COVER_Y 24
#define CMD_PLAYER_COVER_W 256
#define CMD_PLAYER_COVER_H 256
#define CMD_PLAYER_TITLE_Y 309
#define CMD_PLAYER_ARTIST_Y 339
#define CMD_PLAYER_FORMAT_Y 365
#define CMD_PLAYER_PROGRESS_X 48
#define CMD_PLAYER_PROGRESS_Y 393
#define CMD_PLAYER_PROGRESS_W 256
#define CMD_PLAYER_TIME_Y 413
#define CMD_PLAYER_CONTROLS_Y 453
#define CMD_PLAYER_PREV_X 102
#define CMD_PLAYER_PAUSE_X 176
#define CMD_PLAYER_NEXT_X 250
#define CMD_PLAYER_VOLUME_X 83
#define CMD_PLAYER_VOLUME_Y 498
#define CMD_PLAYER_VOLUME_W 158
#define CMD_PLAYER_LIST_X 367
#define CMD_PLAYER_LIST_W 485
#define CMD_PLAYER_LIST_ROWS 7
#define CMD_PLAYER_LIST_FIRST_CY 114
#define CMD_PLAYER_LIST_PITCH 62
#define CMD_PLAYER_LIST_FOCUS_H 56
#define CMD_PLAYER_LIST_RADIUS 10
#define CMD_PLAYER_SCROLL_X 864
#define CMD_PLAYER_SCROLL_Y 90
#define CMD_PLAYER_SCROLL_H 420
#define CMD_PLAYER_CLOSE_X 843
#define CMD_PLAYER_CLOSE_Y 38
#define CMD_PLAYER_DIM_ALPHA 143

/* Окна ARGB8888. К габаритам корпуса прибавить поля под мягкую тень. */
#define CMD_DIALOG_W 432
#define CMD_DIALOG_RADIUS 18
#define CMD_DIALOG_PADDING 24
#define CMD_DIALOG_DIM_ALPHA 102
#define CMD_SHADOW_LEFT 16
#define CMD_SHADOW_TOP 12
#define CMD_SHADOW_RIGHT 16
#define CMD_SHADOW_BOTTOM 20
#define CMD_SHADOW_EDGE 24
#define CMD_SHADOW_DY 5
#define CMD_DIALOG_MAX_STRIDE 464
#define CMD_DIALOG_ALLOC_H 584

/* Индексы размеров корпусов. Для обычного центрированного окна
 * x = (ширина экрана - ширина корпуса) / 2, y = (высота экрана - высота корпуса) / 2 - 4.
 * Для PLANE вычесть из них CMD_SHADOW_LEFT и CMD_SHADOW_TOP.
 * Меню строки, подсказку и сообщение сети ставят у источника события. */
#define CMD_DLG_COPY 0
#define CMD_DLG_MOVE 1
#define CMD_DLG_COPY_PROGRESS 2
#define CMD_DLG_MOVE_PROGRESS 3
#define CMD_DLG_DELETE 4
#define CMD_DLG_MKDIR 5
#define CMD_DLG_RENAME 6
#define CMD_DLG_ERROR 7
#define CMD_DLG_CONFLICT 8
#define CMD_DLG_LAUNCH 9
#define CMD_DLG_LAUNCH_ERROR 10
#define CMD_DLG_OPEN_WITH 11
#define CMD_DLG_PROPERTIES 12
#define CMD_DLG_KEYBOARD 13
#define CMD_DLG_COMMANDS 14
#define CMD_DLG_CONTEXT 15
#define CMD_DLG_TOOLTIP 16
#define CMD_DLG_OFFLINE 17
#define CMD_DLG_COUNT 18
static const unsigned short cmd_dialog_width[] = { 432, 432, 432, 432, 432, 432, 432, 432, 432, 432, 432, 432, 432, 432, 432, 296, 432, 376 };
static const unsigned short cmd_dialog_height[] = { 314, 314, 388, 388, 304, 256, 256, 302, 322, 234, 327, 376, 434, 444, 549, 385, 88, 218 };

#endif /* CMD_THEME_H */
