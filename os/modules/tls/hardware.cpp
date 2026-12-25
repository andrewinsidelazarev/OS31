#include "hardware.hpp"
#include <cstring>
#include "crypto.h"
#include "os.h"

static int crypto = -1;

bool hardware_begin() { return (crypto = os_open("crypto")) >= 0; }

static int ask(uint32_t code, uint32_t a, uint32_t b, const uint8_t* in, size_t in_size, uint8_t* out, size_t out_size) {
  if (crypto < 0) return -1;
  os_call c = {};
  c.code = code;
  c.arg[0] = a; c.arg[1] = b;
  c.in = in; c.in_size = in_size;
  c.out = out; c.out_size = out_size;
  c.timeout_ms = OS_FOREVER;
  return os_do_call(crypto, &c) == OS_OK ? 0 : -1;
}
int hardware_point(size_t size, int secret, const uint8_t* in, uint8_t* out) {
  return ask(CRYPTO_POINT, size, secret ? CRYPTO_SECRET : CRYPTO_NOT_SECRET, in, 3 * size, out, 2 * size);
}
int hardware_inverse(size_t size, int by_prime, const uint8_t* in, uint8_t* out) {
  return ask(CRYPTO_INVERSE, size, by_prime ? CRYPTO_BY_PRIME : CRYPTO_BY_ORDER, in, size, out, size);
}
int hardware_power(size_t size, uint32_t exponent, const uint8_t* in, uint8_t* out) { return ask(CRYPTO_POWER, size, exponent, in, 2 * size, out, size); }

int hardware_record(int seal, const uint8_t* key, size_t key_size, const uint8_t* nonce, const uint8_t* aad, size_t aad_size,
                    const uint8_t* in, size_t in_size, uint8_t* out, size_t out_size, int* genuine) {
  static uint8_t order[sizeof(crypto_record) + CRYPTO_AAD_LIMIT + CRYPTO_DATA_LIMIT + CRYPTO_TAG];   // служба работает в одном потоке
  const size_t data = seal ? in_size : in_size - CRYPTO_TAG;
  if (crypto < 0 || (key_size != 16 && key_size != 32) || aad_size > CRYPTO_AAD_LIMIT || (!seal && in_size <= CRYPTO_TAG) || !data || data > CRYPTO_DATA_LIMIT) return -1;
  crypto_record r = {};
  memcpy(r.key, key, key_size);
  memcpy(r.nonce, nonce, sizeof r.nonce);
  r.key_size = key_size;
  r.aad_size = aad_size;
  memcpy(order, &r, sizeof r);
  if (aad_size) memcpy(order + sizeof r, aad, aad_size);
  memcpy(order + sizeof r + aad_size, in, in_size);
  os_call c = {};
  c.code = seal ? CRYPTO_SEAL : CRYPTO_OPEN;
  c.in = order; c.in_size = sizeof r + aad_size + in_size;
  c.out = out; c.out_size = out_size;
  c.timeout_ms = OS_FOREVER;
  const int status = os_do_call(crypto, &c);
  *genuine = c.ret[0] == 1;
  return status == OS_OK ? 0 : -1;
}
