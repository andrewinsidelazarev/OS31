// RSA: rsa.c из Mbed TLS, а проверку подписи — степень по модулю — сначала пробует сделать микросхема.
#include "tf_psa_crypto_common.h"
#include "mbedtls/private/bignum.h"
#include "bignum_internal.h"
#include "crypto.h"
#include "hardware.hpp"

static int chip_power(mbedtls_mpi* X, const mbedtls_mpi* A, const mbedtls_mpi* E, const mbedtls_mpi* N, mbedtls_mpi* RR) {
  static unsigned char in[2 * CRYPTO_POWER_LIMIT], out[CRYPTO_POWER_LIMIT];   // служба работает в одном потоке
  const size_t size = mbedtls_mpi_size(N), bits = mbedtls_mpi_bitlen(E);
  unsigned char e[4];
  if (size && size <= CRYPTO_POWER_LIMIT && size % 4 == 0 && bits > 1 && bits <= 32 && mbedtls_mpi_cmp_mpi(A, N) < 0 &&
      !mbedtls_mpi_write_binary_le(E, e, 4) && !mbedtls_mpi_write_binary_le(A, in, size) && !mbedtls_mpi_write_binary_le(N, in + size, size) &&
      !hardware_power(size, e[0] | e[1] << 8 | e[2] << 16 | (uint32_t) e[3] << 24, in, out)) return mbedtls_mpi_read_binary_le(X, out, size);
  return mbedtls_mpi_exp_mod_unsafe(X, A, E, N, RR);
}
#define mbedtls_mpi_exp_mod_unsafe chip_power
#include "rsa.c"
