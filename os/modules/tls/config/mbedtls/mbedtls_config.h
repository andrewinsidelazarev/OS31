/*
 * Что службе tls нужно от Mbed TLS: клиент TLS 1.2 и 1.3 и проверка сертификатов. Библиотека подключает этот файл сама.
 * Что значит каждая строка, написано в самой библиотеке: include/mbedtls/mbedtls_config.h её выпуска.
 */
#define MBEDTLS_CONFIG_VERSION 0x04000000

#define MBEDTLS_SSL_TLS_C
#define MBEDTLS_SSL_CLI_C
#define MBEDTLS_SSL_PROTO_TLS1_2
#define MBEDTLS_SSL_PROTO_TLS1_3

/* TLS 1.2 — только с временными ключами: записанный разговор не прочесть, даже украв потом ключ сервера. */
#define MBEDTLS_KEY_EXCHANGE_ECDHE_ECDSA_ENABLED
#define MBEDTLS_KEY_EXCHANGE_ECDHE_RSA_ENABLED
#define MBEDTLS_SSL_EXTENDED_MASTER_SECRET

#define MBEDTLS_SSL_TLS1_3_KEY_EXCHANGE_MODE_EPHEMERAL_ENABLED
#define MBEDTLS_SSL_TLS1_3_KEY_EXCHANGE_MODE_PSK_EPHEMERAL_ENABLED  /* продолжение прежнего разговора */
#define MBEDTLS_SSL_TLS1_3_COMPATIBILITY_MODE                       /* иначе часть сетевых экранов рвёт соединение */

#define MBEDTLS_SSL_SESSION_TICKETS
#define MBEDTLS_SSL_SERVER_NAME_INDICATION
#define MBEDTLS_SSL_KEEP_PEER_CERTIFICATE
#define MBEDTLS_SSL_ALL_ALERT_MESSAGES

#define MBEDTLS_X509_USE_C
#define MBEDTLS_X509_CRT_PARSE_C
#define MBEDTLS_X509_RSASSA_PSS_SUPPORT
#define MBEDTLS_X509_TRUSTED_CERTIFICATE_CALLBACK                   /* подходящие центры ищет служба, а не библиотека: roots.cpp */
