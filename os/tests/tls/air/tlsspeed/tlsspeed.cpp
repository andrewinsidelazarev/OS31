// Плата проверяет TLS с ПК на другом конце (tests/tls/air.py). ПК соединяется с портом 5002 и присылает приказ — строку:
//   T имя размер     дальше — сертификат: верить ему у этого сервера
//   F имя            забыть его
//   C имя порт R W   соединиться с сервером, принять R байтов и отправить W
// Ответ — строка с числами.
#include <cstdio>
#include <cstdlib>
#include "net.h"
#include "os.h"
#include "tls.h"

static int net, tls;
static uint8_t print[32];

struct Answer { int status; uint32_t ret[4]; uint32_t got; };
static Answer ask(int service, uint32_t code, uint32_t a = 0, uint32_t b = 0, uint32_t c = 0, const void* in = nullptr, uint32_t in_size = 0, void* out = nullptr, uint32_t out_size = 0) {
  os_call call = {};
  call.code = code;
  call.arg[0] = a; call.arg[1] = b; call.arg[2] = c;
  call.in = in; call.in_size = in_size;
  call.out = out; call.out_size = out_size;
  call.timeout_ms = OS_FOREVER;
  Answer answer;
  answer.status = os_do_call(service, &call);
  memcpy(answer.ret, call.ret, sizeof answer.ret);
  answer.got = call.out_done;
  return answer;
}
static uint32_t ms(uint64_t since) { return static_cast<uint32_t>((os_clock_us() - since) / 1000); }

constexpr uint32_t block = 64 * 1024, patience = 20000;
static uint8_t data[block];
static uint8_t pattern(uint32_t at) { return static_cast<uint8_t>(at * 7 + (at >> 8) * 13 + (at >> 16)); }

static uint32_t read_exactly(uint32_t s, void* to, uint32_t size) {
  uint32_t at = 0;
  while (at < size) {
    const Answer a = ask(net, NET_RECEIVE, s, patience, 0, nullptr, 0, static_cast<uint8_t*>(to) + at, size - at);
    if (a.status != OS_OK || !a.ret[0]) break;
    at += a.ret[0];
  }
  return at;
}

static void talk(char* name, char* text, size_t room) {
  char* rest = name + strcspn(name, " ");
  *rest++ = 0;
  const uint32_t port = strtoul(rest, &rest, 10), down = strtoul(rest, &rest, 10), up = strtoul(rest, &rest, 10);
  const uint32_t s = ask(tls, NET_OPEN, NET_TCP).ret[0];
  uint64_t start = os_clock_us();
  Answer a = ask(tls, NET_CONNECT_TO, s, patience, port, name, strlen(name));
  const uint32_t connected = ms(start);
  if (a.status != OS_OK) {
    snprintf(text, room, "refused %d %lu %lu\n", a.status, static_cast<unsigned long>(a.ret[0]), static_cast<unsigned long>(a.ret[1]));
  } else {
    tls_info info = {};
    ask(tls, TLS_INFO, s, 0, 0, nullptr, 0, &info, sizeof info);
    uint32_t got = 0, wrong = 0, sent = 0;
    start = os_clock_us();
    while (got < down) {
      a = ask(tls, NET_RECEIVE, s, patience, 0, nullptr, 0, data, block);
      if (a.status != OS_OK || !a.ret[0]) break;
      for (uint32_t i = 0; i < a.ret[0]; ++i) wrong += data[i] != pattern(got + i);
      got += a.ret[0];
    }
    const uint32_t down_ms = ms(start);
    start = os_clock_us();
    while (sent < up) {
      const uint32_t part = up - sent < block ? up - sent : block;
      for (uint32_t i = 0; i < part; ++i) data[i] = pattern(sent + i);
      a = ask(tls, NET_SEND, s, patience, 0, data, part);
      if (a.status != OS_OK) break;
      sent += a.ret[0];
    }
    if (up) { ask(tls, NET_FINISH, s); ask(tls, NET_RECEIVE, s, patience, 0, nullptr, 0, data, 1); }  // сервер ответит, когда получит всё
    snprintf(text, room, "ok %x %s resumed %lu connect %lu down %lu wrong %lu ms %lu up %lu ms %lu\n", static_cast<unsigned>(info.version), info.suite_name, static_cast<unsigned long>(info.resumed), static_cast<unsigned long>(connected),
             static_cast<unsigned long>(got), static_cast<unsigned long>(wrong), static_cast<unsigned long>(down_ms), static_cast<unsigned long>(sent), static_cast<unsigned long>(ms(start)));
  }
  ask(tls, NET_CLOSE, s);
}

static void serve(uint32_t s) {
  char order[300] = {}, text[300] = "ok\n";
  for (uint32_t at = 0; at + 1 < sizeof order && (!at || order[at - 1] != '\n'); ++at) if (read_exactly(s, order + at, 1) != 1) return;
  order[strcspn(order, "\n")] = 0;
  char* const host = order + 2;
  const uint32_t name = strcspn(host, " ") + 1;   // вместе с нулём после имени
  if (order[0] == 'T') {
    const uint32_t size = strtoul(host + name, nullptr, 10);
    host[name - 1] = 0;
    memcpy(data, host, name);
    tls_certificate c;
    if (size > block - name || read_exactly(s, data + name, size) != size) return;
    const Answer a = ask(tls, TLS_TRUST, 0, 0, 0, data, name + size, &c, sizeof c);
    memcpy(print, c.print, sizeof print);
    if (a.status != OS_OK) snprintf(text, sizeof text, "refused %d\n", a.status);
  } else if (order[0] == 'F') {
    memcpy(data, host, name);
    memcpy(data + name, print, sizeof print);
    const Answer a = ask(tls, TLS_DISTRUST, 0, 0, 0, data, name + sizeof print);
    if (a.status != OS_OK) snprintf(text, sizeof text, "refused %d\n", a.status);
  } else if (order[0] == 'C') {
    talk(host, text, sizeof text);
  }
  ask(net, NET_SEND, s, patience, 0, text, strlen(text));
}

int main() {
  net = os_open("net");
  tls = os_open("tls");
  const uint32_t orders = ask(net, NET_OPEN, NET_TCP).ret[0];
  if (net < 0 || tls < 0 || ask(net, NET_BIND, orders, 5002).status != OS_OK || ask(net, NET_LISTEN, orders, 2).status != OS_OK) return 1;
  for (;;) {
    net_address who;
    const Answer a = ask(net, NET_ACCEPT, orders, OS_FOREVER, 0, nullptr, 0, &who, sizeof who);
    if (a.status != OS_OK) { os_sleep_ms(200); continue; }
    serve(a.ret[0]);
    ask(net, NET_CLOSE, a.ret[0]);
  }
}
