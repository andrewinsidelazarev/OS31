// Mbed TLS из ESP-IDF ждёт этот файл от того, кто её собирает: здесь подключают ускоритель чипа.
#pragma once
#define MBEDTLS_DECLARE_PRIVATE_IDENTIFIERS
#include "mbedtls/private/bignum.h"
