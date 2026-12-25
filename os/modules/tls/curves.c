// Эллиптические кривые: ecp.c из Mbed TLS, у которого умножение точки и обратные числа сначала пробует сделать микросхема.
// Для умножения место в библиотеке предусмотрено: своё она тогда называет …_soft, а нашего ждёт под прежним именем.
// Функцию обратных чисел подменяет строка #define: ecp.c зовёт вместо неё curve_inverse.
#include "tf_psa_crypto_common.h"
#include "mbedtls/private/ecp.h"
#include "curves.h"
#include "hardware.hpp"

#define MBEDTLS_ECP_MUL_ALT_SOFT_FALLBACK
int ecp_mul_restartable_internal(mbedtls_ecp_group* grp, mbedtls_ecp_point* R, const mbedtls_mpi* m, const mbedtls_ecp_point* P,
                                 int (*f_rng)(void*, unsigned char*, size_t), void* p_rng, mbedtls_ecp_restart_ctx* rs_ctx);
#define mbedtls_mpi_gcd_modinv_odd curve_inverse
#include "ecp.c"
#undef mbedtls_mpi_gcd_modinv_odd

int ecp_mul_restartable_internal(mbedtls_ecp_group* grp, mbedtls_ecp_point* R, const mbedtls_mpi* m, const mbedtls_ecp_point* P,
                                 int (*f_rng)(void*, unsigned char*, size_t), void* p_rng, mbedtls_ecp_restart_ctx* rs_ctx) {
  if (grp->id == MBEDTLS_ECP_DP_SECP256R1 || grp->id == MBEDTLS_ECP_DP_SECP384R1) {
    const size_t size = grp->pbits / 8;
    unsigned char in[3 * 48], out[2 * 48];
    int ret;
    // Чужая точка не на той кривой выдала бы секрет по частям: микросхема этого не проверяет.
    if ((ret = mbedtls_ecp_check_privkey(grp, m)) || (ret = mbedtls_ecp_check_pubkey(grp, P))) return ret;
    const int done = !mbedtls_mpi_write_binary_le(m, in, size) && !mbedtls_mpi_write_binary_le(&P->X, in + size, size) &&
                     !mbedtls_mpi_write_binary_le(&P->Y, in + 2 * size, size) && !hardware_point(size, f_rng != NULL, in, out);   // без генератора случайных чисел зовут, когда число не секретное
    mbedtls_platform_zeroize(in, sizeof in);
    if (done) {
      ret = mbedtls_mpi_read_binary_le(&R->X, out, size);
      if (!ret) ret = mbedtls_mpi_read_binary_le(&R->Y, out + size, size);
      if (!ret) ret = mbedtls_mpi_lset(&R->Z, 1);
      mbedtls_platform_zeroize(out, sizeof out);
      // Сбой в счёте выдал бы ключ не хуже подсматривания, поэтому итог тоже должен лежать на кривой.
      if (!ret && !mbedtls_ecp_check_pubkey(grp, R)) return 0;
    }
  }
  return ecp_mul_restartable_internal_soft(grp, R, m, P, f_rng, p_rng, rs_ctx);
}

int curve_inverse(mbedtls_mpi* G, mbedtls_mpi* I, const mbedtls_mpi* A, const mbedtls_mpi* N) {
  static const struct { unsigned char size, by_prime, number[48]; } known[] = {   // по каким модулям делит микросхема
    {32, 1, {0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
     0x01, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff}},  // P-256: простое число
    {32, 0, {0x51, 0x25, 0x63, 0xfc, 0xc2, 0xca, 0xb9, 0xf3, 0x84, 0x9e, 0x17, 0xa7, 0xad, 0xfa, 0xe6, 0xbc, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
     0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff}},  // P-256: сколько точек
    {48, 1, {0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
     0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff}},  // P-384: простое число
    {48, 0, {0x73, 0x29, 0xc5, 0xcc, 0x6a, 0x19, 0xec, 0xec, 0x7a, 0xa7, 0xb0, 0x48, 0xb2, 0x0d, 0x1a, 0x58, 0xdf, 0x2d, 0x37, 0xf4, 0x81, 0x4d, 0x63, 0xc7,
     0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff}},  // P-384: сколько точек
  };
  unsigned char modulus[48], number[48];
  const size_t size = mbedtls_mpi_size(N);
  if (!G && (size == 32 || size == 48) && mbedtls_mpi_cmp_int(A, 0) > 0 && mbedtls_mpi_cmp_mpi(A, N) < 0 && !mbedtls_mpi_write_binary_le(N, modulus, size)) {
    for (size_t i = 0; i < sizeof known / sizeof *known; ++i) {
      if (known[i].size != size || memcmp(known[i].number, modulus, size)) continue;
      // Проверить ответ легко: произведение с исходным числом обязано дать 1.
      mbedtls_mpi one, back;
      mbedtls_mpi_init(&one);
      mbedtls_mpi_init(&back);
      const int good = !mbedtls_mpi_write_binary_le(A, number, size) && !hardware_inverse(size, known[i].by_prime, number, number) &&
                       !mbedtls_mpi_read_binary_le(&back, number, size) && !mbedtls_mpi_mul_mpi(&one, &back, A) && !mbedtls_mpi_mod_mpi(&one, &one, N) &&
                       !mbedtls_mpi_cmp_int(&one, 1) && !mbedtls_mpi_copy(I, &back);
      mbedtls_mpi_free(&one);
      mbedtls_mpi_free(&back);
      mbedtls_platform_zeroize(number, sizeof number);
      if (good) return 0;
    }
  }
  return mbedtls_mpi_gcd_modinv_odd(G, I, A, N);
}
