/*
 * Вызовы ядра для модуля, собранного на ПК: те же имена, что в sdk/os.h, а внутри — ядро-заменитель host.cpp.
 */
#pragma once
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include "os_abi.h"

#ifdef HOST_KERNEL
#define HOST __declspec(dllexport)
#else
#define HOST __declspec(dllimport)
#endif
#ifdef __cplusplus
extern "C" {
#endif

HOST void os_exit(int code);
HOST void os_log(int level, const char* text);
HOST uint64_t os_clock_us(void);
HOST void os_sleep_ms(uint32_t ms);
HOST int os_wait_word(const volatile uint32_t* word, uint32_t expected, uint32_t ms);
HOST int os_wake_word(const volatile uint32_t* word, uint32_t count);
HOST int os_open(const char* name);
HOST int os_close(int handle);
HOST int os_do_call(int handle, struct os_call* call);
HOST int os_serve(const char* name);
HOST int os_port(void);
HOST int os_receive(int port, struct os_request* request, void* buffer, size_t size, uint32_t ms);
HOST int os_fetch(uint32_t token, uint32_t offset, void* to, size_t size);
HOST int os_store(uint32_t token, uint32_t offset, const void* from, size_t size);
HOST int os_reply(uint32_t token, int status, const uint32_t ret[4], const void* data, size_t size);
HOST int os_post(int handle, uint32_t code, const uint32_t arg[4]);
HOST int os_right(uint32_t token, const char* name);
HOST int os_random(void* to, size_t size);
HOST int os_module(uint32_t index, struct os_module_info* info);
HOST int os_memory(struct os_memory_info* info);
HOST int os_place(uint32_t token, char* to, size_t size);

typedef struct { volatile uint32_t state; } os_mutex;
HOST void os_lock(os_mutex* mutex);
HOST void os_unlock(os_mutex* mutex);
typedef struct { volatile uint32_t alive; } os_thread;
HOST int os_thread_start(os_thread* thread, void (*function)(void*), void* argument, size_t stack, int priority);
HOST int os_join(os_thread* thread, uint32_t ms);
HOST void os_print(int level, const char* format, ...);

/* Память модуля считается: так видно, что он её возвращает. */
HOST void* host_malloc(size_t size);
HOST void* host_calloc(size_t count, size_t size);
HOST void host_free(void* memory);
HOST char* host_strdup(const char* text);
HOST void* host_realloc(void* memory, size_t size);

/* Библиотека Rust зовёт ядро одной дверью, как на плате командой ecall: номер OS_SYS_... и пять чисел (sdk/rust/src/system.rs). */
HOST int host_system(uint32_t number, const size_t a[5], uint32_t* high);

#ifdef __cplusplus
}
#endif
