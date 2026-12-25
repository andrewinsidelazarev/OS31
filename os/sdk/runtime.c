/*
 * Начало программы и то, без чего не работает обычный C: потоки, замки, свои переменные потока. Память — в heap.c.
 *
 * Ядро передаёт управление на _start: sp — вершина стека, остальные регистры — нули.
 */
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include "os.h"

int main(void);
extern void (*__init_array_start[])(void), (*__init_array_end[])(void);
extern char __tdata_begin[], __tdata_size[], __tls_size[];  /* из program.ld */

__asm__(
    ".section .text.start,\"ax\"\n"
    ".global _start\n"
    "_start:\n"
    ".option push\n"
    ".option norelax\n"
    "  la gp, __global_pointer$\n"
    ".option pop\n"
    "  j os_start\n"
    ".global os_thread_entry\n"
    "os_thread_entry:\n"
    ".option push\n"
    ".option norelax\n"
    "  la gp, __global_pointer$\n"
    ".option pop\n"
    "  j os_thread_begin\n");

/* ---- Переменные потока (thread_local, errno) ----
 * Компилятор обращается к ним через регистр tp. У каждого потока своя копия. */
static void set_tls(char* block) {
  memcpy(block, __tdata_begin, (size_t)__tdata_size);
  memset(block + (size_t)__tdata_size, 0, (size_t)__tls_size - (size_t)__tdata_size);
  __asm__ volatile("mv tp, %0" : : "r"(block));
}

__attribute__((noreturn, used)) void os_start(void) {
  static char block[256] __attribute__((aligned(16)));
  if ((size_t)__tls_size > sizeof block) os_exit(-1);
  set_tls(block);
  for (void (**call)(void) = __init_array_start; call != __init_array_end; ++call) (*call)();
  os_exit(main());
  __builtin_unreachable();
}
void _exit(int code) { os_exit(code); __builtin_unreachable(); }
void exit(int code) { _exit(code); }
void abort(void) { __asm__ volatile("unimp"); __builtin_unreachable(); }  /* ядро запишет в журнал место */

/* ---- Замок ----
 * 0 — свободен, 1 — занят, 2 — занят и кто-то ждёт. Ядро зовём, только если замок занят. */
void os_lock(os_mutex* mutex) {
  uint32_t seen = 0;
  if (__atomic_compare_exchange_n(&mutex->state, &seen, 1, 0, __ATOMIC_ACQUIRE, __ATOMIC_RELAXED)) return;
  while (__atomic_exchange_n(&mutex->state, 2, __ATOMIC_ACQUIRE) != 0) os_wait_word(&mutex->state, 2, OS_FOREVER);
}
void os_unlock(os_mutex* mutex) {
  if (__atomic_exchange_n(&mutex->state, 0, __ATOMIC_RELEASE) == 2) os_wake_word(&mutex->state, 1);
}

/* ---- Потоки ---- */
struct start { void (*function)(void*); void* argument; char* tls; };

__attribute__((noreturn, used)) void os_thread_begin(struct start* start) {
  void (*const function)(void*) = start->function;
  void* const argument = start->argument;
  char tls[(size_t)256] __attribute__((aligned(16)));  /* живёт на стеке потока до его конца */
  set_tls(tls);
  free(start);
  function(argument);
  for (;;) os_system(OS_SYS_THREAD_EXIT, 0, 0, 0, 0, 0);
}
extern char os_thread_entry[];

int os_thread_start(os_thread* thread, void (*function)(void*), void* argument, size_t stack, int priority) {
  struct start* const start = malloc(sizeof *start);
  if (!start) return OS_E_NO_MEMORY;
  start->function = function;
  start->argument = argument;
  thread->alive = 1;
  const int result = os_system(OS_SYS_THREAD, (long)os_thread_entry, (long)start, (long)stack, priority, (long)&thread->alive);
  if (result < 0) { thread->alive = 0; free(start); }
  return result;
}
int os_join(os_thread* thread, uint32_t ms) {
  while (thread->alive) {
    const int result = os_wait_word(&thread->alive, 1, ms);
    if (result == OS_E_TIMEOUT) return result;
  }
  return OS_OK;
}

void os_print(int level, const char* format, ...) {
  char text[192];
  va_list list;
  va_start(list, format);
  vsnprintf(text, sizeof text, format, list);
  va_end(list);
  os_log(level, text);
}
