// Плата в настоящей сети Wi-Fi, а на другом конце — ПК (tests/net/air.py). ПК соединяется с портом 5001 и присылает приказ:
//   [буква][сколько байтов, LE32]: R — плата принимает и сверяет, W — отправляет, O — сама идёт в интернет.
// Ответ — строка с итогом; для W — сначала сами данные.
#include <cstdio>
#include "net.h"
#include "os.h"

static int net;
struct Answer { int status; uint32_t ret[4]; };
static Answer ask(uint32_t code, uint32_t a = 0, uint32_t b = 0, const void* in = nullptr, uint32_t in_size = 0, void* out = nullptr, uint32_t out_size = 0) {
  os_call call = {};
  call.code = code;
  call.arg[0] = a; call.arg[1] = b;
  call.in = in; call.in_size = in_size;
  call.out = out; call.out_size = out_size;
  call.timeout_ms = OS_FOREVER;
  Answer answer;
  answer.status = os_do_call(net, &call);
  memcpy(answer.ret, call.ret, sizeof answer.ret);
  return answer;
}

constexpr uint32_t block = 64 * 1024, patience = 20000;
static uint8_t data[block];
static uint8_t pattern(uint32_t at) { return static_cast<uint8_t>(at * 7 + (at >> 8) * 13 + (at >> 16)); }

static uint32_t receive(uint32_t s, void* to, uint32_t size) {
  uint32_t at = 0;
  while (at < size) {
    const Answer a = ask(NET_RECEIVE, s, patience, nullptr, 0, static_cast<uint8_t*>(to) + at, size - at);
    if (a.status != OS_OK || !a.ret[0]) break;
    at += a.ret[0];
  }
  return at;
}

static void outside(char* text, size_t room) {
  net_address to = {};
  Answer a = ask(NET_FIND, 10000, 0, "example.org", 11, &to, sizeof to);
  if (a.status != OS_OK) { snprintf(text, room, "имя не найдено: %d", a.status); return; }
  to.port = 80;
  const uint32_t s = ask(NET_OPEN, NET_TCP).ret[0];
  const uint64_t start = os_clock_us();
  a = ask(NET_CONNECT, s, 10000, &to, sizeof to);
  const unsigned long took = (os_clock_us() - start) / 1000;
  if (a.status == OS_OK) {
    static constexpr char request[] = "GET / HTTP/1.1\r\nHost: example.org\r\nConnection: close\r\n\r\n";
    ask(NET_SEND, s, patience, request, sizeof request - 1);
    const uint32_t size = receive(s, data, sizeof data - 1);
    data[size] = 0;
    data[strcspn(reinterpret_cast<char*>(data), "\r\n")] = 0;
    snprintf(text, room, "example.org %u.%u.%u.%u: соединение %lu мс, ответ «%s», %lu байт", to.ip[0], to.ip[1], to.ip[2], to.ip[3], took, reinterpret_cast<char*>(data), static_cast<unsigned long>(size));
  } else {
    snprintf(text, room, "нет соединения: %d, причина %lu", a.status, static_cast<unsigned long>(a.ret[0]));
  }
  ask(NET_CLOSE, s);
}

static void serve(uint32_t s) {
  uint8_t order[5];
  if (receive(s, order, sizeof order) != sizeof order) return;
  const uint32_t size = order[1] | order[2] << 8 | order[3] << 16 | static_cast<uint32_t>(order[4]) << 24;
  char text[256] = "готово";
  if (order[0] == 'R') {
    uint32_t at = 0, wrong = 0;
    while (at < size) {
      const Answer a = ask(NET_RECEIVE, s, patience, nullptr, 0, data, block);
      if (a.status != OS_OK || !a.ret[0]) break;
      for (uint32_t i = 0; i < a.ret[0]; ++i) wrong += data[i] != pattern(at + i);
      at += a.ret[0];
    }
    snprintf(text, sizeof text, "принято %lu, неверных %lu", static_cast<unsigned long>(at), static_cast<unsigned long>(wrong));
  } else if (order[0] == 'W') {
    for (uint32_t at = 0; at < size;) {
      const uint32_t part = size - at < block ? size - at : block;
      for (uint32_t i = 0; i < part; ++i) data[i] = pattern(at + i);
      const Answer a = ask(NET_SEND, s, patience, data, part);
      if (a.status != OS_OK || a.ret[0] != part) break;
      at += part;
    }
  } else {
    outside(text, sizeof text);
  }
  ask(NET_SEND, s, patience, text, strlen(text));
}

int main() {
  net = os_open("net");
  const uint32_t listener = ask(NET_OPEN, NET_TCP).ret[0];
  if (net < 0 || ask(NET_BIND, listener, 5001).status != OS_OK || ask(NET_LISTEN, listener, 2).status != OS_OK) return 1;
  for (;;) {
    net_address who;
    const Answer a = ask(NET_ACCEPT, listener, OS_FOREVER, nullptr, 0, &who, sizeof who);
    if (a.status != OS_OK) { os_sleep_ms(200); continue; }
    serve(a.ret[0]);
    ask(NET_CLOSE, a.ret[0]);
  }
}
