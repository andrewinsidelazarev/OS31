/*
 * Вызовы ядра для служб и программ на C и C++.
 *
 * Каждая функция — одна команда ecall (см. os_abi.h). Результат: 0 или больше — получилось, меньше
 * нуля — ошибка OS_E_...
 */
#pragma once
#include <stddef.h>
#include <string.h>
#include "os_abi.h"

#ifdef __cplusplus
extern "C" {
#endif

static inline long os_system(long number, long a0, long a1, long a2, long a3, long a4) {
  register long r0 __asm__("a0") = a0;
  register long r1 __asm__("a1") = a1;
  register long r2 __asm__("a2") = a2;
  register long r3 __asm__("a3") = a3;
  register long r4 __asm__("a4") = a4;
  register long r7 __asm__("a7") = number;
  __asm__ volatile("ecall" : "+r"(r0), "+r"(r1) : "r"(r2), "r"(r3), "r"(r4), "r"(r7)
                   : "memory", "ft0", "ft1", "ft2", "ft3", "ft4", "ft5", "ft6", "ft7", "ft8", "ft9", "ft10", "ft11",
                     "fa0", "fa1", "fa2", "fa3", "fa4", "fa5", "fa6", "fa7");
  return r0;
}

static inline void os_exit(int code) { for (;;) os_system(OS_SYS_EXIT, code, 0, 0, 0, 0); }
static inline void os_log(int level, const char* text) { os_system(OS_SYS_LOG, level, (long)text, (long)strlen(text), 0, 0); }
static inline uint64_t os_clock_us(void) {
  register long r0 __asm__("a0");
  register long r1 __asm__("a1");
  register long r7 __asm__("a7") = OS_SYS_CLOCK;
  __asm__ volatile("ecall" : "=r"(r0), "=r"(r1) : "r"(r7) : "memory", "ft0", "ft1", "ft2", "ft3", "ft4", "ft5", "ft6", "ft7", "ft8", "ft9",
                   "ft10", "ft11", "fa0", "fa1", "fa2", "fa3", "fa4", "fa5", "fa6", "fa7");
  return (uint64_t)(uint32_t)r1 << 32 | (uint32_t)r0;
}
static inline void os_sleep_ms(uint32_t ms) { os_system(OS_SYS_SLEEP, ms, 0, 0, 0, 0); }
static inline void* os_map_how(size_t bytes, uint32_t how) {
  const long address = os_system(OS_SYS_MAP, (long)bytes, how, 0, 0, 0);
  return OS_IS_ERROR(address) ? NULL : (void*)address;
}
static inline void* os_map(size_t bytes) { return os_map_how(bytes, 0); }
static inline void* os_map_now(size_t bytes) { return os_map_how(bytes, OS_MAP_NOW); }  /* не ждать, пока отдадут другие программы */
static inline int os_unmap(void* address, size_t bytes) { return os_system(OS_SYS_UNMAP, (long)address, (long)bytes, 0, 0, 0); }

static inline int os_wait_word(const volatile uint32_t* word, uint32_t expected, uint32_t ms) { return os_system(OS_SYS_WAIT_WORD, (long)word, expected, ms, 0, 0); }
static inline int os_wake_word(const volatile uint32_t* word, uint32_t count) { return os_system(OS_SYS_WAKE_WORD, (long)word, count, 0, 0, 0); }

static inline int os_open(const char* name) { return os_system(OS_SYS_OPEN, (long)name, (long)strlen(name), 0, 0, 0); }
static inline int os_close(int handle) { return os_system(OS_SYS_CLOSE, handle, 0, 0, 0, 0); }
static inline int os_do_call(int handle, struct os_call* call) { return os_system(OS_SYS_CALL, handle, (long)call, 0, 0, 0); }

static inline int os_serve(const char* name) { return os_system(OS_SYS_SERVE, (long)name, (long)strlen(name), 0, 0, 0); }
static inline int os_port(void) { return os_system(OS_SYS_PORT, 0, 0, 0, 0, 0); }
static inline int os_receive(int port, struct os_request* request, void* buffer, size_t size, uint32_t ms) {
  return os_system(OS_SYS_RECEIVE, port, (long)request, (long)buffer, (long)size, ms);
}
static inline int os_fetch(uint32_t token, uint32_t offset, void* to, size_t size) { return os_system(OS_SYS_FETCH, token, offset, (long)to, (long)size, 0); }
static inline int os_store(uint32_t token, uint32_t offset, const void* from, size_t size) { return os_system(OS_SYS_STORE, token, offset, (long)from, (long)size, 0); }
static inline int os_reply(uint32_t token, int status, const uint32_t ret[4], const void* data, size_t size) {
  return os_system(OS_SYS_REPLY, token, status, (long)ret, (long)data, (long)size);
}
static inline int os_post(int handle, uint32_t code, const uint32_t arg[4]) { return os_system(OS_SYS_POST, handle, code, (long)arg, 0, 0); }
static inline int os_right(uint32_t token, const char* name) { return os_system(OS_SYS_RIGHT, token, (long)name, (long)strlen(name), 0, 0); }

/* Запустить программу, чей файл уже в памяти. launch — см. os_abi.h; size в нём ставится здесь. */
static inline int os_spawn_with(const void* image, size_t size, const void* arguments, size_t arguments_size, struct os_launch* launch) {
  launch->size = sizeof *launch;
  return os_system(OS_SYS_SPAWN, (long)image, (long)size, (long)arguments, (long)arguments_size, (long)launch);
}
/* rights — какие права из описания программы ей разрешить, через пробел; NULL — никаких. */
static inline int os_spawn(const void* image, size_t size, const void* arguments, size_t arguments_size, const char* rights) {
  struct os_launch launch = {0};
  launch.rights = rights;
  launch.rights_size = rights ? (uint32_t)strlen(rights) : 0;
  return os_spawn_with(image, size, arguments, arguments_size, &launch);
}
static inline int os_wait(int process, struct os_exit* exit, uint32_t ms) { return os_system(OS_SYS_WAIT, process, (long)exit, ms, 0, 0); }
static inline int os_kill(int process) { return os_system(OS_SYS_KILL, process, 0, 0, 0, 0); }
static inline int os_arguments(void* buffer, size_t size) { return os_system(OS_SYS_ARGUMENTS, (long)buffer, (long)size, 0, 0, 0); }
static inline int os_module(uint32_t index, struct os_module_info* info) { return os_system(OS_SYS_MODULE, index, (long)info, 0, 0, 0); }
static inline int os_random(void* to, size_t size) { return os_system(OS_SYS_RANDOM, (long)to, (long)size, 0, 0, 0); }
static inline int os_memory(struct os_memory_info* info) { return os_system(OS_SYS_MEMORY, (long)info, 0, 0, 0, 0); }
static inline int os_lend(int port, uint32_t code) { return os_system(OS_SYS_LEND, port, code, 0, 0, 0); }
static inline int os_place(uint32_t token, char* to, size_t size) { return os_system(OS_SYS_PLACE, token, (long)to, (long)size, 0, 0); }
static inline int os_program(uint32_t after, struct os_program_info* info, char* place, size_t size) { return os_system(OS_SYS_PROGRAM, after, (long)info, (long)place, (long)size, 0); }
static inline int os_take(uint32_t process) { return os_system(OS_SYS_TAKE, process, 0, 0, 0, 0); }

/* ---- Из библиотеки (runtime.c) ---- */

/* Замок между потоками одного процесса. Начальное значение — ноль. */
typedef struct { volatile uint32_t state; } os_mutex;
void os_lock(os_mutex* mutex);
void os_unlock(os_mutex* mutex);

/* Поток. alive не ноль, пока поток работает; дождаться конца — os_join(). */
typedef struct { volatile uint32_t alive; } os_thread;
int os_thread_start(os_thread* thread, void (*function)(void*), void* argument, size_t stack, int priority);
int os_join(os_thread* thread, uint32_t ms);

/* Строка в журнал, как printf. */
void os_print(int level, const char* format, ...) __attribute__((format(printf, 2, 3)));

#ifdef __cplusplus
}
#endif
