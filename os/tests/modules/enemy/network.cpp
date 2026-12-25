// Враждебная программа с правом на сеть: занять все соединения, всю память служб net и tls, все номера портов.
#include "enemy.hpp"
#include "net.h"

static int net;
static int ask(int service, uint32_t code, uint32_t a, uint32_t b, const void* in, uint32_t in_size, uint32_t* ret, uint32_t ms = OS_FOREVER, int pass = 0) {
  os_call c = {};
  static net_address who;
  c.code = code;
  c.arg[0] = a; c.arg[1] = b;
  c.in = in; c.in_size = in_size;
  if (code == NET_ACCEPT) { c.out = &who; c.out_size = sizeof who; }
  c.pass = pass;
  c.timeout_ms = ms;
  const int status = os_do_call(service, &c);
  if (ret) *ret = c.ret[0];
  return status;
}

// Открыть, сколько дадут, каждое — через новую связь со службой: вдруг она считает по связям.
static int open_all(const char* name) {
  int count = 0;
  for (int refused = 0; refused < 3; ) {
    const int service = os_open(name);
    if (service < 0) return service;
    uint32_t socket;
    for (int i = 0; i < 8; ++i) {
      if (ask(service, NET_OPEN, NET_TCP, 0, nullptr, 0, &socket) != OS_OK) { ++refused; break; }
      ++count;
      const int port = os_port();                  // и пусть служба держит ещё и порт
      ask(service, NET_WATCH, socket, NET_CAN_RECEIVE, nullptr, 0, nullptr, OS_FOREVER, port);
      os_close(port);
    }
  }
  return count;
}

static uint32_t listener;
static net_address here = {{127, 0, 0, 1}, 0, 4};
static bool listen_here() {
  if (ask(net, NET_OPEN, NET_TCP, 0, nullptr, 0, &listener) != OS_OK) return false;
  os_call c = {};
  c.timeout_ms = OS_FOREVER;
  c.code = NET_BIND; c.arg[0] = listener;
  if (os_do_call(net, &c) != OS_OK) return false;
  c.code = NET_LISTEN; c.arg[1] = 4;
  if (os_do_call(net, &c) != OS_OK) return false;
  c.code = NET_ADDRESS; c.arg[1] = 0;
  net_address own;
  c.out = &own; c.out_size = sizeof own;
  if (os_do_call(net, &c) != OS_OK) return false;
  here.port = own.port;
  return true;
}
static bool make_pair(uint32_t& one, uint32_t& two) {
  if (ask(net, NET_OPEN, NET_TCP, 0, nullptr, 0, &one) != OS_OK) return false;
  if (ask(net, NET_CONNECT, one, 2000, &here, sizeof here, nullptr) == OS_OK && ask(net, NET_ACCEPT, listener, 200, nullptr, 0, &two) == OS_OK) return true;
  ask(net, NET_CLOSE, one, 0, nullptr, 0, nullptr);
  return false;
}

// Соединиться с собой и слать, пока берут, а не читать ничего.
static int fill() {
  static const char junk[32 * 1024] = {};
  if (!listen_here()) return 0;
  int pairs = 0;
  uint32_t one, two;
  while (alive() && make_pair(one, two)) {
    ++pairs;
    while (alive() && ask(net, NET_SEND, one, 50, junk, sizeof junk, nullptr) == OS_OK) {}
  }
  rest();
  return pairs;
}
// Соединяться и закрывать без конца.
static int churn() {
  int count = 0;
  while (alive()) {
    if (!listener && !listen_here()) { os_sleep_ms(5); continue; }
    uint32_t one, two;
    if (!make_pair(one, two)) { os_sleep_ms(1); continue; }
    ask(net, NET_CLOSE, one, 0, nullptr, 0, nullptr);
    ask(net, NET_CLOSE, two, 0, nullptr, 0, nullptr);
    ++count;
  }
  return count;
}

int attack_network(const char* what) {
  net = os_open("net");
  if (!strcmp(what, "tls")) return ask(os_open("tls"), NET_OPEN, NET_TCP, 0, nullptr, 0, nullptr);  // это обычная просьба: дадут ли после остальных
  if (!strcmp(what, "connect")) {
    const int sockets = open_all("net"), protected_ones = open_all("tls");
    rest();
    return sockets * 1000 + protected_ones;
  }
  return !strcmp(what, "fill") ? fill() : churn();
}
