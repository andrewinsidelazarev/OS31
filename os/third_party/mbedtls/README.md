# Mbed TLS 4.1.1

TLS, сертификаты и шифрование. Проект TrustedFirmware, <https://www.trustedfirmware.org/projects/mbed-tls/>, лицензия
Apache-2.0 или GPL-2.0 на выбор — в `LICENSE`.

Взята из ESP-IDF 6.1.1 (`components/mbedtls/mbedtls`, коммит `ce3f3485`): это Mbed TLS с исправлениями Espressif. Файлы не
изменены, лишнее убрано: проверки, программы, сценарии, описания и всё, что службе не нужно, — сторона сервера, DTLS,
запись сертификатов.

Настройки — не здесь, а у службы: `modules/tls/config`. Что собирается — `modules/tls/sources.txt`. Четыре файла службы
включают файл библиотеки целиком и подменяют в нём тяжёлый счёт на микросхему:

| Файл службы | Файл библиотеки | Что считает микросхема |
|---|---|---|
| `curves.c` | `ecp.c` | умножение точки, обратное число |
| `signatures.c` | `ecdsa.c` | обратное число |
| `powers.c` | `rsa.c` | степень при проверке подписи |
| `records.c` | `psa_crypto_aead.c` | AES-GCM |

При замене библиотеки новой версией проверить, что подменённые имена в ней остались: `mbedtls_mpi_gcd_modinv_odd`,
`mbedtls_mpi_exp_mod_unsafe`, `ecp_mul_restartable_internal`. Пропало имя — подмена молча перестанет действовать; это
заметит `tls.HardwareTest.test_everything_goes_to_the_chip`.

Mbed TLS, которая лежит в самой ESP-IDF, остаётся в ядре: ею пользуется библиотека Wi-Fi.
