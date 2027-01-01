#include "connection.hpp"
#include <cstdlib>
#include <cstring>
#include "glue.hpp"
#include "mbedtls/ssl_ciphersuites.h"
#include "os.h"
#include "trust.hpp"

using namespace waits;
using Stage = Connection::Stage;

Connection* connections;

namespace {

constexpr int connection_limit = 80, program_connections = 64;  // как их делят программы — fair.hpp
constexpr int session_limit = 16;
constexpr uint32_t wire_size = 16 * 1024, plain_size = 32 * 1024;
constexpr uint32_t clock_time = 10000, shake_time = 30000, leave_time = 10000;  // мс

int net, events;
bool net_lost;                            // служба net перезапустилась, а соединения об этом ещё не знают
uint32_t next_id;  // начинается со случайного: номер от прежнего запуска службы к чужому соединению не подойдёт
mbedtls_ssl_config config, chip_config;    // chip_config — первая попытка, когда считает микросхема
bool chip;

uint32_t now_ms() { return static_cast<uint32_t>(os_clock_us() / 1000); }

// ---- Служба net ----

int net_call(uint32_t code, uint32_t socket, uint32_t arg1, uint32_t arg2, const void* in, uint32_t in_size, void* out, uint32_t out_size, uint32_t ret[4], int pass = 0) {
  os_call c = {};
  c.code = code;
  c.arg[0] = socket; c.arg[1] = arg1; c.arg[2] = arg2;
  c.in = in; c.in_size = in_size;
  c.out = out; c.out_size = out_size;
  c.pass = pass;
  c.timeout_ms = OS_FOREVER;
  const int status = os_do_call(net, &c);
  memcpy(ret, c.ret, sizeof c.ret);
  if (status == OS_E_RESTARTED || status == OS_E_STOPPED) net_lost = true;
  if (net_lost || status == OS_E_BAD_HANDLE) { ret[0] = NET_E_LOST; return OS_E_IO; }  // прежние сокеты пропали вместе с ней
  return status;
}

// Для Mbed TLS: что она отдаёт в сеть и что из неё берёт. Ждать здесь нельзя, поэтому срок у net — ноль.
// Причину отказа сети помним целиком, вместе с подробностью (ret1): программа должна узнать её и посреди разговора.
int net_refused(Connection& c, int status, const uint32_t ret[4]) {
  c.net_error = status == OS_E_IO ? ret[0] : static_cast<uint32_t>(NET_E_LOST);
  c.net_detail = status == OS_E_IO ? ret[1] : 0;
  return MBEDTLS_ERR_SSL_CONN_EOF;
}
int put(void* context, const unsigned char* data, size_t size) {
  Connection& c = *static_cast<Connection*>(context);
  uint32_t ret[4];
  const int status = net_call(NET_SEND, c.socket, 0, 0, data, size, nullptr, 0, ret);
  if (status == OS_OK) return ret[0];
  return status == OS_E_TIMEOUT ? MBEDTLS_ERR_SSL_WANT_WRITE : net_refused(c, status, ret);
}
int get(void* context, unsigned char* data, size_t size) {
  Connection& c = *static_cast<Connection*>(context);
  if (c.wire_at == c.wire_size) {         // Mbed TLS просит понемногу, а берём сразу сколько есть
    uint32_t ret[4];
    const int status = net_call(NET_RECEIVE, c.socket, 0, 0, nullptr, 0, c.wire, wire_size, ret);
    if (status == OS_E_TIMEOUT) { c.drained = true; return MBEDTLS_ERR_SSL_WANT_READ; }
    if (status != OS_OK) return net_refused(c, status, ret);
    if (!ret[0]) return 0;
    c.wire_at = 0;
    c.wire_size = ret[0];
  }
  if (size > c.wire_size - c.wire_at) size = c.wire_size - c.wire_at;
  memcpy(data, c.wire + c.wire_at, size);
  c.wire_at += size;
  return size;
}

// ---- Прежние разговоры ----

// Сервер даёт билет: с ним следующее соединение обходится без сертификатов и вдвое меньшим числом посылок. Билет — для
// того же имени и порта; TLS 1.3 просит не показывать его дважды, поэтому взятый из памяти сразу забывается. Чужим билетом программа не
// воспользуется: сервер узнал бы в ней другую, а она — куда та ходила.
struct Session {
  char name[sizeof Connection::name];
  char owner[OS_NAME_SIZE];
  uint16_t port;
  bool used;
  uint32_t age;                           // чем больше, тем новее
  mbedtls_ssl_session session;
  uint8_t* shown;                         // чей это был сертификат
  uint32_t shown_size;
} sessions[session_limit];
uint32_t session_age;

bool same_talk(const Session& s, const Connection& c) { return s.port == c.port && !strcmp(s.name, c.name) && !strcmp(s.owner, c.whose); }
void drop_session(Session& s) {
  if (!s.used) return;
  mbedtls_ssl_session_free(&s.session);
  free(s.shown);
  s = {};
}
void keep_session(Connection& c) {
  Session* place = nullptr;
  for (Session& s : sessions) if (s.used && same_talk(s, c)) place = &s;
  if (!place) for (Session& s : sessions) if (!s.used) place = &s;
  if (!place) { place = sessions; for (Session& s : sessions) if (s.age < place->age) place = &s; }
  drop_session(*place);
  mbedtls_ssl_session_init(&place->session);
  place->used = true;
  uint8_t* const shown = static_cast<uint8_t*>(malloc(c.shown_size ? c.shown_size : 1));
  if (!shown || mbedtls_ssl_get_session(&c.ssl, &place->session)) { free(shown); drop_session(*place); return; }
  memcpy(shown, c.shown, c.shown_size);
  place->shown = shown;
  place->shown_size = c.shown_size;
  strcpy(place->name, c.name);
  strcpy(place->owner, c.whose);
  place->port = c.port;
  place->age = ++session_age;
}
void use_session(Connection& c) {
  for (Session& s : sessions) {
    if (!s.used || !same_talk(s, c)) continue;
    if (!mbedtls_ssl_set_session(&c.ssl, &s.session)) {
      free(c.shown);
      c.shown = s.shown; c.shown_size = s.shown_size;
      s.shown = nullptr;
      c.offered = true;
    }
    drop_session(s);
    return;
  }
}

// ---- Проверка сертификата ----

bool address_in(const mbedtls_x509_crt& crt, const uint8_t address[4]) {
  for (const mbedtls_x509_sequence* s = &crt.subject_alt_names; s; s = s->next)
    if ((s->buf.tag & 0x1F) == MBEDTLS_X509_SAN_IP_ADDRESS && s->buf.len == 4 && !memcmp(s->buf.p, address, 4)) return true;
  return false;
}
// Mbed TLS зовёт сюда для каждого сертификата цепочки, последним — для сертификата самого сервера: на нём и решаем.
int judge(void* context, mbedtls_x509_crt* crt, int depth, uint32_t* flags) {
  Connection& c = *static_cast<Connection*>(context);
  c.flaws |= *flags;
  *flags = 0;
  if (depth) return 0;
  free(c.shown);
  c.shown_size = 0;
  if (!(c.shown = static_cast<uint8_t*>(malloc(crt->raw.len)))) return MBEDTLS_ERR_X509_ALLOC_FAILED;
  memcpy(c.shown, crt->raw.p, crt->raw.len);
  c.shown_size = crt->raw.len;
  if (c.by_address && !address_in(*crt, c.address)) c.flaws |= MBEDTLS_X509_BADCERT_CN_MISMATCH;
  c.verdict = trust_judge(c.name, *crt, c.flaws, time_known());
  c.judged = true;
  if (c.verdict) *flags = MBEDTLS_X509_BADCERT_OTHER;
  return 0;
}

// ---- Ход соединения ----

void set_deadline(Connection& c, uint32_t ms) { c.has_deadline = true; c.deadline = now_ms() + ms; }

void break_off(Connection& c, const Answer& error) {
  c.stage = Stage::Broken;
  c.error = error;
  c.has_deadline = false;
  c.flight = 0;
}

Answer open_socket(uint32_t& socket, const char* whose) {
  uint32_t ret[4];
  const int status = net_call(NET_OPEN, NET_TCP, 0, 0, whose, strlen(whose), nullptr, 0, ret);
  if (status != OS_OK) return status == OS_E_IO ? refused(ret[0]) : failed(status);
  socket = ret[0];
  net_call(NET_WATCH, socket, NET_CAN_RECEIVE | NET_CAN_SEND, 0, nullptr, 0, nullptr, 0, ret, events);
  net_call(NET_SET, socket, NET_NO_DELAY, 1, nullptr, 0, nullptr, 0, ret);  // записи и так собраны: ждать, не добавится ли к ним, незачем
  return done();
}
void close_socket(Connection& c) {
  uint32_t ret[4];
  net_call(NET_CLOSE, c.socket, 0, 0, nullptr, 0, nullptr, 0, ret);
}

void dial(Connection& c);

// Сервер прежний билет не принял и вместо обычного знакомства отказал: его обновили, или за одним именем стоят разные
// машины. Mbed TLS с билетом говорит только на той версии протокола, что была в прошлый раз. Начать заново, без билета.
void redial(Connection& c) {
  mbedtls_ssl_free(&c.ssl);
  c.has_ssl = c.offered = false;
  c.plainly = true;
  c.net_error = c.net_detail = c.wire_at = c.wire_size = c.shown_size = 0;
  free(c.shown);
  c.shown = nullptr;
  close_socket(c);
  if (const Answer opened = open_socket(c.socket, c.whose); opened.status != OS_OK) { break_off(c, opened); return; }
  c.stage = Stage::Dialing;
  c.has_deadline = false;
  dial(c);
}

// Сервер не нашёл с нами ничего общего. Может быть, он знает только кривую X25519, о которой мы промолчали.
bool widen(Connection& c, int code) {
  if (!chip || c.wide || code != MBEDTLS_ERR_SSL_FATAL_ALERT_MESSAGE) return false;
  const int alert = mbedtls_ssl_get_fatal_alert(&c.ssl);
  return c.wide = alert == MBEDTLS_SSL_ALERT_MSG_HANDSHAKE_FAILURE || alert == MBEDTLS_SSL_ALERT_MSG_INSUFFICIENT_SECURITY;
}

void fail(Connection& c, int code) {      // код ошибки Mbed TLS — в причину отказа
  const bool shaking = c.stage != Stage::Open;
  if (shaking && !net_lost && (c.offered || widen(c, code))) { redial(c); return; }
  uint32_t why, more = 0;
  if (code == MBEDTLS_ERR_SSL_ALLOC_FAILED || code == MBEDTLS_ERR_X509_ALLOC_FAILED) { break_off(c, failed(OS_E_NO_MEMORY)); return; }
  if (c.net_error) { why = c.net_error; more = c.net_detail; }
  else switch (code) {
    case MBEDTLS_ERR_X509_CERT_VERIFY_FAILED: why = c.judged && c.verdict ? c.verdict : static_cast<uint32_t>(TLS_E_BAD_CERTIFICATE); break;
    case MBEDTLS_ERR_SSL_FATAL_ALERT_MESSAGE: {
      const int alert = mbedtls_ssl_get_fatal_alert(&c.ssl);
      more = alert > 0 ? alert : 0;
      // Эти два ответа и значат «ничего общего нет».
      why = shaking && (more == MBEDTLS_SSL_ALERT_MSG_HANDSHAKE_FAILURE || more == MBEDTLS_SSL_ALERT_MSG_PROTOCOL_VERSION) ? TLS_E_NO_COMMON : TLS_E_REFUSED;
      break;
    }
    case MBEDTLS_ERR_SSL_CONN_EOF: case MBEDTLS_ERR_SSL_PEER_CLOSE_NOTIFY: why = TLS_E_CUT; break;
    case MBEDTLS_ERR_SSL_INVALID_MAC: why = TLS_E_SPOILED; break;
    case MBEDTLS_ERR_SSL_BAD_CERTIFICATE: why = TLS_E_BAD_CERTIFICATE; break;
    default:
      os_print(OS_LOG_WARNING, "%s: Mbed TLS error -0x%04x", c.name, static_cast<unsigned>(-code));
      if (code > MBEDTLS_ERR_X509_FATAL_ERROR && code <= MBEDTLS_ERR_X509_FEATURE_UNAVAILABLE) why = TLS_E_BAD_CERTIFICATE;  // не разобрать
      else why = !shaking || c.shown ? TLS_E_SPOILED : TLS_E_NO_COMMON;
      break;
  }
  break_off(c, refused(why, more));
}

// Расшифровать всё, что пришло, пока есть куда. «Нужны ещё данные» Mbed TLS говорит и тогда, когда разобрала
// служебную запись, а следующая уже лежит у неё: ждать новостей от сети можно, только если пуста сама сеть.
void fill(Connection& c) {
  while (c.stage == Stage::Open && !c.ended) {
    c.drained = false;
    if (c.plain_at == c.plain_size) c.plain_at = c.plain_size = 0;
    if (c.plain_size == plain_size) {
      if (!c.plain_at) return;            // полно: программа не успевает. TCP сам придержит сервер
      memmove(c.plain, c.plain + c.plain_at, c.stored());
      c.plain_size -= c.plain_at;
      c.plain_at = 0;
    }
    const int got = mbedtls_ssl_read(&c.ssl, c.plain + c.plain_size, plain_size - c.plain_size);
    if (got > 0) c.plain_size += got;
    else if (got == MBEDTLS_ERR_SSL_WANT_WRITE || (got == MBEDTLS_ERR_SSL_WANT_READ && c.drained)) return;
    else if (got == MBEDTLS_ERR_SSL_WANT_READ) continue;
    else if (got == MBEDTLS_ERR_SSL_RECEIVED_NEW_SESSION_TICKET) keep_session(c);
    else if (got == MBEDTLS_ERR_SSL_PEER_CLOSE_NOTIFY) c.ended = true;
    else fail(c, got ? got : MBEDTLS_ERR_SSL_CONN_EOF);
  }
}

// Дослать запись, которую net взяла не целиком. Mbed TLS просит для этого повторить тот же вызов; данные она уже
// зашифровала и второй раз на них не смотрит.
bool land(Connection& c) {
  static const uint8_t same[1] = {};
  if (!c.flight) return true;
  const int sent = mbedtls_ssl_write(&c.ssl, same, c.flight);
  if (sent == MBEDTLS_ERR_SSL_WANT_WRITE) return false;
  if (sent < 0) { fail(c, sent); return false; }
  c.flight = 0;
  return true;
}

void say_goodbye(Connection& c) {
  if (!c.finishing || c.finished || !c.talking() || !land(c)) return;
  const int status = mbedtls_ssl_close_notify(&c.ssl);
  if (status == MBEDTLS_ERR_SSL_WANT_WRITE) return;
  uint32_t ret[4];
  if (status) fail(c, status);
  else if (net_call(NET_FINISH, c.socket, 0, 0, nullptr, 0, nullptr, 0, ret) != OS_OK) c.net_error = NET_E_LOST;
  c.finished = true;
}

void shake(Connection& c) {
  int status;
  do {
    c.drained = false;
    status = mbedtls_ssl_handshake(&c.ssl);
  } while (status == MBEDTLS_ERR_SSL_WANT_READ && !c.drained);
  if (status == MBEDTLS_ERR_SSL_WANT_READ || status == MBEDTLS_ERR_SSL_WANT_WRITE) return;
  if (status) { fail(c, status); return; }
  c.stage = Stage::Open;
  c.has_deadline = false;
  c.took = now_ms() - c.began;
  if (mbedtls_ssl_get_version_number(&c.ssl) == MBEDTLS_SSL_VERSION_TLS1_2) keep_session(c);  // у 1.3 билет придёт позже
}

void begin_shake(Connection& c) {
  mbedtls_ssl_init(&c.ssl);
  c.has_ssl = true;
  if (!c.wire) c.wire = static_cast<uint8_t*>(malloc(wire_size));
  if (!c.plain) c.plain = static_cast<uint8_t*>(malloc(plain_size));
  if (!c.wire || !c.plain || mbedtls_ssl_setup(&c.ssl, chip && !c.wide ? &chip_config : &config)) { break_off(c, failed(OS_E_NO_MEMORY)); return; }
  mbedtls_ssl_set_bio(&c.ssl, &c, put, get, nullptr);
  mbedtls_ssl_set_verify(&c.ssl, judge, &c);
  // Адрес серверу как имя не говорят (RFC 6066), и сверяем его сами: address_in().
  if (mbedtls_ssl_set_hostname(&c.ssl, c.by_address ? nullptr : c.name)) { break_off(c, failed(OS_E_NO_MEMORY)); return; }
  if (!c.plainly) use_session(c);
  c.stage = Stage::Shaking;
  set_deadline(c, shake_time);
}

void dial(Connection& c) {                // и начать, и узнать, как идёт
  uint32_t ret[4];
  const int status = net_call(NET_CONNECT_TO, c.socket, 0, c.port, c.name, strlen(c.name), nullptr, 0, ret);
  if (status == OS_E_TIMEOUT) return;     // net ещё соединяется
  if (status == OS_OK || status == OS_E_EXISTS) begin_shake(c);
  else break_off(c, status == OS_E_IO ? refused(ret[0], ret[1]) : failed(status));
}

void advance(Connection& c) {
  if (c.stage == Stage::Clock && (time_known() || trust_has_host(c.name))) { c.stage = Stage::Dialing; c.has_deadline = false; }
  if (c.stage == Stage::Dialing) dial(c);
  if (c.stage == Stage::Shaking) shake(c);
  if (c.stage == Stage::Open) land(c);
  fill(c);
  say_goodbye(c);
}

void destroy(Connection* c) {
  for (Connection** link = &connections; *link; link = &(*link)->next) if (*link == c) { *link = c->next; break; }
  close_socket(*c);
  if (c->has_ssl) mbedtls_ssl_free(&c->ssl);
  c->watch.close();
  if (c->plain) mbedtls_platform_zeroize(c->plain, plain_size);
  free(c->plain);
  free(c->wire);
  free(c->shown);
  free(c);
}

void lose_all() {
  net_lost = false;
  for (Connection* c = connections; c; ) {
    Connection* const next = c->next;
    if (c->stage != Stage::Broken) break_off(*c, refused(NET_E_LOST));
    if (!c->client) destroy(c);
    c = next;
  }
}

bool read_address(const char* text, uint8_t address[4]) {  // 192.168.1.10
  for (int i = 0; i < 4; ++i) {
    char* end;
    if (*text < '0' || *text > '9') return false;
    const unsigned long part = strtoul(text, &end, 10);
    if (part > 255 || *end != (i < 3 ? '.' : 0)) return false;
    address[i] = part;
    text = end + 1;
  }
  return true;
}

}  // namespace

uint32_t Connection::ready() const {
  uint32_t mask = 0;
  if (stage == Stage::Broken) mask = NET_CAN_SEND | NET_FAILED | NET_CAN_RECEIVE;
  if (stored() || ended) mask |= NET_CAN_RECEIVE;
  if (may_send()) mask |= NET_CAN_SEND;
  return mask;
}

static bool prepare(mbedtls_ssl_config& to, const uint16_t* groups, const int* suites) {
  mbedtls_ssl_config_init(&to);
  if (mbedtls_ssl_config_defaults(&to, MBEDTLS_SSL_IS_CLIENT, MBEDTLS_SSL_TRANSPORT_STREAM, MBEDTLS_SSL_PRESET_DEFAULT)) return false;
  mbedtls_ssl_conf_min_tls_version(&to, MBEDTLS_SSL_VERSION_TLS1_2);
  mbedtls_ssl_conf_authmode(&to, MBEDTLS_SSL_VERIFY_REQUIRED);
  mbedtls_ssl_conf_groups(&to, groups);
  mbedtls_ssl_conf_ciphersuites(&to, suites);
  trust_attach(&to);
  return true;
}

bool connections_begin(int net_service, int port, bool hardware) {
  net = net_service;
  events = port;
  os_random(&next_id, sizeof next_id);
  // Первая кривая — та, для которой ключ посылается сразу. P-256 обязан понимать каждый, кто говорит на TLS 1.3.
  static constexpr uint16_t groups[] = {MBEDTLS_SSL_IANA_TLS_GROUP_SECP256R1, MBEDTLS_SSL_IANA_TLS_GROUP_X25519, MBEDTLS_SSL_IANA_TLS_GROUP_SECP384R1,
                                        MBEDTLS_SSL_IANA_TLS_GROUP_SECP521R1, MBEDTLS_SSL_IANA_TLS_GROUP_NONE};
  // Увидев X25519, многие серверы просят её вместо P-256: это лишний разговор туда и обратно и 100 мс счёта, потому что
  // микросхема такой кривой не знает. Поэтому сначала о ней молчим, а откажет сервер — назовём: widen().
  static constexpr uint16_t chip_groups[] = {MBEDTLS_SSL_IANA_TLS_GROUP_SECP256R1, MBEDTLS_SSL_IANA_TLS_GROUP_SECP384R1,
                                             MBEDTLS_SSL_IANA_TLS_GROUP_SECP521R1, MBEDTLS_SSL_IANA_TLS_GROUP_NONE};
  // Шифры — в порядке скорости: с микросхемой AES вдвое быстрее ChaCha20, программой — втрое медленнее.
  static constexpr int chip_suites[] = {
      MBEDTLS_TLS1_3_AES_128_GCM_SHA256, MBEDTLS_TLS1_3_AES_256_GCM_SHA384, MBEDTLS_TLS1_3_CHACHA20_POLY1305_SHA256,
      MBEDTLS_TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256, MBEDTLS_TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256,
      MBEDTLS_TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384, MBEDTLS_TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384,
      MBEDTLS_TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256, MBEDTLS_TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256, 0};
  static constexpr int suites[] = {
      MBEDTLS_TLS1_3_CHACHA20_POLY1305_SHA256, MBEDTLS_TLS1_3_AES_128_GCM_SHA256, MBEDTLS_TLS1_3_AES_256_GCM_SHA384,
      MBEDTLS_TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256, MBEDTLS_TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256,
      MBEDTLS_TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256, MBEDTLS_TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256,
      MBEDTLS_TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384, MBEDTLS_TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384, 0};
  chip = hardware;
  return prepare(config, groups, chip ? chip_suites : suites) && (!chip || prepare(chip_config, chip_groups, chip_suites));
}

Connection* connections_find(uint32_t id, uint32_t client) {
  for (Connection* c = connections; c; c = c->next) if (c->id == id && c->client && (!client || c->client == client)) return c;
  return nullptr;
}

// Место для ещё одного соединения. Если его нет, программа расплачивается тем, которое сама закрыла раньше всех.
static bool make_room(Holder holder) {
  for (;;) {
    Taken taken;
    Connection* oldest = nullptr;         // новые — в начале списка
    for (Connection* c = connections; c; c = c->next) {
      taken.add(c->holder, holder);
      if (!c->client && c->holder == holder) oldest = c;
    }
    if (taken.room(holder, program_connections, connection_limit)) return true;
    if (!oldest) return false;
    destroy(oldest);
  }
}

Answer connection_open(uint32_t client, Holder holder, const char* whose) {
  if (!make_room(holder)) return failed(OS_E_FULL);
  Connection* const c = static_cast<Connection*>(calloc(1, sizeof(Connection)));
  if (!c) return failed(OS_E_NO_MEMORY);
  strncpy(c->whose, whose, sizeof c->whose - 1);
  Answer opened = open_socket(c->socket, c->whose);
  if (net_lost) {                         // новая служба net о прежних сокетах не знает, а новый даст
    lose_all();
    opened = open_socket(c->socket, c->whose);
  }
  if (opened.status != OS_OK) { free(c); return opened; }
  while (!next_id || connections_find(next_id, 0)) ++next_id;
  c->id = next_id++;
  c->client = client;
  c->holder = holder;
  c->next = connections;
  connections = c;
  return done(c->id);
}

// Имя — буквы, цифры, точка, дефис и подчёркивание: другие буквы в именах серверов записывают через xn--.
Answer connection_dial(Connection& c, const char* name, uint32_t size, uint32_t port) {
  if (c.stage == Stage::Broken) return c.error;
  if (c.stage == Stage::Open) return failed(OS_E_EXISTS);
  if (c.stage != Stage::Fresh) return pending;
  if (size && name[size - 1] == '.') --size;
  if (!size || size >= sizeof c.name || !port || port > 0xFFFF) return failed(OS_E_BAD_VALUE);
  for (uint32_t i = 0; i < size; ++i) {
    const char letter = name[i] >= 'A' && name[i] <= 'Z' ? static_cast<char>(name[i] + 32) : name[i];
    if (!((letter >= 'a' && letter <= 'z') || (letter >= '0' && letter <= '9') || letter == '.' || letter == '-' || letter == '_')) return failed(OS_E_BAD_VALUE);
    c.name[i] = letter;
  }
  c.name[size] = 0;
  c.port = port;
  c.by_address = read_address(c.name, c.address);
  c.began = now_ms();
  c.stage = Stage::Clock;
  set_deadline(c, clock_time);
  advance(c);
  return pending;
}

Answer connection_state(const Connection& c) {
  return c.stage == Stage::Broken ? c.error : c.finishing || c.stage == Stage::Fresh ? refused(NET_E_NOT_CONNECTED) : pending;
}

Answer connection_send(Connection& c, const uint8_t* data, uint32_t size) {
  const int sent = mbedtls_ssl_write(&c.ssl, data, size);
  if (sent > 0) return done(sent);
  if (sent != MBEDTLS_ERR_SSL_WANT_WRITE) { fail(c, sent ? sent : MBEDTLS_ERR_SSL_CONN_EOF); return c.error; }
  const int most = mbedtls_ssl_get_max_out_record_payload(&c.ssl);
  c.flight = most > 0 && size > static_cast<uint32_t>(most) ? most : size;
  return done(c.flight);                  // зашифровано: уйдёт, как только net возьмёт
}

void connection_taken(Connection& c, uint32_t size) {
  mbedtls_platform_zeroize(c.plain + c.plain_at, size);
  c.plain_at += size;
  fill(c);
}

Answer connection_finish(Connection& c) {
  if (c.stage == Stage::Broken) return c.error;
  if (c.stage != Stage::Open) return refused(NET_E_NOT_CONNECTED);
  c.finishing = true;
  say_goodbye(c);
  return done();
}

Answer connection_set(Connection& c, uint32_t what, uint32_t value) {
  uint32_t ret[4];
  const int status = net_call(NET_SET, c.socket, what, value, nullptr, 0, nullptr, 0, ret);
  return status == OS_E_IO ? refused(ret[0]) : failed(status);
}
Answer connection_address(Connection& c, uint32_t whose, net_address& out) {
  uint32_t ret[4];
  const int status = net_call(NET_ADDRESS, c.socket, whose, 0, nullptr, 0, &out, sizeof out, ret);
  return status == OS_E_IO ? refused(ret[0]) : failed(status);
}

// Программе соединение больше не нужно, но отправленное должно дойти, а сервер — узнать, что это конец, а не обрыв.
void connection_close(Connection& c) {
  c.watch.close();
  c.client = 0;
  if (c.stage == Stage::Open && !c.finished) {
    c.finishing = true;
    set_deadline(c, leave_time);
    say_goodbye(c);
  }
  if (c.stage != Stage::Open || c.finished) destroy(&c);
}

void connections_event(uint32_t socket) {
  for (Connection* c = connections; c; c = c->next) {
    if (c->socket != socket) continue;
    advance(*c);
    if (!c->client && (c->stage != Stage::Open || c->finished)) destroy(c);
    return;
  }
}
// Подписка кончилась. Так бывает, и когда сокет закрыли мы сами, и когда служба net упала: спросить её о чём-нибудь.
void connections_net_check() {
  uint32_t ret[4];
  net_call(NET_READY, 0, 0, 0, nullptr, 0, nullptr, 0, ret);
}
void connections_time() { for (Connection* c = connections; c; c = c->next) if (c->stage == Stage::Clock) advance(*c); }
void connections_forget_client(uint32_t client) {
  for (Connection* c = connections; c; ) {
    Connection* const next = c->next;
    if (c->client == client) connection_close(*c);
    c = next;
  }
}
void connections_forget_sessions() { for (Session& s : sessions) drop_session(s); }

bool connections_check(uint32_t now) {
  bool any = net_lost;
  if (net_lost) lose_all();
  for (Connection* c = connections; c; ) {
    Connection* const next = c->next;
    if (c->has_deadline && static_cast<int32_t>(c->deadline - now) <= 0) {
      if (!c->client) destroy(c);
      else any = true, break_off(*c, refused(c->stage == Stage::Clock ? static_cast<uint32_t>(TLS_E_NO_TIME) : static_cast<uint32_t>(NET_E_LOST)));
    }
    c = next;
  }
  return any;
}
uint32_t connections_left(uint32_t now) {
  uint32_t least = OS_FOREVER;
  for (const Connection* c = connections; c; c = c->next) {
    if (!c->has_deadline) continue;
    const int32_t left = static_cast<int32_t>(c->deadline - now);
    if (left <= 0) return 0;
    if (static_cast<uint32_t>(left) < least) least = left;
  }
  return least;
}
