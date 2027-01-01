// Одно защищённое соединение: разговор Mbed TLS поверх сокета службы net.
#pragma once
#include <cstdint>
#include "fair.hpp"
#include "mbedtls/ssl.h"
#include "tls.h"
#include "waits.hpp"

struct Connection {
  enum class Stage : uint8_t {
    Fresh,                                // открыто, но ещё никуда не звонили
    Clock,                                // ждём, когда ОС узнает время
    Dialing,                              // net соединяется с сервером
    Shaking,                              // договариваемся о ключах и проверяем сертификат
    Open,
    Broken                                // причина — в error
  };
  Connection* next;
  uint32_t id, client;                    // client 0 — программа закрыла, досылаем последнее
  Holder holder;                          // но место оно до конца занимает её
  char whose[OS_NAME_SIZE];               // её имя: его узнаёт и служба net
  uint32_t socket;                        // номер у службы net
  Stage stage;
  waits::Answer error;
  uint32_t net_error, net_detail;         // отказ net: NET_E_... и его подробность, ret1
  bool has_deadline;
  uint32_t deadline;                      // время и рукопожатие сами не бесконечны
  uint32_t began, took;                   // мс

  char name[256];                         // сервер
  uint16_t port;
  bool by_address;                        // вместо имени — адрес IPv4: address
  uint8_t address[4];

  mbedtls_ssl_context ssl;
  bool has_ssl;
  uint32_t flaws;                         // изъяны сертификатов, что нашла Mbed TLS
  uint32_t verdict;                       // решение: 0 — верим, иначе TLS_E_...
  bool judged;                            // сертификат показали и проверили в этот раз
  bool offered, plainly;                  // показали серверу прежний билет; больше его не показывать
  bool wide;                              // предложить всё, что умеем: сначала — только то, что быстро
  uint8_t* shown;                         // сертификат сервера, DER
  uint32_t shown_size;

  uint8_t *wire, *plain;                  // пришло из сети, ещё не разобрано; уже расшифровано, но не отдано программе
  uint32_t wire_at, wire_size, plain_at, plain_size;
  bool drained;                           // в прошлый раз у сети для нас ничего не нашлось
  bool ended;                             // сервер сказал, что закончил
  uint32_t flight;                        // запись такой длины зашифрована, но net взяла её ещё не всю
  bool finishing, finished;               // прощаемся; попрощались

  waits::Watch watch;

  uint32_t stored() const { return plain_size - plain_at; }
  bool talking() const { return stage == Stage::Open && ssl.MBEDTLS_PRIVATE(state) == MBEDTLS_SSL_HANDSHAKE_OVER; }  // а не дочитываем билет
  bool may_send() const { return talking() && !finishing && !flight; }
  uint32_t ready() const;
};

bool connections_begin(int net, int port, bool hardware);  // события net придут в этот порт; hardware — шифрует ли микросхема
Connection* connections_find(uint32_t id, uint32_t client);  // client 0 — чьё угодно
waits::Answer connection_open(uint32_t client, Holder holder, const char* whose);  // ret0 — номер
void connection_close(Connection& c);

waits::Answer connection_dial(Connection& c, const char* name, uint32_t size, uint32_t port);
waits::Answer connection_state(const Connection& c);          // почему сейчас нельзя отправлять: pending — позже будет можно
waits::Answer connection_send(Connection& c, const uint8_t* data, uint32_t size);  // только если may_send(). Одна запись; ret0 — сколько взято
void connection_taken(Connection& c, uint32_t size);          // программа забрала расшифрованное
waits::Answer connection_finish(Connection& c);
waits::Answer connection_set(Connection& c, uint32_t what, uint32_t value);
waits::Answer connection_address(Connection& c, uint32_t whose, net_address& out);

void connections_event(uint32_t socket);  // net: у сокета новости
void connections_net_check();             // подписка на сокет кончилась: не упала ли служба net
void connections_time();                  // ОС узнала время
void connections_forget_client(uint32_t client);
void connections_forget_sessions();       // список доверия сменился: прежние разговоры не продолжать
bool connections_check(uint32_t now);     // сроки; true — у кого-то вышел
uint32_t connections_left(uint32_t now);

extern Connection* connections;
template <class Action> void connections_each(Action action) { for (Connection* c = connections; c; c = c->next) if (c->client) action(*c); }
