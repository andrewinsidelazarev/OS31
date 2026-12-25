/* Подключается к каждому исходнику модуля первым (/FI): память — через счётчик, атомарные функции GCC — через Windows. */
#pragma once
#include <stdlib.h>
#include <string.h>
#ifdef __cplusplus
#include <cstdlib>
#include <cstring>
#endif
#include "os.h"
#define __attribute__(what)
#define malloc host_malloc
#define calloc host_calloc
#define realloc host_realloc
#define free host_free
#undef strdup
#define strdup host_strdup
#ifdef __cplusplus
#include <atomic>
#define __ATOMIC_SEQ_CST 0
inline uint32_t __atomic_fetch_add(uint32_t* at, uint32_t add, int) { return std::atomic_ref<uint32_t>(*at).fetch_add(add); }
inline uint32_t __atomic_load_n(uint32_t* at, int) { return std::atomic_ref<uint32_t>(*at).load(); }
#endif
