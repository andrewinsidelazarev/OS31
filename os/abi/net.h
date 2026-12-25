/*
 * Интерфейс net, версия 1.2: сеть TCP/IP. Даёт служба net.
 *
 * Устройство — как у сокетов BSD, только каждый вызов — вызов службы. Сокет — номер; он принадлежит той связи со
 * службой, через которую открыт, и закрывается вместе с ней. Перезапустилась служба (OS_E_RESTARTED) — сокетов больше нет.
 *
 * Права: net — открывать соединения и узнавать адреса по именам, net.listen — принимать чужие соединения и занимать
 * названный порт. Сведения о сети (NET_INFO, NET_WATCH сокета 0) видны всем.
 *
 * Сколько ждать, говорит параметр ms: 0 — не ждать, OS_FOREVER — без срока. Вышло время — OS_E_TIMEOUT, сокет цел.
 * timeout_ms самого вызова тогда ставят OS_FOREVER: срок уже назван, и ответит служба.
 *
 * Отказ сети — OS_E_IO, а в ret0 — причина, NET_E_...
 *
 * ПРОКСИ-СЕРВЕР. Если человек его назвал, NET_CONNECT_TO сам идёт через него: программа этого не замечает. Напрямую — свои имена без
 * точек, *.local, адреса своей сети и то, что перечислил человек. NET_CONNECT, UDP и NET_FIND всегда идут напрямую. Настройки:
 *   net.proxy.on       = yes
 *   net.proxy.kind     = http (обычно) | socks — SOCKS версии 5
 *   net.proxy.address  = proxy.example.org:3128 или 192.168.1.5; порт не назван — 3128, а у SOCKS 1080
 *   net.proxy.user, net.proxy.password — если прокси их спрашивает; пароль — секретная настройка
 *   net.proxy.except   = example.org *.lan 10.1.* — к ним напрямую; имя означает и всё, что в нём: www.example.org
 */
#pragma once
#include "os_abi.h"

enum {
  NET_OPEN = 1,       /* arg0: NET_TCP или NET_UDP; ret0 — сокет */
  NET_CLOSE = 2,      /* arg0 — сокет. Отправленное раньше служба ещё передаст сама */
  NET_BIND = 3,       /* arg0 — сокет, arg1 — порт (0 — любой свободный). Свой порт нужен серверам и UDP */
  NET_CONNECT = 4,    /* arg: сокет, ms; in: struct net_address. У UDP — только запомнить собеседника */
  NET_LISTEN = 5,     /* arg: сокет, длина очереди соединений (до 16) */
  NET_ACCEPT = 6,     /* arg: сокет, ms; ret0 — новый сокет; out: struct net_address — кто пришёл */
  NET_SEND = 7,       /* arg: сокет, ms; in: данные; ret0 — сколько взято. Ждёт, пока возьмут всё; вышло время, а часть взята, —
                         OS_OK и ret0 меньше */
  NET_RECEIVE = 8,    /* arg: сокет, ms, признаки NET_PEEK; out: место; ret0 — сколько пришло. Ноль у TCP — собеседник больше ничего не
                         пришлёт. У UDP — одна посылка целиком, лишнее пропадает, ret1 — её полная длина */
  NET_SEND_TO = 9,    /* UDP. arg: сокет; in: struct net_address, за ним данные */
  NET_RECEIVE_FROM = 10, /* UDP. Как NET_RECEIVE, но в out сначала struct net_address */
  NET_FINISH = 11,    /* arg0 — сокет TCP: больше ничего не отправлю. Принимать можно и дальше */
  NET_ADDRESS = 12,   /* arg: сокет, 0 — свой адрес, 1 — собеседника; out: struct net_address */
  NET_SET = 13,       /* arg: сокет, что (NET_KEEP_ALIVE …), значение */
  NET_READY = 14,     /* in: struct net_want подряд (до 64), arg0 — ms. Ждёт, пока хоть один сокет готов к тому, что о нём
                         спросили; out: на каждый — uint32_t, что готово; ret0 — сколько готовых. Это select() */
  NET_WATCH = 15,     /* arg: сокет, что ждать (NET_CAN_...); pass — свой порт. Событие NET_SOCKET приходит, когда готово то, чего
                         ещё не было. Сокет 0 — сама сеть: событие NET_CHANGED */
  NET_FIND = 16,      /* arg0 — ms; in: имя; out: struct net_address, порт 0; ret0 — сколько адресов */
  NET_INFO = 17,      /* arg0 — номер адаптера; out: struct net_info. Нет такого — OS_E_NOT_FOUND */
  NET_CONNECT_TO = 18 /* TCP. arg: сокет, ms, порт; in: имя сервера. Узнать адрес и соединиться — одним вызовом. Как и у NET_CONNECT, при
                         ms = 0 дело идёт само: кончится — сокет готов к отправке или к отказу (NET_READY, NET_WATCH) */
};

enum { NET_TCP = 1, NET_UDP = 2 };
enum { NET_PEEK = 1 };                      /* посмотреть, но не забирать */
enum { NET_CAN_RECEIVE = 1 /* есть данные, конец или отказ; у слушающего — новое соединение */, NET_CAN_SEND = 2, NET_FAILED = 4 };
enum { NET_KEEP_ALIVE = 1 /* секунды тишины до проверки связи; 0 — не проверять */, NET_NO_DELAY = 2 /* 1 — короткое отправлять сразу */ };
enum { NET_SOCKET = 1 /* arg: сокет, что готово */, NET_CHANGED = 2 /* arg0 — NET_ONLINE или 0 */ };
enum {
  NET_E_REFUSED = 1,      /* собеседник не принимает соединений на этом порту */
  NET_E_RESET = 2,        /* собеседник оборвал соединение */
  NET_E_LOST = 3,         /* собеседник перестал отвечать, или у нас сменился адрес */
  NET_E_NO_WAY = 4,       /* до этого адреса дороги нет: сеть не подключена */
  NET_E_PORT_BUSY = 5,    /* порт занят */
  NET_E_NO_NAME = 6,      /* адреса с таким именем нет, или сервер имён не ответил */
  NET_E_NO_DNS = 7,       /* сервера имён у нас нет */
  NET_E_NOT_CONNECTED = 8,
  NET_E_PROXY = 9         /* не пустил прокси-сервер. ret1: 0 — он молчит; 407 — нужны имя и пароль, или они не подошли; 403 — туда нельзя;
                             остальное — как в ответах HTTP */
};

struct net_address { uint8_t ip[16]; uint16_t port, family; };  /* family 4: адрес IPv4 в ip[0]–ip[3]. Место на 16 байтов — для IPv6 */
struct net_want { uint32_t socket, what; };

enum { NET_ONLINE = 1 /* есть адрес, сеть работает */, NET_LINK = 2 /* адаптер подключён */, NET_MAIN = 4 /* через него идёт всё, что не в местной сети */,
       NET_AUTOMATIC = 8 /* адрес выдала сама сеть */ };
struct net_info {
  char link[24];          /* интерфейс адаптера: link.wifi */
  char name[33];          /* имя этой машины в сети */
  uint8_t mac[6], spare;
  uint32_t flags;
  uint8_t address[4], mask[4], gateway[4], dns[4], dns_second[4];
  uint32_t received, sent, dropped;  /* кадры */
};
