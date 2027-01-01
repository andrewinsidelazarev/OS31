#include "firewall.hpp"
#include <cctype>
#include <cstdlib>
#include <cstring>
#include "links.hpp"
#include "lwip/icmp.h"
#include "lwip/ip4.h"
#include "lwip/prot/tcp.h"
#include "lwip/udp.h"
#include "os.h"
#include "proxy.hpp"
#include "settings.h"

extern "C" uint32_t sys_now();

namespace {

constexpr char prefix[] = "net.access.";

struct Rule { char client[OS_NAME_SIZE]; uint8_t access; };
Rule* rules;
uint32_t rule_count;

// Кого не пустили. У программы одна запись: стучаться она может сто раз в секунду, а новость одна.
constexpr uint32_t block_limit = 16;
constexpr uint32_t calm = 60000;          // столько программа не просилась — значит, это уже новая попытка: счёт сначала, мс
constexpr uint32_t pace = 1000;           // чаще подписчиков о той же программе не будим, мс
// Говорить ли о ней человеку, решает подписчик — оболочка: только она знает, что уже сказано и что программу запустили заново. Поэтому каждую
// попытку она узнаёт, самое позднее через pace.
struct Block { net_block tale; uint32_t last, told; bool news; } blocks[block_limit];

template <size_t size> void copy_text(char (&to)[size], const char* from) {
  size_t at = 0;
  for (; at + 1 < size && from[at]; ++at) to[at] = from[at];
  to[at] = 0;
}

// В ключах настроек нет больших букв, а в именах программ они бывают: «Radio» записана как «.radio». Точек в именах не
// бывает, поэтому двух программ с одним ключом нет.
void name_from(const char* key, char (&name)[OS_NAME_SIZE]) {
  size_t at = 0;
  for (; *key && at + 1 < sizeof name; ++key) {
    if (*key == '.' && key[1]) name[at++] = static_cast<char>(toupper(static_cast<uint8_t>(*++key)));
    else name[at++] = *key;
  }
  name[at] = 0;
}

// Настройка по счёту: ключ, нуль, значение. Ответ службы настроек как есть; OS_E_NOT_FOUND — больше нет.
int setting(int settings, uint32_t index, char* text, uint32_t size) {
  os_call call;
  int status;
  do {
    call = {};
    call.code = SETTINGS_LIST;
    call.arg[0] = index;
    call.in = prefix;
    call.in_size = sizeof prefix;
    call.out = text;
    call.out_size = size;
    call.timeout_ms = OS_FOREVER;
    status = os_do_call(settings, &call);
  } while (status == OS_E_RESTARTED);
  return status;
}

}  // namespace

void firewall_configure(int settings) {
  static char text[SETTINGS_KEY_SIZE + SETTINGS_VALUE_SIZE + 1];
  static bool known;                      // правила уже прочитаны хотя бы раз
  Rule* found = nullptr;
  uint32_t count = 0;
  for (uint32_t index = 0;; ++index) {
    memset(text, 0, sizeof text);         // за значением всегда будет нуль
    const int status = setting(settings, index, text, sizeof text - 1);
    if (status == OS_E_NOT_FOUND) break;
    if (status != OS_OK) {                // прочитали не всё: оставить прежние правила. Без правил работать нельзя — ядро запустит службу заново
      if (!known) abort();
      free(found);
      return;
    }
    const char* const value = text + strlen(text) + 1;
    if (!strcmp(value, "internet")) continue;
    Rule* const more = static_cast<Rule*>(realloc(found, (count + 1) * sizeof(Rule)));
    if (!more) abort();
    found = more;
    Rule& rule = found[count++];
    rule = {};
    name_from(text + sizeof prefix - 1, rule.client);
    // Слово, которого мы не знаем, — запрет: лишнего лучше не разрешить.
    rule.access = strcmp(value, "home") ? NET_ACCESS_NONE : NET_ACCESS_HOME;
  }
  known = true;
  free(rules);
  rules = found;
  rule_count = count;
  // Человек решил иначе — прежний отказ больше не новость, а следующий станет ею снова.
  for (Block& block : blocks) if (block.tale.client[0] && firewall_access(block.tale.client) >= block.tale.wanted) block = {};
}

uint8_t firewall_access(const char* client) {
  for (uint32_t i = 0; i < rule_count; ++i) if (!strncmp(rules[i].client, client, sizeof rules[i].client)) return rules[i].access;
  return NET_ACCESS_ALL;
}

// Своя сеть — та, где стоят наши адаптеры. К ней же относим адреса, отданные домам и предприятиям (RFC 1918): роутеры
// интернета их не передают, так что дальше дома такая посылка не уйдёт, а дома сетей бывает и две.
bool firewall_home(const ip_addr_t& address) {
  const uint32_t ip = lwip_ntohl(ip4_addr_get_u32(&address));
  return ip >> 24 == 127 || ip >> 24 == 10 || ip >> 20 == 0xAC1 || ip >> 16 == 0xC0A8 || ip >> 16 == 0xA9FE  // мы сами, 10.*, 172.16–31.*, …
         || ip >> 28 == 14 || ip == 0xFFFFFFFF                                              // группы и «всем в этой сети»
         || links_beside(address);
}

// Дома стоят и такие, кто передаст сказанное дальше: сервер имён в роутере (порт 53) и прокси. Говорить с ними — значит говорить с
// интернетом: в вопросе об имени можно вынести из дома что угодно.
uint8_t firewall_wanted(const ip_addr_t& address, uint16_t port) {
  return firewall_home(address) && port != 53 && !proxy_is(address, port) ? NET_ACCESS_HOME : NET_ACCESS_ALL;
}

// Имена, которые бывают только дома. Об остальных программе «только домашняя сеть» и спрашивать незачем: вопрос ушёл бы в интернет.
uint8_t firewall_wanted(const char* host) {
  ip_addr_t ip;
  if (ip4addr_aton(host, &ip)) return firewall_wanted(ip, 0);
  size_t length = strlen(host);
  if (length && host[length - 1] == '.') --length;
  if (!memchr(host, '.', length)) return NET_ACCESS_HOME;  // «nas», «localhost»
  static const char* const endings[] = {".local", ".lan", ".home", ".home.arpa", ".internal", ".localdomain", ".fritz.box"};
  for (const char* ending : endings) {
    size_t left = strlen(ending);
    if (length <= left) continue;
    const char* const end = host + length;
    for (; left && tolower(static_cast<uint8_t>(end[-static_cast<int>(left)])) == ending[strlen(ending) - left]; --left) {}
    if (!left) return NET_ACCESS_HOME;
  }
  return NET_ACCESS_ALL;
}

// Первая посылка чужого разговора: просьба TCP о соединении, «эхо» или UDP на порт, который никто не занял. Молчим, будто нас нет.
// Просьбу могли разрезать на куски так, что здесь её не узнать, поэтому собеседника ещё раз проверяет on_accept. А UDP на занятый порт
// разбирает on_datagram: только сокет знает, писал ли он этому адресу.
bool firewall_stranger(const pbuf* packet) {
  ip_hdr ip;
  if (pbuf_copy_partial(packet, &ip, sizeof ip, 0) != sizeof ip || IPH_V(&ip) != 4 || (IPH_OFFSET(&ip) & PP_HTONS(IP_OFFMASK))) return false;
  ip_addr_t from;
  ip4_addr_copy(from, ip.src);
  if (firewall_home(from)) return false;
  const uint16_t at = IPH_HL_BYTES(&ip);
  if (IPH_PROTO(&ip) == IP_PROTO_ICMP) return pbuf_try_get_at(packet, at) == ICMP_ECHO;
  if (IPH_PROTO(&ip) == IP_PROTO_UDP) {
    const int port = pbuf_try_get_at(packet, at + 2) << 8 | pbuf_try_get_at(packet, at + 3);
    for (const udp_pcb* pcb = udp_pcbs; pcb; pcb = pcb->next) if (pcb->local_port == port) return false;
    return true;
  }
  if (IPH_PROTO(&ip) != IP_PROTO_TCP) return false;
  const int flags = pbuf_try_get_at(packet, at + 13);
  return flags >= 0 && (flags & (TCP_SYN | TCP_ACK)) == TCP_SYN;
}

void firewall_note(const char* client, uint8_t wanted, const char* host, const net_address* to) {
  const uint32_t now = sys_now();
  Block *mine = nullptr, *oldest = &blocks[0];
  for (Block& block : blocks) {
    if (!strncmp(block.tale.client, client, sizeof block.tale.client)) mine = &block;
    if (!block.tale.client[0]) { if (oldest->tale.client[0]) oldest = &block; }
    else if (oldest->tale.client[0] && now - block.last > now - oldest->last) oldest = &block;
  }
  const bool again = mine && now - mine->last < calm && mine->tale.wanted == wanted;
  if (!mine) mine = oldest;
  if (!again) {
    *mine = {};
    copy_text(mine->tale.client, client);
    mine->told = now - pace;
    os_print(OS_LOG_INFO, "firewall: %s may not go to %s", mine->tale.client, wanted == NET_ACCESS_ALL ? "the Internet" : "the network");
  }
  mine->last = now;
  mine->news = true;
  mine->tale.wanted = wanted;
  ++mine->tale.times;
  copy_text(mine->tale.host, host);
  if (to) mine->tale.peer = *to;
}

bool firewall_block(uint32_t index, net_block& block) {
  for (const Block& one : blocks) {
    if (!one.tale.client[0] || index--) continue;
    block = one.tale;
    block.ms = sys_now() - one.last;
    return true;
  }
  return false;
}

bool firewall_news() {
  const uint32_t now = sys_now();
  bool yes = false;
  for (Block& block : blocks) if (block.news && now - block.told >= pace) { block.news = false; block.told = now; yes = true; }
  return yes;
}
uint32_t firewall_wait() {
  const uint32_t now = sys_now();
  uint32_t least = 0xFFFFFFFF;
  for (const Block& block : blocks) if (block.news) { const uint32_t passed = now - block.told, left = passed < pace ? pace - passed : 0; if (left < least) least = left; }
  return least;
}
