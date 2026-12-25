// Программа с правом на сеть не должна отнять её у остальных. Враждебные программы (enemy/network.cpp) занимают соединения, набивают
// службу net непрочитанными данными, соединяются и закрывают без конца, а check в это время работает с сетью как обычно.
#include <initializer_list>
#include "check.hpp"
#include "net.h"

static int net;
static constexpr uint32_t block = 32 * 1024;
static uint8_t out[block], in[block];
static uint8_t pattern(uint32_t at) { return static_cast<uint8_t>(at * 7 + (at >> 8) * 13 + (at >> 16)); }

static int ask(uint32_t code, uint32_t a, uint32_t b, const void* data, uint32_t size, void* room, uint32_t room_size, uint32_t* ret) {
  os_call c = {};
  c.code = code;
  c.arg[0] = a; c.arg[1] = b;
  c.in = data; c.in_size = size;
  c.out = room; c.out_size = room_size;
  c.timeout_ms = OS_FOREVER;
  const int status = os_do_call(net, &c);
  if (ret) *ret = c.ret[0];
  return status;
}

struct Stream { uint32_t socket, size; bool good; };
static void send_stream(void* argument) {
  Stream& s = *static_cast<Stream*>(argument);
  s.good = true;
  for (uint32_t at = 0; at < s.size && s.good; ) {
    uint32_t sent = 0;
    for (uint32_t i = 0; i < block; ++i) out[i] = pattern(at + i);
    s.good = ask(NET_SEND, s.socket, 20000, out, block, nullptr, 0, &sent) == OS_OK;
    at += sent;
  }
}

struct Talk { int status; uint32_t speed; };       // КБ/с, 0 — не дошло или испортилось
static Talk talk(uint32_t size) {                 // соединиться с собой и передать size байтов
  uint32_t listener = 0, one = 0, two = 0;
  net_address here = {}, who;
  Talk result = {};
  const auto step = [&](int status) { return (result.status = status) == OS_OK; };
  if (step(ask(NET_OPEN, NET_TCP, 0, nullptr, 0, nullptr, 0, &listener)) && step(ask(NET_BIND, listener, 0, nullptr, 0, nullptr, 0, nullptr)) && step(ask(NET_LISTEN, listener, 4, nullptr, 0, nullptr, 0, nullptr)) &&
      step(ask(NET_ADDRESS, listener, 0, nullptr, 0, &here, sizeof here, nullptr)) && step(ask(NET_OPEN, NET_TCP, 0, nullptr, 0, nullptr, 0, &one))) {
    here.ip[0] = 127; here.ip[1] = here.ip[2] = 0; here.ip[3] = 1;
    if (step(ask(NET_CONNECT, one, 5000, &here, sizeof here, nullptr, 0, nullptr)) && step(ask(NET_ACCEPT, listener, 5000, nullptr, 0, &who, sizeof who, &two))) {
      Stream stream = {one, size, false};
      os_thread thread;
      const uint64_t start = os_clock_us();
      if (step(os_thread_start(&thread, send_stream, &stream, 8192, 5) < 0 ? OS_E_NO_MEMORY : OS_OK)) {
        uint32_t at = 0, got = 0;
        while (at < size && step(ask(NET_RECEIVE, two, 20000, nullptr, 0, in, block, &got)) && got) {
          for (uint32_t i = 0; i < got; ++i) if (in[i] != pattern(at + i)) { got = 0; break; }
          if (!got) break;
          at += got;
        }
        if (at != size) ask(NET_CLOSE, one, 0, nullptr, 0, nullptr, 0, nullptr);
        os_join(&thread, OS_FOREVER);
        if (at == size && stream.good) result.speed = static_cast<uint32_t>(uint64_t(size) * 1000 / (os_clock_us() - start) * 1000 / 1024);
      }
    }
  }
  for (const uint32_t s : {one, two, listener}) if (s) ask(NET_CLOSE, s, 0, nullptr, 0, nullptr, 0, nullptr);
  return result;
}

static uint32_t pages_of(const char* name) {      // сколько страниц по 4 КБ занимает служба
  os_module_info info;
  for (uint32_t i = 0; os_module(i, &info) == OS_OK; ++i) if (!strcmp(info.name, name)) return info.pages;
  return 0;
}

void check_network(int (*launch)(const char*, const char*), struct os_exit (*finish)(int, uint32_t, bool)) {
  static const char rights[] = "net net.listen";
  net = os_open("net");
  const Talk quiet = talk(4 << 20);
  os_memory_info memory, before;
  os_memory(&before);
  const uint32_t pages = pages_of("net") + pages_of("tls");
  check(quiet.speed > 0, "связь через 127.0.0.1", quiet.status);
  struct os_exit e = finish(launch("connect 300", rights), 8000, false);
  check(e.code == 24016, "одной программе — не больше 24 сокетов и 16 соединений TLS", e.code);

  static const char* const kinds[] = {"connect 9000", "fill 9000", "churn 9000", "connect 9000", "fill 9000", "churn 9000"};
  int children[6];
  for (int i = 0; i < 6; ++i) { children[i] = launch(kinds[i], rights); os_sleep_ms(250); }
  os_sleep_ms(1000);
  const Talk busy = talk(1 << 20);
  os_memory(&memory);
  const uint32_t net_busy = pages_of("net"), tls_busy = pages_of("tls");
  check(busy.speed > 0, "шесть программ берут всё, что дают, а сеть у остальных работает", busy.status);
  e = finish(launch("tls", rights), 8000, false);
  check(e.reason == OS_EXIT_NORMAL && e.code == OS_OK, "и защищённое соединение новой программе открывается", e.code);
  int taken[6];
  for (int i = 0; i < 6; ++i) taken[i] = finish(children[i], 12000, false).code;
  os_print(OS_LOG_INFO, "        связь внутри платы: %lu КБ/с, при шести враждебных — %lu; им досталось %d, %d, %d, %d, %d, %d", quiet.speed, busy.speed,
           taken[0], taken[1], taken[2], taken[3], taken[4], taken[5]);
  os_module_info info;
  for (uint32_t i = 0; os_module(i, &info) == OS_OK; ++i) {
    if (!strcmp(info.name, "net") || !strcmp(info.name, "tls")) check(info.starts == 1, "служба сети не упала", info.starts);
  }
  os_sleep_ms(1500);                               // закрытые соединения прощаются
  const uint32_t left = pages_of("net") + pages_of("tls");
  os_print(OS_LOG_INFO, "        страниц у net и tls: до %lu, под нападением %lu и %lu, после %lu; свободно было %lu, осталось %lu", pages, net_busy, tls_busy, left,
           before.pages_free, memory.pages_free);
  check(left < pages + 256, "память, которую у служб сети заняли чужие данные, вернулась", left);
  e = finish(launch("connect 300", rights), 8000, false);
  check(e.code == 24016, "после них всё снова свободно", e.code);
  os_close(net);
}
