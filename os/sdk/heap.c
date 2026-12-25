/*
 * Память модуля: malloc, free, calloc, realloc.
 *
 * Крупный кусок (больше 2 КБ) — целые страницы у ядра; free сразу отдаёт их назад.
 *
 * Мелкие лежат в блоках. В одном блоке все куски одного размера: 16, 32, 64, … 2048 байтов. Блок помнит, сколько его кусков занято.
 * Освободили последний — блок пуст, и его можно вернуть ядру. Без этого служба, которую один раз завалили работой, держала бы
 * захваченную память до перезапуска, и другим программам её не хватало бы.
 *
 * Возвращать каждый пустой блок сразу было бы медленно: пока идут данные, блоки то пустеют, то наполняются. Поэтому модуль оставляет
 * себе до 256 КБ пустых блоков, а остальное отдаёт. Если ядро в памяти отказало, отдаёт и их: место могло понадобиться под другой размер.
 *
 * Перед каждым куском 16 байтов: его размер и блок, из которого он взят. Поэтому любой кусок выровнен на 16.
 */
#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include <os.h>  /* в угловых скобках: проверка на ПК (tests/sdk) подставляет свой */

enum { small_limit = 2048, header = 16, kinds = 8, kept_empty = 256 * 1024 };

struct block {
  struct block *next, *before;  /* соседи в списке блоков, где есть свободный кусок; полный блок ни в каком списке не стоит */
  void* free;                   /* освобождённые куски; в начале каждого — адрес следующего */
  char* fresh;                  /* отсюда и до конца блока куски ещё ни разу не выдавались */
  uint32_t used, kind;
};
struct piece { uint32_t size; struct block* block; };  /* у крупного куска block пуст */
static struct { struct block *first, *last; } lists[kinds];  /* сначала начатые блоки, в конце пустые: так пустые остаются пустыми */
static size_t empty_bytes;
static os_mutex heap_lock;

static struct piece* piece_of(void* memory) { return (struct piece*)((char*)memory - header); }
static int kind_of(size_t bytes) { int n = 0; while ((size_t)16 << n < bytes) ++n; return n; }
static size_t block_size(int kind) { return kind < 5 ? 4096 : kind < 7 ? 16384 : 32768; }
static size_t block_begin(void) { return (sizeof(struct block) + 15) & ~(size_t)15; }
static uint32_t capacity(int kind) { return (uint32_t)((block_size(kind) - block_begin()) / (header + ((size_t)16 << kind))); }

static void put_first(struct block* b) {
  b->before = NULL;
  b->next = lists[b->kind].first;
  if (b->next) b->next->before = b; else lists[b->kind].last = b;
  lists[b->kind].first = b;
}
static void put_last(struct block* b) {
  b->next = NULL;
  b->before = lists[b->kind].last;
  if (b->before) b->before->next = b; else lists[b->kind].first = b;
  lists[b->kind].last = b;
}
static void take_out(struct block* b) {
  if (b->before) b->before->next = b->next; else lists[b->kind].first = b->next;
  if (b->next) b->next->before = b->before; else lists[b->kind].last = b->before;
}

/* Отдать ядру все пустые блоки. Ответ: было ли что отдавать. */
static int give_empty(void) {
  struct block* gone = NULL;
  os_lock(&heap_lock);
  for (int kind = 0; kind < kinds; ++kind) {
    while (lists[kind].last && !lists[kind].last->used) {
      struct block* const b = lists[kind].last;
      take_out(b);
      b->next = gone;
      gone = b;
    }
  }
  empty_bytes = 0;
  os_unlock(&heap_lock);
  const int any = gone != NULL;
  while (gone) {
    struct block* const b = gone;
    gone = b->next;
    os_unmap(b, block_size(b->kind));
  }
  return any;
}
static void* map(size_t bytes) {
  void* memory = os_map(bytes);
  if (!memory && give_empty()) memory = os_map(bytes);
  return memory;
}

/* Кусок из начатого или пустого блока; NULL — таких блоков нет. Замок уже взят. */
static void* take_piece(int kind) {
  struct block* const b = lists[kind].first;
  if (!b) return NULL;
  if (!b->used) empty_bytes -= block_size(kind);
  void* memory = b->free;
  if (memory) {
    b->free = *(void**)memory;
  } else {
    memory = b->fresh + header;
    piece_of(memory)->size = 16u << kind;
    piece_of(memory)->block = b;
    b->fresh += header + ((size_t)16 << kind);
  }
  if (++b->used == capacity(kind)) take_out(b);
  return memory;
}

void* malloc(size_t bytes) {
  if (bytes > small_limit) {
    const size_t whole = (bytes + header + 4095) & ~(size_t)4095;
    char* const memory = whole < bytes ? NULL : map(whole);
    if (!memory) { errno = ENOMEM; return NULL; }
    ((struct piece*)memory)->size = (uint32_t)whole;  /* block и так пуст: ядро даёт страницы с нулями */
    return memory + header;
  }
  const int kind = kind_of(bytes);
  os_lock(&heap_lock);
  void* memory = take_piece(kind);
  if (!memory) {
    os_unlock(&heap_lock);  /* пока ядро ищет страницы, другие потоки не ждут */
    struct block* const b = map(block_size(kind));
    os_lock(&heap_lock);
    if (b) {
      b->fresh = (char*)b + block_begin();
      b->kind = (uint32_t)kind;
      empty_bytes += block_size(kind);
      put_first(b);
    }
    memory = take_piece(kind);
  }
  os_unlock(&heap_lock);
  if (!memory) errno = ENOMEM;
  return memory;
}

void free(void* memory) {
  if (!memory) return;
  struct block* const b = piece_of(memory)->block;
  if (!b) { os_unmap(piece_of(memory), piece_of(memory)->size); return; }
  const size_t size = block_size(b->kind);
  int extra = 0;
  os_lock(&heap_lock);
  *(void**)memory = b->free;
  b->free = memory;
  if (b->used-- == capacity(b->kind)) put_first(b);
  if (!b->used) {
    take_out(b);
    extra = empty_bytes + size > kept_empty;
    if (!extra) { empty_bytes += size; put_last(b); }
  }
  os_unlock(&heap_lock);
  if (extra) os_unmap(b, size);
}

void* calloc(size_t count, size_t size) {
  if (size && count > (size_t)-1 / size) { errno = ENOMEM; return NULL; }
  void* const memory = malloc(count * size);
  if (memory) memset(memory, 0, count * size);
  return memory;
}

void* realloc(void* memory, size_t bytes) {
  if (!memory) return malloc(bytes);
  const int small = piece_of(memory)->block != NULL;
  const size_t room = small ? piece_of(memory)->size : piece_of(memory)->size - header;
  if (bytes <= room && (small || bytes > room / 2)) return memory;
  void* const moved = malloc(bytes);
  if (moved) { memcpy(moved, memory, bytes < room ? bytes : room); free(memory); }
  return moved;
}
