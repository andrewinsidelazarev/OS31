// Обратное число по модулю кривой: то же, что mbedtls_mpi_gcd_modinv_odd, но сначала — микросхемой.
#pragma once
#include "mbedtls/private/bignum.h"
#include "bignum_internal.h"
int curve_inverse(mbedtls_mpi* G, mbedtls_mpi* I, const mbedtls_mpi* A, const mbedtls_mpi* N);
