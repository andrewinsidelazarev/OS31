// Подписи на эллиптических кривых (ECDSA): ecdsa.c из Mbed TLS, а обратные числа ему сначала считает микросхема.
#include "tf_psa_crypto_common.h"
#include "curves.h"
#define mbedtls_mpi_gcd_modinv_odd curve_inverse
#include "ecdsa.c"
