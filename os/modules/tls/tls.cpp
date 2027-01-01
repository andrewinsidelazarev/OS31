// Служба tls: защищённые соединения поверх службы net. Договор — в abi/tls.h.
//
// Сам протокол и криптография — Mbed TLS (third_party/mbedtls). Работает она здесь, в защищённой службе: программы не
// видят ни ключей друг друга, ни чужих данных, а испорченная посылка из сети может уронить только эту службу.
// Поток один: новости от net, вызовы программ, сроки. Как ждут вызовы — common/waits.hpp.
#include <cstdlib>
#include <cstring>
#include "connection.hpp"
#include "glue.hpp"
#include "hardware.hpp"
#include "os.h"
#include "psa/crypto.h"
#include "tls.h"
#include "trust.hpp"
#include "waits.hpp"

using namespace waits;

namespace {

Queue<Wait, OS_CALL_LIMIT> waiting;
bool untold;                              // событие не поместилось в очередь программы: сказать позже

uint32_t now_ms() { return static_cast<uint32_t>(os_clock_us() / 1000); }

Answer send_more(Wait& w, Connection& c) {
  static uint8_t part[16384];             // запись TLS больше и не бывает
  if (waiting.sending_before(w)) return pending;
  while (w.done < w.size) {
    Answer answer = connection_state(c);
    if (c.may_send()) {
      const int got = os_fetch(w.token, w.done, part, w.size - w.done < sizeof part ? w.size - w.done : sizeof part);
      if (got <= 0) return failed(OS_E_BAD_HANDLE);  // клиент не дождался и ушёл
      answer = connection_send(c, part, got);
    }
    if (answer.status != OS_OK) return answer.status == pending.status || !w.done ? answer : done(w.done);
    w.done += answer.ret[0];
  }
  return c.flight ? pending : done(w.done);
}

// Данные пропадать не должны: сначала программа получает ответ, и только потом они уходят отсюда.
Answer receive_more(Wait& w, Connection& c) {
  if (!c.stored()) {
    if (c.ended) return done(0);
    if (c.stage == Connection::Stage::Broken) return c.error;
    return c.stage == Connection::Stage::Fresh ? refused(NET_E_NOT_CONNECTED) : pending;
  }
  if (!w.size) return failed(OS_E_BAD_VALUE);
  const uint32_t size = c.stored() < w.size ? c.stored() : w.size, ret[4] = {size};
  if (os_store(w.token, 0, c.plain + c.plain_at, size) < 0) return failed(OS_E_BAD_HANDLE);
  if (os_reply(w.token, OS_OK, ret, nullptr, 0) >= 0 && !(w.flags & NET_PEEK)) connection_taken(c, size);
  waiting.dirty = true;                   // расшифровалось следующее: другому потоку программы или NET_READY
  return answered;
}

Answer attempt(Wait& w) {
  if (w.code == NET_READY) return ready_more(w, now_ms(), [&](uint32_t id) {
    const Connection* const c = connections_find(id, w.client);
    return c ? c->ready() : static_cast<uint32_t>(NET_FAILED);
  });
  Connection* const c = connections_find(w.socket, w.client);
  if (!c) return failed(OS_E_BAD_HANDLE);
  switch (w.code) {
    case NET_SEND: return send_more(w, *c);
    case NET_RECEIVE: return receive_more(w, *c);
    default: return c->stage == Connection::Stage::Broken ? c->error : c->stage == Connection::Stage::Open ? done() : pending;
  }
}

Answer give(const os_request& r, const void* data, uint32_t size, uint32_t ret0 = 0) {
  return os_store(r.token, 0, data, size) < 0 ? failed(OS_E_BAD_ADDRESS) : done(ret0);
}

Answer info(const os_request& r, const Connection& c) {
  if (c.stage != Connection::Stage::Open) return c.stage == Connection::Stage::Broken ? c.error : refused(NET_E_NOT_CONNECTED);
  tls_info i = {};
  i.version = mbedtls_ssl_get_version_number(&c.ssl);
  i.suite = mbedtls_ssl_get_ciphersuite_id_from_ssl(&c.ssl);
  strncpy(i.suite_name, mbedtls_ssl_get_ciphersuite(&c.ssl), sizeof i.suite_name - 1);
  i.resumed = !c.judged;
  i.took_ms = c.took;
  return give(r, &i, sizeof i);
}

// ---- Сертификаты ----

// Имя сервера, нуль, потом сам сертификат или отпечаток. Возвращает, где начинается вторая часть.
bool split(uint8_t* text, uint32_t size, char (&host)[256], uint32_t& body) {
  const void* const zero = memchr(text, 0, size < sizeof host ? size : sizeof host);
  if (!zero) return false;
  body = static_cast<const uint8_t*>(zero) - text + 1;
  for (uint32_t i = 0; i < body; ++i) host[i] = text[i] >= 'A' && text[i] <= 'Z' ? static_cast<char>(text[i] + 32) : static_cast<char>(text[i]);
  if (body > 1 && host[body - 2] == '.') host[body - 2] = 0;
  return true;
}
Answer certificates(const os_request& r) {
  constexpr uint32_t limit = 32 * 1024;   // PEM в полтора раза длиннее DER, а перед ним бывает ещё и описание
  tls_certificate out;
  if (const int status = trust_ready(); status != OS_OK) return failed(status);
  if (r.code == TLS_LIST) {
    const int status = trust_list(r.arg[0], out);
    return status == OS_OK ? give(r, &out, sizeof out) : failed(status);
  }
  if (r.code != TLS_LOOK && os_right(r.token, "tls.trust") != 1) return failed(OS_E_DENIED);
  if (r.in_size > limit) return failed(OS_E_TOO_BIG);
  uint8_t* const text = static_cast<uint8_t*>(malloc(r.in_size + 1));
  if (!text) return failed(OS_E_NO_MEMORY);
  char host[256];
  uint32_t body = 0;
  int status = os_fetch(r.token, 0, text, r.in_size) == static_cast<int>(r.in_size) ? OS_OK : OS_E_BAD_ADDRESS;
  if (status == OS_OK && r.code != TLS_LOOK && r.code != TLS_RESTORE && !split(text, r.in_size, host, body)) status = OS_E_BAD_VALUE;
  const uint32_t size = r.in_size - body;
  if (status == OS_OK) {
    if (r.code == TLS_LOOK) status = trust_look(text, size, out);
    else if (r.code == TLS_TRUST) status = trust_add(host, text + body, size, out);
    else if (size != 32 && (size || r.code == TLS_DISTRUST)) status = OS_E_BAD_VALUE;
    else if (r.code == TLS_RESTORE) status = trust_restore(size ? text : nullptr);
    else status = trust_remove(host, text + body);
  }
  free(text);
  if (status == OS_OK && r.code != TLS_LOOK) connections_forget_sessions();
  return status != OS_OK ? failed(status) : r.code >= TLS_DISTRUST ? done() : give(r, &out, sizeof out);
}

// ---- Вызовы ----

void call(const os_request& r, const uint8_t* input, uint32_t input_size) {
  Wait w = wait_for(r);
  uint32_t ms = r.arg[1];
  Answer answer = failed(OS_E_NO_OPERATION);
  bool keep_port = false;
  if (r.code == NET_OPEN) {
    const int known = trust_ready();
    answer = os_right(r.token, "net") != 1 ? failed(OS_E_DENIED) : r.arg[0] != NET_TCP ? failed(OS_E_BAD_VALUE) : known != OS_OK ? failed(known) : connection_open(r.client, holder_of(r), r.from);
  } else if (r.code == NET_READY) {
    ms = r.arg[0];
    answer = start_ready(w, r);
  } else if (r.code >= TLS_LIST && r.code <= TLS_RESTORE) {
    answer = certificates(r);
  } else if (r.code == NET_CLOSE || (r.code >= NET_SEND && r.code <= NET_RECEIVE) || (r.code >= NET_FINISH && r.code <= NET_SET) || r.code == NET_WATCH || r.code == NET_CONNECT_TO ||
             r.code == TLS_INFO || r.code == TLS_PRESENTED) {
    Connection* const found = connections_find(r.arg[0], r.client);
    if (!found) {
      answer = failed(OS_E_BAD_HANDLE);
    } else {
      Connection& c = *found;
      switch (r.code) {
        case NET_CLOSE: connection_close(c); waiting.dirty = true; answer = done(); break;
        case NET_CONNECT_TO: answer = r.in_size == input_size ? connection_dial(c, reinterpret_cast<const char*>(input), input_size, r.arg[2]) : failed(OS_E_BAD_VALUE); break;
        case NET_SEND: w.size = r.in_size; answer = pending; break;
        case NET_RECEIVE: w.size = r.out_size; w.flags = r.arg[2]; answer = pending; break;
        case NET_FINISH: answer = waiting.sending(c.id) ? failed(OS_E_BUSY) : connection_finish(c); break;
        case NET_SET: answer = connection_set(c, r.arg[1], r.arg[2]); break;
        case NET_ADDRESS: {
          net_address a;
          answer = connection_address(c, r.arg[1], a);
          if (answer.status == OS_OK) answer = give(r, &a, sizeof a);
          break;
        }
        case NET_WATCH:
          if (r.passed <= 0) { answer = failed(OS_E_BAD_VALUE); break; }
          c.watch.set(r.passed, r.arg[1]);
          keep_port = waiting.dirty = true;
          answer = done();
          break;
        case TLS_INFO: answer = info(r, c); break;
        case TLS_PRESENTED: answer = !c.shown_size ? failed(OS_E_NOT_FOUND) : r.out_size < c.shown_size ? failed(OS_E_TOO_BIG) : give(r, c.shown, c.shown_size, c.shown_size); break;
      }
    }
  }
  if (r.passed > 0 && !keep_port) os_close(r.passed);
  if (answer.status == pending.status) waiting.start(w, ms, now_ms());
  else reply(r.token, answer);
}

void answer_all() {
  while (waiting.dirty) {
    waiting.dirty = untold = false;
    waiting.attempt_all(attempt);
    connections_each([](Connection& c) { if (!c.watch.tell(c.id, c.ready())) untold = true; });
  }
  waiting.expire(now_ms(), attempt);
  if (untold) waiting.dirty = true;
}

}  // namespace

int main() {
  const int net = os_open("net"), files = os_open("files");
  const int port = os_serve("tls"), events = os_port(), clock = os_port();
  if (net < 0 || files < 0 || port < 0 || events < 0 || clock < 0 || psa_crypto_init() != PSA_SUCCESS || !time_begin(clock) || !connections_begin(net, events, hardware_begin())) return 1;
  trust_begin(files);

  alignas(8) static uint8_t input[1024];
  for (;;) {
    waiting.dirty |= connections_check(now_ms());
    answer_all();
    uint32_t wait = connections_left(now_ms());
    const uint32_t answer = waiting.left(now_ms());
    if (answer < wait) wait = answer;
    if (waiting.dirty && wait > 20) wait = 20;
    os_request r;
    if (os_receive(0, &r, input, sizeof input, wait) < 0) { waiting.dirty |= !wait; continue; }
    if (r.port == port) {
      if (r.code == OS_CODE_DISCONNECT) { connections_forget_client(r.client); waiting.dirty = true; }
      else call(r, input, r.in_size < sizeof input ? r.in_size : sizeof input);
      continue;
    }
    if (r.port == clock) {
      time_changed(r.code == OS_CODE_DISCONNECT);
      connections_time();
    } else if (r.code == OS_CODE_DISCONNECT) {
      connections_net_check();
    } else {
      connections_event(r.arg[0]);
    }
    waiting.dirty = true;
  }
}
