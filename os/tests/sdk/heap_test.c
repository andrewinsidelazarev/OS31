/* Несколько потоков берут, меняют и отдают куски случайного размера. У каждого куска свой узор: если два куска наложатся, это видно. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "../../sdk/heap.c"

volatile LONG64 pages_bytes = 0, pages_limit = 0, pages_calls = 0;
__declspec(dllexport) void* heap_take(size_t bytes) { return heap_malloc(bytes); }
__declspec(dllexport) void heap_give(void* memory) { heap_free(memory); }
__declspec(dllexport) void* heap_resize(void* memory, size_t bytes) { return heap_realloc(memory, bytes); }
__declspec(dllexport) size_t heap_empty(void) { return empty_bytes; }

struct work { uint32_t seed, steps; int errors; };
struct hold { unsigned char* memory; uint32_t size, mark; };
static uint32_t dice(uint32_t* seed) { *seed ^= *seed << 13; *seed ^= *seed >> 17; return *seed ^= *seed << 5; }
static void paint(struct hold* h) { for (uint32_t i = 0; i < h->size; ++i) h->memory[i] = (unsigned char)(h->mark + i * 31); }
static int intact(const struct hold* h, uint32_t size) {
  for (uint32_t i = 0; i < size; ++i) if (h->memory[i] != (unsigned char)(h->mark + i * 31)) return 0;
  return 1;
}

static DWORD WINAPI play(void* argument) {
  struct work* const w = argument;
  enum { places = 600 };
  static __declspec(thread) struct hold held[places];
  memset(held, 0, sizeof held);
  uint32_t seed = w->seed;
  for (uint32_t step = 0; step < w->steps; ++step) {
    struct hold* const h = &held[dice(&seed) % places];
    /* то копим, то раздаём: блоки должны и наполняться, и пустеть */
    const int filling = step / 20000 % 2 == 0;
    if (h->memory && (dice(&seed) % 8 == 0)) {
      const uint32_t size = dice(&seed) % 6000, common = size < h->size ? size : h->size;
      unsigned char* const moved = heap_realloc(h->memory, size);
      if (!moved) { if (!intact(h, h->size)) ++w->errors; continue; }
      h->memory = moved;
      if (!intact(h, common)) ++w->errors;
      h->size = size;
      paint(h);
    } else if (h->memory) {
      if (!intact(h, h->size)) ++w->errors;
      heap_free(h->memory);
      h->memory = NULL;
    } else if (filling || dice(&seed) % 4 == 0) {
      const uint32_t shape = dice(&seed);
      h->size = shape % 16 == 0 ? dice(&seed) % 40000 : dice(&seed) % (1u << (shape >> 8) % 12);
      h->memory = shape & 0x100000 ? heap_calloc(1, h->size) : heap_malloc(h->size);
      h->mark = dice(&seed);
      if (!h->memory) continue;
      if ((size_t)h->memory & 15) ++w->errors;
      if (shape & 0x100000) for (uint32_t i = 0; i < h->size; ++i) if (h->memory[i]) { ++w->errors; break; }
      paint(h);
    }
  }
  for (int i = 0; i < places; ++i) {
    if (held[i].memory && !intact(&held[i], held[i].size)) ++w->errors;
    heap_free(held[i].memory);
  }
  return 0;
}

__declspec(dllexport) int heap_play(uint32_t seed, uint32_t steps, int threads) {
  HANDLE run[16];
  struct work work[16];
  int errors = 0;
  for (int i = 0; i < threads; ++i) { work[i].seed = seed + 7919u * i + 1; work[i].steps = steps; work[i].errors = 0; run[i] = CreateThread(NULL, 1 << 20, play, &work[i], 0, NULL); }
  for (int i = 0; i < threads; ++i) { WaitForSingleObject(run[i], INFINITE); CloseHandle(run[i]); errors += work[i].errors; }
  return errors;
}
