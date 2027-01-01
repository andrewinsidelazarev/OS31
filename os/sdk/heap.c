/*
 * Память модуля: malloc, free, calloc, realloc.
 *
 * Крупный кусок (больше 2 КБ) — целые страницы у ядра; free сразу отдаёт их назад, а realloc, если кусок стал меньше, — лишние.
 *
 * Мелкие лежат в блоках. Блок — одна страница, и все куски в ней одного размера из таблицы sizes. Блок помнит, сколько его кусков
 * занято. Освободили последний — блок пуст: его страница годится под куски любого размера, и её можно вернуть ядру. Без этого служба,
 * которую один раз завалили работой, держала бы захваченную память до перезапуска, и другим программам её не хватало бы.
 *
 * Возвращать каждую пустую страницу сразу было бы медленно: пока идут данные, блоки то пустеют, то наполняются. Поэтому модуль
 * оставляет себе до 256 КБ пустых страниц, а остальное отдаёт. Если ядро в памяти отказало, отдаёт и их: они могли понадобиться под
 * крупный кусок.
 *
 * Но модулей в ОС полсотни, и у каждого, кто хоть раз поработал, оставалось бы по 256 КБ — на целую программу. Поэтому модуль смотрит,
 * нужны ли ему эти страницы: сколько из них простояло пустыми всё время, пока он отдал lap кусков, столько ему и не нужно. Их он тоже
 * возвращает, оставив 32 КБ.
 *
 * Перед куском ничего не записано: на заголовки в 16 байтов у программы с тысячами мелких кусков уходили бы сотни килобайтов. Чей это
 * кусок, видно по адресу. Мелкий никогда не стоит на границе страницы — там запись о блоке, и по ней известен размер. А крупный стоит
 * на границе всегда; сколько в нём страниц, помнит список big. Любой кусок выровнен на 16.
 */
#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include <os.h>  /* в угловых скобках: проверка на ПК (tests/sdk) подставляет свой */

enum { page = 4096, small_limit = 2032, kept_empty = 256 * 1024, kept_least = 32 * 1024, lap = 256 };

/* Размеры мелких кусков. От 1/12 до 1/4 между соседними, и в странице от каждого остаётся немного лишнего. */
static const uint16_t sizes[] = {16, 32, 48, 64, 80, 96, 112, 128, 144, 160, 192, 224, 256, 288, 336, 400, 448, 496, 576, 672, 816, 1008, 1360, 2032};
enum { kinds = sizeof sizes / sizeof *sizes };

struct block {
  struct block *next, *before;  /* соседи в списке блоков, где есть и занятые, и свободные куски; полный блок ни в каком списке не стоит */
  uint16_t free;                /* место первого освобождённого куска от начала страницы, 0 — таких нет; в самом куске — место следующего */
  uint16_t fresh;               /* отсюда и до конца блока куски ещё ни разу не выдавались */
  uint16_t used, kind;
};
static struct block* lists[kinds];  /* начатые блоки каждого размера */
static struct block* empty;          /* пустые страницы */
static size_t empty_bytes, block_count;
static size_t least_empty;           /* меньше этого пустых страниц не было с начала круга */
static uint32_t given;               /* сколько кусков отдано за этот круг */
static os_mutex heap_lock;

/* Крупные куски: адрес и размер. Список — таблица, где место записи считается из адреса; занято место — запись в следующем. */
struct piece { char* at; size_t bytes; };
static struct piece first_big[32], *big = first_big;
static uint32_t big_room = sizeof first_big / sizeof *first_big, big_count;

static struct block* block_of(void* memory) { return (struct block*)((size_t)memory & ~(size_t)(page - 1)); }
static int is_big(void* memory) { return !((size_t)memory & (page - 1)); }
static uint32_t block_begin(void) { return (sizeof(struct block) + 15) & ~15u; }
static uint32_t capacity(int kind) { return (page - block_begin()) / sizes[kind]; }
static int kind_of(size_t bytes) {  /* под замком: таблицу заполняет первый, кто спросил */
  static uint8_t table[small_limit / 16 + 1];  /* номер размера по числу кусочков в 16 байтов; считается один раз */
  if (!table[small_limit / 16])
    for (int i = small_limit / 16, kind = kinds - 1; i >= 0; --i) {
      while (kind && sizes[kind - 1] >= i * 16) --kind;
      table[i] = (uint8_t)kind;
    }
  return table[(bytes + 15) / 16];
}

static void put_in(struct block* b) {
  b->before = NULL;
  b->next = lists[b->kind];
  if (b->next) b->next->before = b;
  lists[b->kind] = b;
}
static void take_out(struct block* b) {
  if (b->before) b->before->next = b->next; else lists[b->kind] = b->next;
  if (b->next) b->next->before = b->before;
}

/* Вернуть ядру страницы, снятые со списка. */
static void give(struct block* gone) {
  while (gone) {
    struct block* const b = gone;
    gone = b->next;
    os_unmap(b, page);
  }
}
/* Отдать ядру все пустые страницы. */
static void give_empty(void) {
  os_lock(&heap_lock);
  struct block* gone = empty;
  empty = NULL;
  empty_bytes = least_empty = 0;
  os_unlock(&heap_lock);
  give(gone);
}
/* Ядро, у которого страниц нет, просит их у других программ и ждёт. Пока есть своё лишнее, сперва отдаём его, и только потом ждём. */
static void* map(size_t bytes) {
  void* memory = empty ? os_map_now(bytes) : NULL;
  if (memory) return memory;
  give_empty();
  return os_map(bytes);
}

/* ---- Список крупных кусков. Замок уже взят ---- */

static uint32_t big_place(const char* at) { return (uint32_t)(((size_t)at >> 12) * 2654435769u >> 7) & (big_room - 1); }
static struct piece* big_find(const char* at) {
  uint32_t i = big_place(at);
  while (big[i].at != at) {
    if (!big[i].at) abort();  /* такого куска нет: отдают второй раз или не то, что брали */
    i = (i + 1) & (big_room - 1);
  }
  return &big[i];
}
static void big_put(char* at, size_t bytes) {
  uint32_t i = big_place(at);
  while (big[i].at) i = (i + 1) & (big_room - 1);
  big[i] = (struct piece){at, bytes};
}
/* Переложить список в другое место. */
static void big_move(struct piece* to, uint32_t room) {
  struct piece* const old = big;
  const uint32_t old_room = big_room;
  big = to;
  big_room = room;
  for (uint32_t i = 0; i < old_room; ++i) if (old[i].at) big_put(old[i].at, old[i].bytes);
  if (old != first_big) os_unmap(old, old_room * sizeof *old); else memset(old, 0, sizeof first_big);
}
static void big_take_out(struct piece* piece) {
  uint32_t hole = (uint32_t)(piece - big);
  /* Записи за дырой могли сдвинуться сюда из-за занятых мест: вернуть их ближе, иначе поиск споткнётся о пустое место. */
  for (uint32_t i = (hole + 1) & (big_room - 1); big[i].at; i = (i + 1) & (big_room - 1)) {
    const uint32_t want = big_place(big[i].at);
    if (((i - want) & (big_room - 1)) >= ((i - hole) & (big_room - 1))) { big[hole] = big[i]; hole = i; }
  }
  big[hole].at = NULL;
  if (--big_count == 8 && big != first_big) big_move(first_big, sizeof first_big / sizeof *first_big);  /* список снова короткий: страницы не нужны */
}
/* Место ещё для одной записи. 0 — памяти нет. */
static int big_ready(void) {
  if (big_count * 4 < big_room * 3) return 1;
  const uint32_t room = big_room < page / sizeof *big ? page / sizeof *big : big_room * 2;
  struct piece* const more = os_map_now(room * sizeof *big);  /* под замком: ждать здесь нельзя */
  if (!more) return 0;
  big_move(more, room);
  return 1;
}

/* Кусок из начатого блока, а нет такого — из пустой страницы. NULL — нет и её. Замок уже взят. */
static void* take_piece(int kind) {
  struct block* b = lists[kind];
  if (!b) {
    b = empty;
    if (!b) return NULL;
    empty = b->next;
    empty_bytes -= page;
    if (empty_bytes < least_empty) least_empty = empty_bytes;
    ++block_count;
    b->free = 0;
    b->fresh = (uint16_t)block_begin();
    b->used = 0;
    b->kind = (uint16_t)kind;
    put_in(b);
  }
  char* const memory = (char*)b + (b->free ? b->free : b->fresh);
  if (b->free) b->free = *(uint16_t*)memory; else b->fresh += sizes[kind];
  if (++b->used == capacity(kind)) take_out(b);
  return memory;
}
/* Ещё пустых страниц. У модуля, который набрал уже много, — сразу четыре: так вызовов ядра вчетверо меньше. */
static void add_pages(void) {
  int count = block_count >= 32 ? 4 : 1;
  os_unlock(&heap_lock);  /* пока ядро ищет страницы, другие потоки не ждут */
  char* pages = count > 1 ? os_map_now((size_t)count * page) : NULL;
  if (!pages) { count = 1; pages = map(page); }
  os_lock(&heap_lock);
  for (; pages && count; --count, pages += page) {
    ((struct block*)pages)->next = empty;
    empty = (struct block*)pages;
    empty_bytes += page;
  }
}

void* malloc(size_t bytes) {
  if (bytes > small_limit) {
    const size_t whole = (bytes + page - 1) & ~(size_t)(page - 1);
    char* const memory = whole < bytes ? NULL : map(whole);
    int kept = 0;
    if (memory) {
      os_lock(&heap_lock);
      kept = big_ready();
      if (kept) { big_put(memory, whole); ++big_count; }
      os_unlock(&heap_lock);
      if (!kept) os_unmap(memory, whole);
    }
    if (!kept) { errno = ENOMEM; return NULL; }
    return memory;
  }
  os_lock(&heap_lock);
  const int kind = kind_of(bytes);
  void* memory = take_piece(kind);
  if (!memory) {
    add_pages();
    memory = take_piece(kind);
  }
  os_unlock(&heap_lock);
  if (!memory) errno = ENOMEM;
  return memory;
}

/* Круг кончился: страницы, которые за него ни разу не понадобились. Замок уже взят. */
static struct block* unneeded(void) {
  struct block* gone = NULL;
  if (++given < lap) return NULL;
  for (; least_empty > kept_least; least_empty -= page, empty_bytes -= page) {
    struct block* const b = empty;
    empty = b->next;
    b->next = gone;
    gone = b;
  }
  given = 0;
  least_empty = empty_bytes;
  return gone;
}

void free(void* memory) {
  if (!memory) return;
  if (is_big(memory)) {
    os_lock(&heap_lock);
    struct piece* const piece = big_find(memory);
    const size_t bytes = piece->bytes;
    big_take_out(piece);
    os_unlock(&heap_lock);
    os_unmap(memory, bytes);
    return;
  }
  struct block* const b = block_of(memory);
  int extra = 0;
  os_lock(&heap_lock);
  *(uint16_t*)memory = b->free;
  b->free = (uint16_t)((char*)memory - (char*)b);
  if (b->used-- == capacity(b->kind)) put_in(b);
  if (!b->used) {
    take_out(b);
    --block_count;
    extra = empty_bytes + page > kept_empty;
    if (!extra) { b->next = empty; empty = b; empty_bytes += page; }
  }
  struct block* gone = unneeded();
  os_unlock(&heap_lock);
  if (extra) os_unmap(b, page);
  give(gone);
}

void* calloc(size_t count, size_t size) {
  if (size && count > (size_t)-1 / size) { errno = ENOMEM; return NULL; }
  void* const memory = malloc(count * size);
  if (memory && !is_big(memory)) memset(memory, 0, count * size);  /* крупный кусок ядро уже дало с нулями */
  return memory;
}

void* realloc(void* memory, size_t bytes) {
  if (!memory) return malloc(bytes);
  const int large = is_big(memory);
  size_t room, extra = 0;
  if (large) {
    const size_t whole = (bytes + page - 1) & ~(size_t)(page - 1);
    os_lock(&heap_lock);
    struct piece* const piece = big_find(memory);
    room = piece->bytes;
    if (bytes > small_limit && whole >= bytes && whole < room) { extra = room - whole; piece->bytes = whole; }
    os_unlock(&heap_lock);
    if (extra) os_unmap((char*)memory + whole, extra);
    if (bytes > small_limit && bytes <= room) return memory;
  } else {
    room = sizes[block_of(memory)->kind];
    if (bytes <= room) return memory;
  }
  void* const moved = malloc(bytes);
  /* Просили меньше, а под новый кусок памяти нет — остаётся старый: отказать в том, что уже отдано, нельзя. */
  if (!moved) return bytes <= room ? memory : NULL;
  memcpy(moved, memory, bytes < room ? bytes : room);
  free(memory);
  return moved;
}
