/* Компилятор и процессор для lwIP: GCC на плате, MSVC — в проверках на ПК. */
#pragma once
#include <stdint.h>
#include <stdlib.h>
#ifdef __cplusplus
extern "C" {
#endif

uint32_t net_random(void);
void net_assert(const char* what, const char* file, int line);

#define LWIP_RAND() net_random()
#define LWIP_PLATFORM_ASSERT(what) net_assert(what, __FILE__, __LINE__)
#define LWIP_PLATFORM_DIAG(x)

#ifdef _MSC_VER
#pragma warning(disable : 4103)     /* bpstruct.h меняет выравнивание, epstruct.h возвращает: так и задумано */
#define BYTE_ORDER LITTLE_ENDIAN
#define PACK_STRUCT_USE_INCLUDES
#define LWIP_NO_UNISTD_H 1
typedef long long ssize_t;
#define SSIZE_MAX INT64_MAX
#define LWIP_PROVIDE_ERRNO 0
#endif

#ifdef __cplusplus
}
#endif
