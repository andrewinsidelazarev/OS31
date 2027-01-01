// Служба net: TCP/IP. Договор — в abi/net.h.
//
// Протоколы — lwIP (third_party/lwip). Работает она в этой защищённой службе: испорченный пакет из сети может уронить
// службу, но не ОС. Поток один, и круг у него такой: принять кадры → довести ожидания программ → отправить кадры →
// заснуть до вызова, события или срока.
#include "firewall.hpp"
#include "links.hpp"
#include "proxy.hpp"
#include "lwip/init.h"
#include "lwip/netif.h"
#include "lwip/sys.h"
#include "lwip/timeouts.h"
#include "net.h"
#include "os.h"
#include "settings.h"
#include "sockets.hpp"

// ---- Что lwIP просит у системы ----

extern "C" u32_t sys_now() { return static_cast<u32_t>(os_clock_us() / 1000); }
extern "C" uint32_t net_random() {
  uint32_t value;
  if (os_random(&value, sizeof value) < 0) abort();  // без случайных чисел соединения можно было бы подделать
  return value;
}
extern "C" void net_assert(const char* what, const char* file, int line) {
  os_print(OS_LOG_ERROR, "lwIP: %s (%s:%d)", what, file, line);
  abort();                                           // ядро запустит службу заново
}

// Первый номер соединения (RFC 6528): часы плюс хеш адресов с тайным ключом. Угадать его со стороны нельзя, а у
// новых соединений между теми же адресами он растёт. Хеш — SipHash-2-4.
static uint64_t turn(uint64_t x, int bits) { return x << bits | x >> (64 - bits); }
static uint64_t sip_hash(const uint64_t key[2], const uint8_t* data, size_t size) {
  uint64_t a = key[0] ^ 0x736F6D6570736575u, b = key[1] ^ 0x646F72616E646F6Du, c = key[0] ^ 0x6C7967656E657261u, d = key[1] ^ 0x7465646279746573u;
  const auto round = [&] {
    a += b; b = turn(b, 13) ^ a; a = turn(a, 32);
    c += d; d = turn(d, 16) ^ c;
    a += d; d = turn(d, 21) ^ a;
    c += b; b = turn(b, 17) ^ c; c = turn(c, 32);
  };
  for (size_t at = 0; at <= size; at += 8) {
    uint64_t word = 0;
    const size_t part = size - at < 8 ? size - at : 8;
    memcpy(&word, data + at, part);
    if (part < 8) word |= static_cast<uint64_t>(size) << 56;
    d ^= word; round(); round(); a ^= word;
  }
  c ^= 0xFF;
  for (int i = 0; i < 4; ++i) round();
  return a ^ b ^ c ^ d;
}
extern "C" u32_t net_first_number(const ip_addr_t* local, u16_t local_port, const ip_addr_t* remote, u16_t remote_port) {
  static uint64_t key[2];
  if (!key[0] && os_random(key, sizeof key) < 0) abort();
  uint8_t text[12];
  memcpy(text, local, 4);
  memcpy(text + 4, remote, 4);
  memcpy(text + 8, &local_port, 2);
  memcpy(text + 10, &remote_port, 2);
  return static_cast<u32_t>(sip_hash(key, text, sizeof text) + os_clock_us() / 4);
}

// ---- Главный круг ----

static void watch_settings(int settings, int port) {
  os_call call = {};
  call.code = SETTINGS_WATCH;
  call.in = "net."; call.in_size = 4;
  call.pass = port;
  call.timeout_ms = OS_FOREVER;
  while (os_do_call(settings, &call) == OS_E_RESTARTED) {}
}

static uint32_t least(uint32_t a, uint32_t b) { return a < b ? a : b; }

// Посылки самим себе (127.0.0.1 или свой адрес) lwIP держит в очереди до следующего круга.
static bool has_loopback() {
  netif* card;
  NETIF_FOREACH(card) if (card->loop_first) return true;
  return false;
}

int main() {
  const int settings = os_open("settings");
  // Порт новостей — раньше порта просьб: ядро отдаёт сначала то, что пришло в первый. Человек сменил правило и тут же запустил программу — её
  // первая просьба застанет уже новое правило.
  const int changes = os_port(), port = os_serve("net");
  if (settings < 0 || port < 0 || changes < 0) return 1;
  lwip_init();
  watch_settings(settings, changes);
  firewall_configure(settings);           // раньше, чем в сеть попросится первый
  links_begin(settings);
  proxy_configure();
  sockets_begin();
  links_configure();

  alignas(8) static uint8_t input[1024];
  for (;;) {
    sys_check_timeouts();
    netif_poll_all();
    const bool more = links_take();
    sockets_advance(links_changed(), links_online());
    links_flush();
    uint32_t wait = least(least(sys_timeouts_sleeptime(), sockets_wait()), links_wait());
    // Кадры ещё есть или программы этой же ОС говорят друг с другом через 127.0.0.1 — не спать.
    if (more || has_loopback()) wait = 0;
    os_request r;
    if (os_receive(0, &r, input, sizeof input, wait) < 0) continue;
    if (r.port == changes) {
      if (r.code == OS_CODE_DISCONNECT) watch_settings(settings, changes);  // служба настроек перезапустилась
      links_configure();
      proxy_configure();
      firewall_configure(settings);
      sockets_judge();
    }
    else if (r.port != port) links_event(r.port, r.code, r.arg[0]);
    else if (r.code == OS_CODE_DISCONNECT) sockets_forget(r.client);
    else sockets_call(r, input, r.in_size < sizeof input ? r.in_size : sizeof input);
  }
}
