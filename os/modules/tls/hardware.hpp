// Блоки шифрования микросхемы через драйвер crypto. Нет драйвера или он отказал — считает сама Mbed TLS.
#pragma once
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
bool hardware_begin();   // true — блоки есть
extern "C" {
#endif
// Все функции: 0 — сделано, иначе считать программой. Что в in и out — описано в crypto.h. record: genuine — верна ли подпись.
int hardware_point(size_t size, int secret, const uint8_t* in, uint8_t* out);
int hardware_inverse(size_t size, int by_prime, const uint8_t* in, uint8_t* out);
int hardware_power(size_t size, uint32_t exponent, const uint8_t* in, uint8_t* out);
int hardware_record(int seal, const uint8_t* key, size_t key_size, const uint8_t* nonce, const uint8_t* aad, size_t aad_size,
                    const uint8_t* in, size_t in_size, uint8_t* out, size_t out_size, int* genuine);
#ifdef __cplusplus
}
#endif
