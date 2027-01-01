#include "proxy.hpp"
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include "firewall.hpp"
#include "links.hpp"
#include "lwip/ip_addr.h"

namespace {

struct Proxy {
  bool on, socks;
  char host[DNS_MAX_NAME_LENGTH];
  uint16_t port;
  char user[128], password[128];
  char except[1025];                      // куда — напрямую: через пробел
  ip_addr_t address;                      // какой у него адрес; 0 — ещё не узнавали
} proxy;

char small(char c) { return c >= 'A' && c <= 'Z' ? c + 32 : c; }

// Подходит ли имя под образец. Звёздочка — сколько угодно любых знаков.
bool like(const char* name, const char* mask, const char* mask_end) {
  for (; mask < mask_end; ++name, ++mask) {
    if (*mask == '*') {
      for (;; ++name) {
        if (like(name, mask + 1, mask_end)) return true;
        if (!*name) return false;
      }
    }
    if (!*name || small(*name) != small(*mask)) return false;
  }
  return !*name;
}
// example.org — и сам сервер, и всё, что в нём: www.example.org.
bool named(const char* name, const char* mask, const char* mask_end) {
  if (like(name, mask, mask_end)) return true;
  for (const char* dot = strchr(name, '.'); dot; dot = strchr(dot + 1, '.')) if (like(dot + 1, mask, mask_end)) return true;
  return false;
}

// Имя и пароль в заголовке HTTP пишут знаками base64.
uint32_t base64(const uint8_t* data, uint32_t size, char* out) {
  static const char signs[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  uint32_t at = 0;
  for (uint32_t i = 0; i < size; i += 3) {
    const uint32_t left = size - i, three = data[i] << 16 | (left > 1 ? data[i + 1] << 8 : 0) | (left > 2 ? data[i + 2] : 0);
    out[at++] = signs[three >> 18];
    out[at++] = signs[three >> 12 & 63];
    out[at++] = left > 1 ? signs[three >> 6 & 63] : '=';
    out[at++] = left > 2 ? signs[three & 63] : '=';
  }
  return at;
}

Told no(uint32_t code, uint32_t& why) { why = code; return Told::No; }

// ---- HTTP ----

Told take_http(Tunnel& t, uint8_t byte, uint32_t& why) {
  if (t.count < 12) t.line[t.count] = byte;
  if (++t.count > 16384) return no(502, why);  // это не ответ прокси
  if (byte == '\r') return Told::More;
  if (byte != '\n') { ++t.blank; return Told::More; }
  if (t.blank) { t.blank = 0; return Told::More; }  // строка кончилась; ответ кончается пустой
  const char* const text = reinterpret_cast<const char*>(t.line);
  const uint32_t code = t.count >= 12 && !strncmp(text, "HTTP/1.", 7) && text[8] == ' ' ? strtoul(text + 9, nullptr, 10) % 1000 : 0;
  return code >= 200 && code < 300 ? Told::Open : no(code ? code : 502, why);
}

// ---- SOCKS ----

enum { Methods, Password, Way };          // чего ждём: какой вход выбрал прокси, подошёл ли пароль, открыта ли дорога

uint32_t ask_way(const Tunnel& t, uint8_t* say) {
  const uint32_t length = strlen(t.host);
  ip4_addr_t ip;
  uint32_t at = 3;
  say[0] = 5; say[1] = 1; say[2] = 0;     // версия, «соединить», запас
  if (ip4addr_aton(t.host, &ip)) {
    say[at++] = 1;
    memcpy(say + at, &ip, 4);
    at += 4;
  } else {
    say[at++] = 3;
    say[at++] = length;
    memcpy(say + at, t.host, length);
    at += length;
  }
  say[at++] = t.port >> 8;
  say[at++] = t.port;
  return at;
}

Told take_socks(Tunnel& t, uint8_t byte, uint8_t* say, uint32_t& size, uint32_t& why) {
  t.line[t.count++] = byte;
  if (t.stage != Way) {
    if (t.count < 2) return Told::More;
    const uint8_t first = t.line[0], answer = t.line[1];
    t.count = 0;
    if (t.stage == Methods) {
      if (first != 5) return no(502, why);
      if (answer == 2 && proxy.user[0]) {
        const uint32_t user = strlen(proxy.user), password = strlen(proxy.password);
        say[0] = 1;
        say[1] = user;
        memcpy(say + 2, proxy.user, user);
        say[2 + user] = password;
        memcpy(say + 3 + user, proxy.password, password);
        size = 3 + user + password;
        t.stage = Password;
        return Told::Say;
      }
      if (answer) return no(407, why);
    } else if (answer) {
      return no(407, why);
    }
    t.stage = Way;
    size = ask_way(t, say);
    return Told::Say;
  }
  // Ответ о дороге: версия, итог, запас, вид адреса, адрес, порт. Адрес нам не нужен, но его надо дочитать: дальше — уже данные сервера.
  if (t.count == 1 && byte != 5) return no(502, why);
  if (t.count == 2 && byte) return no(byte == 2 ? 403 : byte < 7 ? 504 : 502, why);  // 3–6 — сервер не найден или не отвечает
  if (t.count < 5) return Told::More;
  const uint32_t address = t.line[3] == 1 ? 4 : t.line[3] == 4 ? 16 : t.line[3] == 3 ? 1 + t.line[4] : 0;
  if (!address) return no(502, why);
  return t.count < 4 + address + 2 ? Told::More : Told::Open;
}

}  // namespace

void proxy_configure() {
  char value[sizeof proxy.host + 8], host[sizeof proxy.host];
  const ip_addr_t address = proxy.address;
  strcpy(host, proxy.host);
  proxy = {};
  read_setting("net.proxy.on", value, sizeof value);
  if (strcmp(value, "yes")) return;
  read_setting("net.proxy.kind", value, sizeof value);
  proxy.socks = !strcmp(value, "socks");
  read_setting("net.proxy.address", value, sizeof value);
  char* const colon = strrchr(value, ':');
  proxy.port = proxy.socks ? 1080 : 3128;  // так принято, если порт не назван
  if (colon) {
    *colon = 0;
    if (const uint32_t port = strtoul(colon + 1, nullptr, 10); port && port <= 0xFFFF) proxy.port = port;
  }
  if (!value[0] || strlen(value) >= sizeof proxy.host) return;
  strcpy(proxy.host, value);
  read_setting("net.proxy.user", proxy.user, sizeof proxy.user);
  read_setting("net.proxy.password", proxy.password, sizeof proxy.password);
  read_setting("net.proxy.except", proxy.except, sizeof proxy.except);
  // Адрес, который уже узнали, помнить дальше: сменить могли совсем другую настройку сети.
  if (!ip4addr_aton(proxy.host, &proxy.address)) proxy.address = strcmp(host, proxy.host) ? ip_addr_t{} : address;
  proxy.on = true;
}
bool proxy_met(const ip_addr_t& address) {
  const bool news = proxy.address.addr != address.addr;
  proxy.address = address;
  return news;
}
// Прокси назван именем, а адреса его мы ещё не узнавали: тогда им может быть любой, у кого такой порт. Лучше не пустить лишнего раз: первое же
// соединение через прокси всё прояснит.
bool proxy_is(const ip_addr_t& address, uint16_t port) {
  return proxy.on && port == proxy.port && (!proxy.address.addr || ip4_addr_eq(&proxy.address, &address));
}
const char* proxy_host() { return proxy.host; }
uint16_t proxy_port() { return proxy.port; }

bool proxy_for(const char* host) {
  if (!proxy.on) return false;
  ip_addr_t ip;
  if (ip4addr_aton(host, &ip) ? firewall_home(ip) : firewall_wanted(host) == NET_ACCESS_HOME) return false;  // что такое «дома», решает firewall
  for (const char* mask = proxy.except; *mask; ) {
    const char* const end = mask + strcspn(mask, " ,;\n");
    if (end != mask && named(host, mask, end)) return false;
    mask = *end ? end + 1 : end;
  }
  return true;
}

Tunnel* tunnel_new(const char* host, uint16_t port) {
  Tunnel* const t = static_cast<Tunnel*>(calloc(1, sizeof(Tunnel)));
  if (!t) return nullptr;
  strcpy(t->host, host);                  // имя уже проверил тот, кто принял вызов
  t->port = port;
  t->socks = proxy.socks;
  return t;
}

uint32_t tunnel_hello(const Tunnel& t, uint8_t* say) {
  if (t.socks) {
    const bool password = proxy.user[0];  // умеем входить без пароля, а если он есть — и с паролем
    say[0] = 5;
    say[1] = password ? 2 : 1;
    say[2] = 0;
    say[3] = 2;
    return password ? 4 : 3;
  }
  char* const text = reinterpret_cast<char*>(say);
  uint32_t size = snprintf(text, tunnel_say, "CONNECT %s:%u HTTP/1.1\r\nHost: %s:%u\r\n", t.host, t.port, t.host, t.port);
  if (proxy.user[0]) {
    char both[sizeof proxy.user + sizeof proxy.password];
    const uint32_t length = snprintf(both, sizeof both, "%s:%s", proxy.user, proxy.password);
    size += snprintf(text + size, tunnel_say - size, "Proxy-Authorization: Basic ");
    size += base64(reinterpret_cast<const uint8_t*>(both), length, text + size);
    size += snprintf(text + size, tunnel_say - size, "\r\n");
  }
  return size + snprintf(text + size, tunnel_say - size, "\r\n");
}

Told tunnel_take(Tunnel& t, uint8_t byte, uint8_t* say, uint32_t& size, uint32_t& why) {
  return t.socks ? take_socks(t, byte, say, size, why) : take_http(t, byte, why);
}
