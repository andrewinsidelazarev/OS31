// Шифрование записей: psa_crypto_aead.c из Mbed TLS, а AES-GCM перед ним пробует сделать микросхема.
// Две функции библиотеки здесь получают другие имена, под прежними — наши.
#define mbedtls_psa_aead_encrypt soft_encrypt
#define mbedtls_psa_aead_decrypt soft_decrypt
#include "psa_crypto_aead.c"
#undef mbedtls_psa_aead_encrypt
#undef mbedtls_psa_aead_decrypt
#include "hardware.hpp"

static int suits(const psa_key_attributes_t* attributes, psa_algorithm_t alg, size_t nonce_length) {
  return alg == PSA_ALG_GCM && psa_get_key_type(attributes) == PSA_KEY_TYPE_AES && nonce_length == 12;
}

psa_status_t mbedtls_psa_aead_encrypt(const psa_key_attributes_t* attributes, const uint8_t* key, size_t key_size, psa_algorithm_t alg,
                                      const uint8_t* nonce, size_t nonce_length, const uint8_t* aad, size_t aad_length,
                                      const uint8_t* plain, size_t plain_length, uint8_t* cipher, size_t cipher_size, size_t* cipher_length) {
  int genuine;
  if (suits(attributes, alg, nonce_length) && cipher_size >= plain_length + 16 &&
      !hardware_record(1, key, key_size, nonce, aad, aad_length, plain, plain_length, cipher, cipher_size, &genuine)) {
    *cipher_length = plain_length + 16;
    return PSA_SUCCESS;
  }
  return soft_encrypt(attributes, key, key_size, alg, nonce, nonce_length, aad, aad_length, plain, plain_length, cipher, cipher_size, cipher_length);
}

psa_status_t mbedtls_psa_aead_decrypt(const psa_key_attributes_t* attributes, const uint8_t* key, size_t key_size, psa_algorithm_t alg,
                                      const uint8_t* nonce, size_t nonce_length, const uint8_t* aad, size_t aad_length,
                                      const uint8_t* cipher, size_t cipher_length, uint8_t* plain, size_t plain_size, size_t* plain_length) {
  int genuine;
  if (suits(attributes, alg, nonce_length) && cipher_length > 16 && plain_size >= cipher_length - 16 &&
      !hardware_record(0, key, key_size, nonce, aad, aad_length, cipher, cipher_length, plain, plain_size, &genuine)) {
    if (!genuine) return PSA_ERROR_INVALID_SIGNATURE;
    *plain_length = cipher_length - 16;
    return PSA_SUCCESS;
  }
  return soft_decrypt(attributes, key, key_size, alg, nonce, nonce_length, aad, aad_length, cipher, cipher_length, plain, plain_size, plain_length);
}
