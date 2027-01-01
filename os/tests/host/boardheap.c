/*
 * Куча платы внутри модели: тот же sdk/heap.c, что и у программ на плате, строка в строку.
 *
 * Память модулю на ПК по-прежнему даёт Windows. А здесь тот же запрос повторяет куча ОС, и по ней видно, сколько
 * страниц он занял бы на плате: с шапками кусков, с округлением до страницы и с начатыми блоками. У каждого
 * процесса куча своя: перед запросом её состояние кладут на место, после — забирают. Зовут отсюда по одному.
 */
#define HOST_KERNEL
#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include "os.h"
#include "boardheap.h"
#define os_lock(mutex) ((void)(mutex))  /* второй поток сюда не войдёт */
#define os_unlock(mutex) ((void)(mutex))
#define os_map board_map
#define os_map_now board_map
#define os_unmap board_unmap
#define malloc board_malloc
#define free board_free
#define calloc board_calloc
#define realloc board_realloc
#include "../../sdk/heap.c"

/* Всё, что куча помнит. Список крупных кусков в начале — таблица first_big: лежит она всегда на одном месте, поэтому указатель на неё верен
 * и после перекладывания. У новой кучи состояние — нули, и ей нужны начальные значения. */
#define EACH(do_it) do_it(empty_bytes) do_it(lists) do_it(empty) do_it(block_count) do_it(least_empty) do_it(given) do_it(first_big) do_it(big) do_it(big_room) do_it(big_count)
#define SIZE(what) + sizeof what
_Static_assert(0 EACH(SIZE) <= sizeof(struct board_heap), "состояние кучи не помещается");
static void put(const struct board_heap* heap) {
  const char* at = heap->state;
#define PUT(what) memcpy(&what, at, sizeof what); at += sizeof what;
  EACH(PUT)
  if (!big) { big = first_big; big_room = sizeof first_big / sizeof *first_big; }
}
static void take(struct board_heap* heap) {
  char* at = heap->state;
#define TAKE(what) memcpy(at, &what, sizeof what); at += sizeof what;
  EACH(TAKE)
}

/* memory == NULL — новый кусок, иначе прежний меняет размер. */
void* board_heap_get(struct board_heap* heap, void* memory, size_t bytes) {
  put(heap);
  void* const got = board_realloc(memory, bytes);
  take(heap);
  return got;
}
void board_heap_give(struct board_heap* heap, void* memory) {
  put(heap);
  board_free(memory);
  take(heap);
}
size_t board_heap_idle(const struct board_heap* heap) {
  size_t idle;
  memcpy(&idle, heap->state, sizeof idle);  /* empty_bytes лежит первым */
  return idle;
}
