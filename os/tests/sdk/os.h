/* Ядро ОС для проверки sdk/heap.c на ПК: страницы даёт Windows, а замок — обычный. Возвращённые страницы становятся недоступны,
 * поэтому обращение к памяти после free сразу роняет проверку. */
#pragma once
#include <stdint.h>
#include <windows.h>
#define malloc heap_malloc
#define free heap_free
#define calloc heap_calloc
#define realloc heap_realloc
typedef struct { SRWLOCK lock; } os_mutex;
static void os_lock(os_mutex* m) { AcquireSRWLockExclusive(&m->lock); }
static void os_unlock(os_mutex* m) { ReleaseSRWLockExclusive(&m->lock); }

#undef small  /* windows.h занимает это имя */
__declspec(dllexport) extern volatile LONG64 pages_bytes, pages_limit, pages_calls;  /* сколько роздано, сколько можно, сколько раз просили */
static void* os_map(size_t bytes) {
  InterlockedIncrement64(&pages_calls);
  if (InterlockedAdd64(&pages_bytes, (LONG64)bytes) <= pages_limit) {
    void* const memory = VirtualAlloc(NULL, bytes, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if (memory) return memory;
  }
  InterlockedAdd64(&pages_bytes, -(LONG64)bytes);
  return NULL;
}
static int os_unmap(void* memory, size_t bytes) {
  MEMORY_BASIC_INFORMATION info;
  if (!VirtualQuery(memory, &info, sizeof info) || info.AllocationBase != memory || info.RegionSize != ((bytes + 4095) & ~(size_t)4095)) {
    fprintf(stderr, "os_unmap: возвращают не то, что брали\n");
    fflush(stderr);
    __fastfail(1);
  }
  InterlockedAdd64(&pages_bytes, -(LONG64)bytes);
  return VirtualFree(memory, 0, MEM_RELEASE) ? 0 : -1;
}
