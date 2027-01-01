// Дорога через прокси-сервер.
//
// Прокси — компьютер, через который в интернет выходят все остальные: так бывает на работе и в общежитии. Соединяются с ним, говорят, к
// какому серверу и порту нужно, и, когда он ответил «готово», дальше по тому же соединению идут уже данные самого сервера. Программа
// этого не замечает: её дело — NET_CONNECT_TO.
//
// Договорённостей две, и люди встречают обе:
//   HTTP  — строка «CONNECT имя:порт HTTP/1.1», имя и пароль в заголовке, в ответ — «HTTP/1.1 200 …» и пустая строка (RFC 9110, 9.3.6);
//   SOCKS — версия 5: то же короткими двоичными посылками (RFC 1928, пароль — RFC 1929).
#pragma once
#include <cstdint>
#include "lwip/dns.h"

void proxy_configure();                   // прочитать настройки net.proxy.*
bool proxy_for(const char* host);         // к этому серверу — через прокси? Своя сеть и то, что назвал человек, — напрямую
const char* proxy_host();
uint16_t proxy_port();
bool proxy_met(const ip_addr_t& address);  // вот какой адрес у прокси на самом деле; true — раньше мы думали иначе
bool proxy_is(const ip_addr_t& address, uint16_t port);  // это он и есть: кто говорит с ним, говорит с интернетом

// Разговор с прокси об одном соединении.
struct Tunnel {
  char host[DNS_MAX_NAME_LENGTH];         // куда нужно на самом деле
  uint16_t port;
  bool socks;
  uint8_t stage;                          // SOCKS: какую посылку ждём
  uint16_t count, blank;                  // HTTP: сколько байтов ответа пришло; сколько знаков в нынешней его строке
  uint8_t line[262];                      // начало ответа HTTP или посылка SOCKS
};
constexpr uint32_t tunnel_say = 1200;     // больше за раз мы не скажем

Tunnel* tunnel_new(const char* host, uint16_t port);
uint32_t tunnel_hello(const Tunnel& t, uint8_t* say);  // первые слова; ответ — их размер
enum class Told { More, Say, Open, No };  // слушаем дальше; сказать вот это; дорога открыта; отказ
// Пришёл байт. Told::Say — в say положено size байтов; Told::No — в why причина числом, как у HTTP: 403 — нельзя, 407 — нужен пароль…
Told tunnel_take(Tunnel& t, uint8_t byte, uint8_t* say, uint32_t& size, uint32_t& why);
