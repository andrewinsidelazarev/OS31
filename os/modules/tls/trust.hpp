// Каким сертификатам верит ОС: встроенный список центров и то, что изменил в нём пользователь.
#pragma once
#include <cstddef>
#include <cstdint>
#include "mbedtls/ssl.h"
#include "tls.h"

constexpr uint32_t certificate_limit = 16 * 1024;     // один сертификат, байтов DER

void trust_begin(int files);                          // где лежит то, что изменил пользователь
int trust_ready();                                    // оно прочитано? Нет — прочитать. Ошибка — верить пока никому нельзя
void trust_attach(mbedtls_ssl_config* config);        // Mbed TLS будет искать центры здесь
bool trust_has_host(const char* host);                // для этого сервера пользователь добавил сертификат
// Сертификат сервера host проверен, изъяны — в flags. Верить ли? 0 — да, иначе причина TLS_E_...
uint32_t trust_judge(const char* host, const mbedtls_x509_crt& certificate, uint32_t flags, bool time_known);

// Операции службы. Возвращают OS_OK или OS_E_...
int trust_list(uint32_t index, tls_certificate& out);
int trust_look(uint8_t* text, uint32_t size, tls_certificate& out);  // в text после size должно быть место на нуль
int trust_add(const char* host, uint8_t* text, uint32_t size, tls_certificate& out);
int trust_restore(const uint8_t* print);  // nullptr — все отключённые
int trust_remove(const char* host, const uint8_t print[32]);
