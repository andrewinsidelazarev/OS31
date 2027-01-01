#include "links.hpp"
#include <cstdio>
#include <cstdlib>
#include "link.h"
#include "lwip/dhcp.h"
#include "lwip/dns.h"
#include "lwip/etharp.h"
#include "lwip/netif.h"
#include "lwip/pbuf.h"
#include "lwip/priv/tcp_priv.h"
#include "lwip/prot/dhcp.h"
#include "lwip/sys.h"
#include "netif/ethernet.h"
#include "os.h"
#include "release.h"
#include "settings.h"

namespace {

constexpr uint32_t queue_size = 2 * LINK_BATCH, retry_time = 10;

struct Address { ip4_addr_t ip, mask, gateway, dns[2]; };

struct Link {
  const char* interface_name;             // link.wifi
  const char* key;                        // начало его настроек: net.wifi.
  int handle, port;
  netif card;
  bool present, up, more;                 // more — есть непринятые кадры
  bool full, starved;                     // адаптер занят, ждём LINK_ROOM; TCP из-за этого остановился
  uint32_t full_at;
  bool fixed;                             // адрес задан настройками
  bool bound;                             // адрес подтверждён сервером DHCP
  Address address;
  uint8_t* queue;                         // пачка на отправку
  uint32_t queued;
  uint32_t received, sent, dropped;
};
// Провод первым: есть и он, и радио, — главным будет он.
Link links[] = {{"link.wire", "net.wire."}, {"link.wifi", "net.wifi."}};

int settings_handle;
constexpr char usual_name[] = OS_HOST;
char host_name[33];
bool changed;

int ask(Link& link, uint32_t code, const void* in, uint32_t in_size, void* out, uint32_t out_size, os_call& call, int pass = 0) {
  call = {};
  call.code = code;
  call.in = in; call.in_size = in_size;
  call.out = out; call.out_size = out_size;
  call.pass = pass;
  call.timeout_ms = 15000;                // столько может запускаться сам адаптер
  return os_do_call(link.handle, &call);
}

// ---- Отправка ----

void flush(Link& link) {
  while (link.queued) {
    // Отдаём целыми кадрами, не больше пачки за раз.
    uint32_t size = 0, count = 0;
    while (size < link.queued) {
      const uint32_t next = size + ((link.queue[size] | link.queue[size + 1] << 8) + 2 + 3 & ~3u);
      if (next > LINK_BATCH) break;
      size = next;
      ++count;
    }
    os_call call;
    const int status = ask(link, LINK_SEND, link.queue, size, nullptr, 0, call);
    const uint32_t taken = status == OS_OK ? call.ret[0] : count;  // отказ — кадры пропали: их пришлют заново
    if (status == OS_OK) link.sent += taken; else link.dropped += count;
    uint32_t gone = 0;
    for (uint32_t i = 0; i < taken && gone < size; ++i) gone += (link.queue[gone] | link.queue[gone + 1] << 8) + 2 + 3 & ~3u;
    link.queued -= gone;
    memmove(link.queue, link.queue + gone, link.queued);
    link.full = taken < count;
    link.full_at = sys_now();
    if (link.full) return;
  }
}

// lwIP отдаёт кадр: он ждёт в очереди до конца круга, чтобы уйти вместе с остальными.
err_t output(netif* card, pbuf* frame) {
  Link& link = *static_cast<Link*>(card->state);
  const uint32_t size = frame->tot_len, record = size + 3 & ~3u;
  if (size > LINK_RECORD) return ERR_BUF;
  if (link.queued + record > queue_size) {
    if (!link.full) flush(link);
    if (link.queued + record > queue_size) { link.starved = true; return ERR_MEM; }
  }
  uint8_t* const to = link.queue + link.queued;
  pbuf_copy_partial(frame, to, frame->tot_len, 0);
  to[0] = static_cast<uint8_t>(size - 2);  // два байта выравнивания lwIP — место для длины
  to[1] = static_cast<uint8_t>((size - 2) >> 8);
  link.queued += record;
  return ERR_OK;
}

// ---- Приём ----

void take(Link& link) {
  alignas(16) static uint8_t batch[LINK_BATCH];
  os_call call;
  if (ask(link, LINK_TAKE, nullptr, 0, batch, sizeof batch, call) != OS_OK || !call.ret[0]) { link.more = false; return; }
  for (uint32_t at = 0; at + 2 < call.out_done;) {
    const uint32_t size = (batch[at] | batch[at + 1] << 8) + 2;
    if (at + size > call.out_done) break;
    pbuf* const frame = size <= LINK_RECORD ? pbuf_alloc(PBUF_RAW, size, PBUF_RAM) : nullptr;
    ++link.received;
    if (frame) memcpy(frame->payload, batch + at, size);
    if (!frame || link.card.input(frame, &link.card) != ERR_OK) {
      ++link.dropped;
      if (frame) pbuf_free(frame);
    }
    at += size + 3 & ~3u;
  }
}

// ---- Адреса ----

bool read_address(const char* text, ip4_addr_t* address) {
  ip4_addr_t value;
  if (!*text || !ip4addr_aton(text, &value)) return false;
  *address = value;
  return true;
}
// net.wifi.address = 192.168.1.50/24, net.wifi.gateway = 192.168.1.1, net.wifi.dns = 192.168.1.1 8.8.8.8
bool read_fixed(const Link& link, Address& to) {
  char key[40], value[64];
  to = {};
  snprintf(key, sizeof key, "%saddress", link.key);
  read_setting(key, value, sizeof value);
  char* const slash = strchr(value, '/');
  const int bits = slash ? atoi(slash + 1) : 24;
  if (slash) *slash = 0;
  if (!read_address(value, &to.ip) || bits < 1 || bits > 30) return false;
  to.mask.addr = lwip_htonl(0xFFFFFFFFu << (32 - bits));
  snprintf(key, sizeof key, "%sgateway", link.key);
  read_setting(key, value, sizeof value);
  read_address(value, &to.gateway);
  snprintf(key, sizeof key, "%sdns", link.key);
  read_setting(key, value, sizeof value);
  char* const second = strchr(value, ' ');
  if (second) { *second = 0; read_address(second + 1, &to.dns[1]); }
  read_address(value, &to.dns[0]);
  return true;
}

void configure(Link& link) {
  Address address;
  const bool fixed = read_fixed(link, address);
  if (fixed == link.fixed && (!fixed || !memcmp(&address, &link.address, sizeof address))) return;
  link.fixed = fixed;
  link.address = address;
  if (fixed) {
    dhcp_release_and_stop(&link.card);
    netif_set_addr(&link.card, &address.ip, &address.mask, &address.gateway);
  } else {
    netif_set_addr(&link.card, IP4_ADDR_ANY4, IP4_ADDR_ANY4, IP4_ADDR_ANY4);
    if (link.up) dhcp_start(&link.card);
  }
  changed = true;
}

bool online(const Link& link) { return link.present && link.up && !ip4_addr_isany_val(*netif_ip4_addr(&link.card)); }

// Главный адаптер — первый работающий: через него идёт всё, что не в местной сети, и его серверы имён — наши.
void choose_main() {
  for (Link& link : links) {
    if (!online(link)) continue;
    netif_set_default(&link.card);
    for (int i = 0; i < DNS_MAX_SERVERS; ++i) {
      const ip_addr_t server = link.address.dns[i];
      dns_setserver(i, &server);
    }
    return;
  }
  netif_set_default(nullptr);
}

// Серверы имён от DHCP lwIP пишет в таблицу, общую для всех адаптеров. Запомнить их за тем, кому они пришли.
void keep_servers(Link& link) {
  if (!link.fixed) for (int i = 0; i < DNS_MAX_SERVERS; ++i) link.address.dns[i] = *dns_getserver(i);
  changed = true;
}
// Сервер DHCP подтвердил адрес, а адрес прежний: о таком lwIP не говорит. Сеть же могла стать другой, и серверы имён в ней — свои.
void notice_lease(Link& link) {
  const dhcp* const lease = netif_dhcp_data(&link.card);
  const bool bound = lease && lease->state == DHCP_STATE_BOUND;
  if (bound && !link.bound) keep_servers(link);
  link.bound = bound;
}
// lwIP зовёт при каждой перемене адреса. Серверы имён от DHCP к этому времени уже записаны в общую таблицу.
void on_address(netif* card) {
  Link& link = *static_cast<Link*>(card->state);
  keep_servers(link);
  if (!online(link)) return;
  char text[IP4ADDR_STRLEN_MAX];
  os_print(OS_LOG_INFO, "%s: address %s", link.interface_name, ip4addr_ntoa_r(netif_ip4_addr(card), text, sizeof text));
}

err_t setup(netif* card) {
  card->name[0] = 'e';
  card->name[1] = 'n';
  card->mtu = 1500;
  card->hwaddr_len = 6;
  card->flags = NETIF_FLAG_BROADCAST | NETIF_FLAG_ETHARP | NETIF_FLAG_ETHERNET | NETIF_FLAG_IGMP;  // IGMP — группы: lwipopts.h
  card->output = etharp_output;
  card->linkoutput = output;
  return ERR_OK;
}

void set_link(Link& link, bool up) {
  if (up == link.up) return;
  link.up = up;
  changed = true;
  if (!up) {                              // адрес и соединения живут: связь может вернуться через секунду
    link.queued = 0;
    link.full = false;
    netif_set_link_down(&link.card);
    return;
  }
  netif_set_link_up(&link.card);          // DHCP, если адрес уже был, спросит, можно ли его оставить
  if (!link.fixed && !netif_dhcp_data(&link.card)) dhcp_start(&link.card);
}

}  // namespace

void read_setting(const char* key, char* value, uint32_t size) {
  memset(value, 0, size);
  os_call call = {};
  call.code = SETTINGS_GET;
  call.in = key; call.in_size = strlen(key);
  call.out = value; call.out_size = size - 1;
  call.timeout_ms = OS_FOREVER;
  while (os_do_call(settings_handle, &call) == OS_E_RESTARTED) {}
}
void links_begin(int settings) {
  settings_handle = settings;
  strcpy(host_name, usual_name);
  for (Link& link : links) {
    link.handle = os_open(link.interface_name);
    if (link.handle < 0) continue;        // такого адаптера в этой ОС нет
    link.port = os_port();
    link.queue = static_cast<uint8_t*>(malloc(queue_size));
    os_call call;
    uint8_t mac[6];
    if (link.port < 0 || !link.queue || ask(link, LINK_WATCH, nullptr, 0, nullptr, 0, call, link.port) != OS_OK ||
        ask(link, LINK_INFO, nullptr, 0, mac, sizeof mac, call) != OS_OK) {
      os_print(OS_LOG_WARNING, "%s does not work", link.interface_name);
      continue;
    }
    const bool up = call.ret[0] & LINK_UP;
    netif_add_noaddr(&link.card, &link, setup, ethernet_input);
    memcpy(link.card.hwaddr, mac, sizeof mac);
    netif_set_hostname(&link.card, host_name);
    netif_set_status_callback(&link.card, on_address);
    netif_set_up(&link.card);
    link.present = link.more = true;
    configure(link);
    set_link(link, up);
  }
}

void links_configure() {
  char name[sizeof host_name];
  read_setting("net.name", name, sizeof name);
  strcpy(host_name, *name ? name : usual_name);    // настройку убрали — имя снова обычное
  for (Link& link : links) if (link.present) configure(link);
}

bool links_event(int port, uint32_t code, uint32_t arg) {
  for (Link& link : links) {
    if (!link.present || link.port != port) continue;
    if (code == LINK_FRAMES) link.more = true;
    else if (code == LINK_ROOM) link.full = false;
    else if (code == LINK_CHANGED) set_link(link, arg & LINK_UP);
    return true;
  }
  return false;
}

bool links_take() {
  bool more = false;
  for (Link& link : links) {
    if (link.more) take(link);
    if (link.present) notice_lease(link);
    more |= link.more;
  }
  if (changed) choose_main();
  return more;
}

void links_flush() {
  for (Link& link : links) {
    if (link.full && sys_now() - link.full_at < retry_time) continue;  // событие LINK_ROOM снимет и этот запрет
    flush(link);
    if (link.full || !link.starved) continue;
    link.starved = false;
    tcp_txnow();                          // TCP ждал места: пусть продолжает
    flush(link);
  }
}
uint32_t links_wait() {
  for (const Link& link : links) if (link.full) return retry_time;
  return OS_FOREVER;
}

bool links_online() {
  for (const Link& link : links) if (online(link)) return true;
  return false;
}
bool links_near(const ip_addr_t& address) {
  if (ip_addr_isloopback(&address)) return true;
  for (const Link& link : links) if (online(link) && ip4_addr_net_eq(&address, netif_ip4_addr(&link.card), netif_ip4_netmask(&link.card))) return true;
  return false;
}
// Соседи по нашей сети. Маску адаптеру называет сервер DHCP; назови он слишком короткую, соседями стал бы целый интернет, а им разрешено больше.
bool links_beside(const ip_addr_t& address) {
  for (const Link& link : links) {
    if (!online(link) || lwip_ntohl(ip4_addr_get_u32(netif_ip4_netmask(&link.card))) < 0xFFFF0000) continue;
    if (ip4_addr_net_eq(&address, netif_ip4_addr(&link.card), netif_ip4_netmask(&link.card))) return true;
  }
  return false;
}
bool links_reach(const ip_addr_t& address) {
  if (links_near(address)) return true;
  return netif_default && !ip4_addr_isany_val(*netif_ip4_gw(netif_default));
}
bool links_changed() {
  const bool was = changed;
  changed = false;
  return was;
}
bool links_have_dns() { return !ip_addr_isany(dns_getserver(0)); }

bool links_info(uint32_t index, net_info& info) {
  for (const Link& link : links) {
    if (!link.present || index--) continue;
    info = {};
    strcpy(info.link, link.interface_name);
    strcpy(info.name, host_name);
    memcpy(info.mac, link.card.hwaddr, sizeof info.mac);
    info.flags = (online(link) ? NET_ONLINE : 0) | (link.up ? NET_LINK : 0) | (netif_default == &link.card ? NET_MAIN : 0) | (link.fixed ? 0 : NET_AUTOMATIC);
    memcpy(info.address, netif_ip4_addr(&link.card), 4);
    memcpy(info.mask, netif_ip4_netmask(&link.card), 4);
    memcpy(info.gateway, netif_ip4_gw(&link.card), 4);
    memcpy(info.dns, &link.address.dns[0], 4);
    memcpy(info.dns_second, &link.address.dns[1], 4);
    info.received = link.received;
    info.sent = link.sent;
    info.dropped = link.dropped;
    return true;
  }
  return false;
}
