#pragma once
#include <stddef.h>
#ifdef __cplusplus
extern "C" {
#endif
struct board_heap { char state[1024]; };  /* начало — нули */
void* board_heap_get(struct board_heap* heap, void* memory, size_t bytes);
/* Сколько байтов лежит в пустых блоках: взяты у ядра, а внутри ничего нет. */
size_t board_heap_idle(const struct board_heap* heap);
void board_heap_give(struct board_heap* heap, void* memory);
/* Страницы для кучи: их считает host.cpp по правилам ядра. */
void* board_map(size_t bytes);
int board_unmap(void* memory, size_t bytes);
#ifdef __cplusplus
}
#endif
