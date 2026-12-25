# Корневые сертификаты

`roots.pem` — 142 центра, которым верит Firefox: данные Mozilla от 11 февраля 2026 года, лицензия MPL 2.0
(<https://www.mozilla.org/MPL/2.0/>). Файл взят без изменений из ESP-IDF 6.1.1 (`components/mbedtls/esp_crt_bundle/cacrt_all.pem`).

При сборке `tools/roots.py` превращает его в таблицу внутри службы `tls`. Обновить список — заменить `roots.pem` свежим
того же вида. Перемены пользователя лежат отдельно, в `/sys/trust.dat`.
