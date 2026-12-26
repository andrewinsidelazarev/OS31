# lwIP 2.2.0

Стек TCP/IP. Авторы — Adam Dunkels и участники проекта, <https://savannah.nongnu.org/projects/lwip/>, лицензия BSD —
в `COPYING`.

Взят из ESP-IDF 6.1.1 (`components/lwip/lwip`, коммит `c6f2f87`): это lwIP с исправлениями Espressif. Файлы не изменены,
лишнее убрано: нет IPv6, PPP, SLIP, AutoIP, NAPT, `altcp`, папок `api` и `apps`, файлов `core/raw.c`, `core/stats.c`,
`core/sys.c` и `core/ipv4/acd.c`. Четыре заголовка
(`netif/ppp/ppp_opts.h`, `netif/ppp/ppp_impl.h`, `lwip/ip4_napt.h`, `lwip/lwip_napt.h`) остались, потому что их
включают `init.c` и `ip4.c`.

IGMP (`core/ipv4/igmp.c`) сначала тоже был убран, а 26.12.2026 возвращён тем же файлом из того же коммита: без него
плата не получает посылок, адресованных группе, — а именно так Windows ищет компьютеры для раздела «Сеть».

Настройки — не здесь, а у службы сети: `modules/net/lwip/lwipopts.h`. Что из lwIP собирается — `modules/net/sources.txt`.
Стек, который лежит в самой ESP-IDF, в ядро не входит: сеть — служба в своей защищённой памяти.
