// Проверка службы net на самой плате. Сеть — модель на ПК (netboard.py), кадры идут по кабелю USB через мост wire.
#include <cstdio>
#include <cstdlib>
#include <initializer_list>
#include "clock.h"
#include "net.h"
#include "os.h"
#include "wifi.h"

static int good, bad, net;

static void check(bool ok, const char* what, long got = 0) {
  ++(ok ? good : bad);
  if (ok) os_print(OS_LOG_INFO, "OK      %s", what);
  else os_print(OS_LOG_ERROR, "ОШИБКА  %s (получено %ld)", what, got);
}

struct Answer { int status; uint32_t ret[4]; uint32_t size; };
static Answer ask(uint32_t code, uint32_t a = 0, uint32_t b = 0, uint32_t c = 0, const void* in = nullptr, uint32_t in_size = 0, void* out = nullptr, uint32_t out_size = 0) {
  os_call call = {};
  call.code = code;
  call.arg[0] = a; call.arg[1] = b; call.arg[2] = c;
  call.in = in; call.in_size = in_size;
  call.out = out; call.out_size = out_size;
  call.timeout_ms = OS_FOREVER;
  Answer answer;
  answer.status = os_do_call(net, &call);
  memcpy(answer.ret, call.ret, sizeof answer.ret);
  answer.size = call.out_done;
  return answer;
}
static net_address address(int a, int b, int c, int d, uint16_t port) {
  net_address to = {};
  to.ip[0] = a; to.ip[1] = b; to.ip[2] = c; to.ip[3] = d;
  to.port = port;
  to.family = 4;
  return to;
}
static uint32_t open_socket(uint32_t kind = NET_TCP) { return ask(NET_OPEN, kind).ret[0]; }

constexpr uint32_t block = 64 * 1024;
static uint8_t out[block], in[block];
static uint8_t pattern(uint32_t at) { return static_cast<uint8_t>(at * 7 + (at >> 8) * 13 + (at >> 16)); }

struct Stream { uint32_t socket, size; bool good; };
static void send_stream(void* argument) {
  Stream& s = *static_cast<Stream*>(argument);
  s.good = true;
  for (uint32_t at = 0; at < s.size && s.good; ) {
    const uint32_t part = s.size - at < block ? s.size - at : block;
    for (uint32_t i = 0; i < part; ++i) out[i] = pattern(at + i);
    const Answer a = ask(NET_SEND, s.socket, OS_FOREVER, 0, out, part);
    s.good = a.status == OS_OK && a.ret[0] == part;
    at += part;
  }
}
static bool take_stream(uint32_t socket, uint32_t size) {
  for (uint32_t at = 0; at < size; ) {
    const Answer a = ask(NET_RECEIVE, socket, 20000, 0, nullptr, 0, in, size - at < block ? size - at : block);
    if (a.status != OS_OK || !a.ret[0]) return false;
    for (uint32_t i = 0; i < a.ret[0]; ++i) if (in[i] != pattern(at + i)) return false;
    at += a.ret[0];
  }
  return true;
}
// Отправить и принять одновременно; вернуть скорость в КБ/с, 0 — не дошло или испортилось.
static uint32_t transfer(uint32_t from, uint32_t to, uint32_t size) {
  Stream stream = {from, size, false};
  os_thread thread;
  const uint64_t start = os_clock_us();
  if (os_thread_start(&thread, send_stream, &stream, 8192, 5) < 0) return 0;
  const bool taken = take_stream(to, size);
  if (!taken) ask(NET_CLOSE, from);
  os_join(&thread, OS_FOREVER);
  return taken && stream.good ? static_cast<uint32_t>(uint64_t(size) * 1000 / (os_clock_us() - start) * 1000 / 1024) : 0;
}

static void check_loopback() {
  const uint32_t listener = open_socket(), client = open_socket();
  ask(NET_BIND, listener, 9000);
  Answer a = ask(NET_LISTEN, listener, 4);
  check(a.status == OS_OK, "слушать порт", a.status);
  const net_address here = address(127, 0, 0, 1, 9000);
  a = ask(NET_CONNECT, client, 5000, 0, &here, sizeof here);
  check(a.status == OS_OK, "соединиться с собой через 127.0.0.1", a.status);
  net_address who;
  a = ask(NET_ACCEPT, listener, 5000, 0, nullptr, 0, &who, sizeof who);
  check(a.status == OS_OK && who.ip[0] == 127, "принять соединение", a.status);
  const uint32_t server = a.ret[0], speed = transfer(client, server, 8 << 20);
  check(speed > 0, "8 МБ через TCP без искажений", speed);
  os_print(OS_LOG_INFO, "        TCP внутри платы: %lu КБ/с", static_cast<unsigned long>(speed));
  ask(NET_FINISH, client);
  a = ask(NET_RECEIVE, server, 5000, 0, nullptr, 0, in, 10);
  check(a.status == OS_OK && !a.ret[0], "конец потока виден", a.ret[0]);
  for (const uint32_t s : {client, server, listener}) ask(NET_CLOSE, s);
  // Сто коротких вызовов туда и обратно — это цена одного обмена со службой.
  const uint32_t one = open_socket(NET_UDP), two = open_socket(NET_UDP);
  ask(NET_BIND, two, 9001);
  const net_address there = address(127, 0, 0, 1, 9001);
  ask(NET_CONNECT, one, 0, 0, &there, sizeof there);
  const uint64_t start = os_clock_us();
  int came = 0;
  for (int i = 0; i < 100; ++i) {
    ask(NET_SEND, one, 0, 0, &i, sizeof i);
    a = ask(NET_RECEIVE, two, 1000, 0, nullptr, 0, in, block);
    came += a.status == OS_OK && a.ret[0] == sizeof i && !memcmp(in, &i, sizeof i);
  }
  check(came == 100, "сто посылок UDP", came);
  os_print(OS_LOG_INFO, "        посылка UDP туда: %lu мкс", static_cast<unsigned long>((os_clock_us() - start) / 100));
  ask(NET_CLOSE, one);
  ask(NET_CLOSE, two);
}

static void check_world() {
  net_info info = {};
  for (int i = 0; i < 100 && !(info.flags & NET_ONLINE); ++i) { ask(NET_INFO, 0, 0, 0, nullptr, 0, &info, sizeof info); os_sleep_ms(100); }
  check(info.flags & NET_ONLINE && info.address[0] == 10 && info.address[3] == 77, "адрес выдала сеть", info.address[3]);
  net_address found = {};
  Answer a = ask(NET_FIND, 10000, 0, 0, "example.org", 11, &found, sizeof found);
  check(a.status == OS_OK && found.ip[0] == 93, "адрес по имени", a.status);
  const net_address closed = address(10, 0, 0, 5, 81), echo = address(93, 184, 216, 34, 7);
  uint32_t s = open_socket();
  a = ask(NET_CONNECT, s, 10000, 0, &closed, sizeof closed);
  check(a.status == OS_E_IO && a.ret[0] == NET_E_REFUSED, "порт закрыт — отказ", a.status);
  ask(NET_CLOSE, s);
  s = open_socket();
  a = ask(NET_CONNECT, s, 10000, 0, &echo, sizeof echo);
  check(a.status == OS_OK, "соединиться с миром", a.status);
  const uint32_t speed = transfer(s, s, 400000);
  check(speed > 0, "400 КБ в мир и обратно без искажений", speed);
  os_print(OS_LOG_INFO, "        через кабель USB туда и обратно: %lu КБ/с", static_cast<unsigned long>(speed));
  ask(NET_CLOSE, s);
  // Попросить мир прийти к нам.
  const uint32_t listener = open_socket(), udp = open_socket(NET_UDP);
  ask(NET_BIND, listener, 8080);
  ask(NET_LISTEN, listener, 2);
  uint8_t request[sizeof(net_address) + 4];
  const net_address to = address(10, 0, 0, 5, 7000);
  memcpy(request, &to, sizeof to);
  memcpy(request + sizeof to, "come", 4);
  a = ask(NET_SEND_TO, udp, 0, 0, request, sizeof request);
  check(a.status == OS_OK, "посылка UDP в мир", a.status);
  net_address who = {};
  a = ask(NET_ACCEPT, listener, 10000, 0, nullptr, 0, &who, sizeof who);
  check(a.status == OS_OK && who.ip[3] == 5, "мир пришёл к нам", a.status);
  s = a.ret[0];
  check(take_stream(s, 200000), "200 КБ от него без искажений");
  a = ask(NET_RECEIVE, s, 5000, 0, nullptr, 0, in, 10);
  check(a.status == OS_OK && !a.ret[0], "он закончил", a.status);
  for (const uint32_t x : {s, listener, udp}) ask(NET_CLOSE, x);
}

static void check_time() {
  const int clock_service = os_open("clock");
  os_call c = {};
  for (int i = 0; i < 100 && c.ret[3] != CLOCK_FROM_NETWORK; ++i) {
    c.code = CLOCK_GET;
    c.timeout_ms = OS_FOREVER;
    os_do_call(clock_service, &c);
    os_sleep_ms(100);
  }
  check(c.ret[3] == CLOCK_FROM_NETWORK && c.ret[0] >= 1900000000 && c.ret[0] < 1900000300, "время взято из сети", c.ret[0]);
}

static void check_air() {  // радио работает вместе с проводом
  const int wifi = os_open("wifi");
  if (wifi < 0) return;
  static wifi_network seen[64];
  os_call c = {};
  c.code = WIFI_SCAN;
  c.out = seen; c.out_size = sizeof seen;
  c.timeout_ms = 20000;
  const int status = os_do_call(wifi, &c);
  check(status == OS_OK, "эфир прослушан", status);
  os_print(OS_LOG_INFO, "        сетей слышно: %lu", static_cast<unsigned long>(c.ret[0]));
  c = {};
  c.code = WIFI_JOIN;
  c.in = "no such network here\0password"; c.in_size = 29;
  c.timeout_ms = OS_FOREVER;
  if (os_do_call(wifi, &c) == OS_E_DENIED) check(true, "без права wifi сеть не сменить");
  else check(false, "без права wifi сеть не сменить");
}

int main() {
  net = os_open("net");
  if (net < 0) return 1;
  os_print(OS_LOG_INFO, "=== СЕТЬ");
  check_loopback();
  check_world();
  check_time();
  check_air();
  os_module_info m;
  for (int i = 0; os_module(i, &m) == OS_OK; ++i)
    if (m.pages) os_print(OS_LOG_INFO, "        %-9s запусков %lu, память %lu КБ, потоков %lu, стек ядра цел на %lu", m.name, m.starts, m.pages * 4, m.threads, m.stack_left);
  os_memory_info memory;
  os_memory(&memory);
  os_print(OS_LOG_INFO, "        свободно: программам %lu КБ, ядру %lu КБ, из них быстрой %lu КБ", memory.pages_free * 4, (memory.kernel_free + memory.kernel_internal_free) / 1024, memory.kernel_internal_free / 1024);
  os_print(OS_LOG_INFO, "=== DONE: верно %d, ошибок %d", good, bad);
  return bad;
}
