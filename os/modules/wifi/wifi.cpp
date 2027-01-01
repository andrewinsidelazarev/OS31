// Служба wifi: держит связь с сетью Wi-Fi. Договор — в abi/wifi.h.
//
// Служба ходит по кругу: послушать эфир → войти в самую сильную из известных сетей → связь пропала — снова. Не вышло
// ни с одной — отдохнуть и повторить; отдых каждый раз вдвое длиннее, от секунды до получаса минуты.
//
// Слушать все каналы долго, две с половиной секунды. Поэтому служба помнит последнюю точку доступа, её канал и адрес,
// и при включении и после потери связи первым делом идёт прямо к ней. Нет её на месте — тогда по кругу.
//
// Поток один: он ждёт вызовов, новостей радио, перемен в настройках и срока. Каждое событие меняет переменные, а что
// делать дальше, решает think().
#include "wifi.h"
#include <cstdio>
#include <cstdlib>
#include "os.h"
#include "stranger.hpp"
#include "radio.h"
#include "settings.h"
#include "waiters.hpp"
#include "watchers.hpp"

namespace {

constexpr int known_limit = 16, heard_limit = 64;
constexpr uint32_t join_time = 25000;         // мс: дольше радио не думает, значит, что-то не так
constexpr uint32_t rest_first = 1000, rest_last = 30000;
constexpr uint32_t never = OS_FOREVER;

int radio, settings;

struct Network { char name[WIFI_NAME_SIZE], password[WIFI_PASSWORD_SIZE]; bool hidden; };
Network known[known_limit];                   // место n — настройки wifi.(n+1).*; пустое имя — места нет
bool on = true;

enum Step { Think, Choosing, Joining, Joined, Resting };
Step step = Think;                            // чем заняты с известными сетями
uint8_t candidates[known_limit];              // в каком порядке пробовать
int candidate_count, candidate;
int current = -1;                             // в какой известной сети мы или куда входим
bool started;                                 // радио взялось за последний приказ: до этого его новости — ещё о прежнем
struct Point { int place; uint8_t channel, mac[6]; };
Point last = {-1};                            // где были в последний раз: известная сеть и точка; −1 — не знаем
bool shortcut = true;                         // попробовать войти туда сразу, не слушая эфир; после неудачи — нет
uint32_t rest = rest_first;
uint32_t deadline_at;                         // мс: срок для Joining и Resting
uint32_t why;                                 // последняя неудача

struct Trial { uint32_t token; Network network; bool running; } trial;  // сеть, которую назвал человек; пустое имя — нет такой

radio_network heard[heard_limit];             // что слышно в эфире
int heard_count;
bool scanning;
struct Listener { Holder holder; uint32_t token; } listeners[OS_CALL_LIMIT];  // кто ждёт конца поиска
Watchers watchers;
uint32_t told_state = 0xFF, told_why;

uint32_t now() { return static_cast<uint32_t>(os_clock_us() / 1000); }
void wipe(void* memory, size_t size) {        // пароль стереть так, чтобы компилятор этого не выбросил
  volatile uint8_t* at = static_cast<volatile uint8_t*>(memory);
  while (size--) *at++ = 0;
}

// ---- Радио и настройки ----

int ask_radio(uint32_t code, const void* in = nullptr, uint32_t in_size = 0, void* out = nullptr, uint32_t out_size = 0, uint32_t* ret = nullptr, int pass = 0) {
  os_call call = {};
  call.code = code;
  call.in = in; call.in_size = in_size;
  call.out = out; call.out_size = out_size;
  call.pass = pass;
  call.timeout_ms = 5000;
  const int status = os_do_call(radio, &call);
  if (ret) memcpy(ret, call.ret, sizeof call.ret);
  return status;
}
bool join(const Network& network, uint8_t channel, const uint8_t mac[6]) {  // канал 0 — где точка, не знаем
  radio_join order = {};
  strcpy(order.name, network.name);
  strcpy(order.password, network.password);
  order.channel = channel;
  if (channel) memcpy(order.mac, mac, sizeof order.mac);
  const int status = ask_radio(RADIO_JOIN, &order, sizeof order);
  wipe(&order, sizeof order);
  deadline_at = now() + join_time;
  started = false;
  return status == OS_OK;
}

int ask_settings(uint32_t code, uint32_t flags, const void* in, uint32_t in_size, void* out, uint32_t out_size, int pass = 0) {
  os_call call = {};
  int status = OS_E_RESTARTED;
  while (status == OS_E_RESTARTED) {
    call.code = code;
    call.arg[0] = flags;
    call.in = in; call.in_size = in_size;
    call.out = out; call.out_size = out_size;
    call.pass = pass;
    call.timeout_ms = OS_FOREVER;
    status = os_do_call(settings, &call);
  }
  return status;
}
// Ключ настройки: wifi.3.name.
int key_of(char* to, int place, const char* what) {
  return snprintf(to, SETTINGS_KEY_SIZE, "wifi.%d.%s", place + 1, what);
}
bool read_setting(const char* key, int length, char* value, uint32_t size) {
  memset(value, 0, size);
  return ask_settings(SETTINGS_GET, 0, key, length, value, size - 1) == OS_OK;
}
int write_setting(int place, const char* what, const char* value, uint32_t flags = 0) {
  char text[SETTINGS_KEY_SIZE + WIFI_PASSWORD_SIZE + 1];
  int size = key_of(text, place, what) + 1;
  strcpy(text + size, value);
  size += static_cast<int>(strlen(value)) + 1;
  const int status = ask_settings(SETTINGS_SET, flags, text, size, nullptr, 0);
  wipe(text, sizeof text);
  return status;
}
void drop_setting(int place, const char* what) {
  char key[SETTINGS_KEY_SIZE];
  ask_settings(SETTINGS_REMOVE, 0, key, key_of(key, place, what), nullptr, 0);
}

void read_settings() {
  char value[8];
  on = !read_setting("wifi.on", 7, value, sizeof value) || strcmp(value, "0") != 0;
  for (int i = 0; i < known_limit; ++i) {
    Network& n = known[i];
    char key[SETTINGS_KEY_SIZE];
    if (!read_setting(key, key_of(key, i, "name"), n.name, sizeof n.name)) { wipe(&n, sizeof n); continue; }
    read_setting(key, key_of(key, i, "password"), n.password, sizeof n.password);
    n.hidden = read_setting(key, key_of(key, i, "hidden"), value, sizeof value) && !strcmp(value, "1");
  }
}

// Последняя точка: «номер сети, канал, адрес» — wifi.last = 1 6 021122334455. Что здесь ни окажись, хуже не станет:
// не найдём точку — послушаем эфир.
void read_last() {
  char value[32];
  last.place = -1;
  if (!read_setting("wifi.last", 9, value, sizeof value)) return;
  char* at = value;                           // sscanf не годится: внутри него команды, которые в процессе теряют данные
  const unsigned long place = strtoul(at, &at, 10), channel = strtoul(at, &at, 10);
  while (*at == ' ') ++at;
  char* end;
  const uint64_t mac = strtoull(at, &end, 16);
  if (end != at + 12 || *end) return;
  if (place < 1 || place > known_limit || channel < 1 || channel > 14 || !known[place - 1].name[0]) return;
  last.place = static_cast<int>(place) - 1;
  last.channel = static_cast<uint8_t>(channel);
  for (int i = 0; i < 6; ++i) last.mac[i] = static_cast<uint8_t>(mac >> (40 - 8 * i));
}
// Вошли: запомнить точку. Записываем, только если она другая: у флеш-памяти запас записей не бесконечный.
void keep_last(const radio_network& here) {
  if (current < 0 || !here.channel) return;
  if (last.place == current && last.channel == here.channel && !memcmp(last.mac, here.mac, sizeof last.mac)) return;
  last.place = current;
  last.channel = here.channel;
  memcpy(last.mac, here.mac, sizeof last.mac);
  char text[48] = "wifi.last";
  const uint8_t* const m = here.mac;
  const int size = 10 + snprintf(text + 10, sizeof text - 10, "%d %d %02x%02x%02x%02x%02x%02x", current + 1, here.channel, m[0], m[1], m[2], m[3], m[4], m[5]) + 1;
  ask_settings(SETTINGS_SET, 0, text, size, nullptr, 0);
}
void drop_last() {
  last.place = -1;
  ask_settings(SETTINGS_REMOVE, 0, "wifi.last", 9, nullptr, 0);
}

void watch_settings(int port) { ask_settings(SETTINGS_WATCH, 0, "wifi.", 5, nullptr, 0, port); }

int find_known(const char* name) {
  for (int i = 0; i < known_limit; ++i) if (known[i].name[0] && !strcmp(known[i].name, name)) return i;
  return -1;
}
bool any_known() {
  for (const Network& n : known) if (n.name[0]) return true;
  return false;
}
const radio_network* find_heard(const char* name) {  // список — от сильных к слабым: первая точка и есть лучшая
  for (int i = 0; i < heard_count; ++i) if (!strcmp(heard[i].name, name)) return &heard[i];
  return nullptr;
}

// Запомнить сеть, в которую только что вошли. Пароль — раньше имени: сеть без пароля служба сочла бы открытой.
int remember(const Network& network) {
  int place = find_known(network.name);
  for (int i = 0; place < 0 && i < known_limit; ++i) if (!known[i].name[0]) place = i;
  if (place < 0) return -1;
  int status = network.password[0] ? write_setting(place, "password", network.password, SETTINGS_SECRET) : OS_OK;
  if (!network.password[0]) drop_setting(place, "password");
  if (network.hidden) write_setting(place, "hidden", "1");
  else drop_setting(place, "hidden");
  if (status == OS_OK) status = write_setting(place, "name", network.name);
  if (status != OS_OK) os_print(OS_LOG_WARNING, "network works but was not saved: error %d", status);
  known[place] = network;
  return place;
}

// ---- Состояние для других ----

uint32_t state() {
  if (!on) return WIFI_OFF;
  if (trial.running) return WIFI_JOINING;
  switch (step) {
    case Joined: return WIFI_JOINED;
    case Joining: return WIFI_JOINING;
    default: return any_known() ? WIFI_SEARCHING : WIFI_ALONE;
  }
}
void tell() {
  const uint32_t fresh = state();
  if (fresh == told_state && why == told_why) return;
  told_state = fresh;
  told_why = why;
  const uint32_t arg[4] = {fresh, why};
  watchers.tell(WIFI_CHANGED, arg);
}

void answer(uint32_t token, int status, uint32_t reason) {
  const uint32_t ret[4] = {reason};
  os_reply(token, status, ret, nullptr, 0);
}

void answer_listener(uint32_t token) {
  uint32_t count = 0;
  int status = OS_OK;
  for (int i = 0; i < heard_count; ++i) {
    const radio_network& from = heard[i];
    if (!from.name[0] || find_heard(from.name) != &from) continue;  // скрытая или та же сеть от точки послабее
    wifi_network to = {};
    memcpy(to.name, from.name, sizeof to.name);
    to.security = from.security;
    to.channel = from.channel;
    to.signal = from.signal;
    to.standard = from.standard;
    const int place = find_known(from.name);
    to.flags = (place >= 0 ? WIFI_KNOWN_NETWORK : 0) | (step == Joined && place == current && place >= 0 ? WIFI_CURRENT : 0);
    if (status >= 0) status = os_store(token, count * sizeof to, &to, sizeof to);
    ++count;
  }
  const uint32_t ret[4] = {count};
  os_reply(token, status < 0 ? status : OS_OK, ret, nullptr, 0);
}

// ---- Что делать дальше ----

// О первых неудачах подряд журнал знает всё, дальше — только новое: сети может не быть и неделю.
constexpr uint32_t tell_failures = 10;
uint32_t failures;

void listen() { if (!scanning) scanning = ask_radio(RADIO_SCAN) == OS_OK; }

const char* why_text(uint32_t reason) {
  switch (reason) {
    case WIFI_WHY_ABSENT: return "it is not heard";
    case WIFI_WHY_PASSWORD: return "wrong password";
    case WIFI_WHY_SECURITY: return "this kind of security is not supported";
    case WIFI_WHY_REFUSED: return "refused by the access point";
    case WIFI_WHY_LOST: return "connection lost";
    case WIFI_WHY_NO_ANSWER: return "the access point does not answer";
    default: return "reason unknown";
  }
}

void rest_a_while() {
  step = Resting;
  deadline_at = now() + rest;
  rest = rest * 2 > rest_last ? rest_last : rest * 2;
}

// Эфир прослушан — составить очередь: слышные сети, сильные первыми, за ними скрытые, их зовут по имени.
void choose() {
  bool taken[known_limit] = {};
  candidate_count = candidate = 0;
  for (int i = 0; i < heard_count; ++i) {
    const int place = heard[i].name[0] ? find_known(heard[i].name) : -1;
    if (place >= 0 && !taken[place]) { taken[place] = true; candidates[candidate_count++] = place; }
  }
  if (!candidate_count) {
    if (++failures <= tell_failures || why != WIFI_WHY_ABSENT) os_print(OS_LOG_WARNING, "no known network in range, others heard: %d", heard_count);
    why = WIFI_WHY_ABSENT;
  }
  for (int i = 0; i < known_limit; ++i) if (known[i].name[0] && known[i].hidden && !taken[i]) candidates[candidate_count++] = i;
}
void try_next() {
  while (candidate < candidate_count) {
    current = candidates[candidate++];
    const Network& n = known[current];
    const radio_network* const at = find_heard(n.name);
    if (n.name[0] && join(n, at ? at->channel : 0, at ? at->mac : nullptr)) { step = Joining; return; }
  }
  current = -1;
  rest_a_while();
}
// Подробности от радио одной строкой: причина по стандарту 802.11, как слышна точка и с какой мощностью передавали мы.
struct Details {
  char text[64];
  Details(uint32_t number, uint32_t heard) {
    if (heard) snprintf(text, sizeof text, "reason %lu, signal %d dBm, power %d dBm", static_cast<unsigned long>(number), static_cast<int8_t>(heard), static_cast<int8_t>(heard >> 8));
    else snprintf(text, sizeof text, "reason %lu", static_cast<unsigned long>(number));
  }
};
void complain(uint32_t reason, const Details& details) {
  if (++failures > tell_failures && reason == why) return;
  os_print(OS_LOG_WARNING, "cannot join \"%s\", attempt %lu: %s (%s)", known[current].name, static_cast<unsigned long>(failures), why_text(reason), details.text);
}
void failed(uint32_t reason, uint32_t number = 0, uint32_t heard = 0) {  // в сеть, куда входили, не вошли
  complain(reason, Details(number, heard));
  if (!candidate_count) {                     // шли прямо к последней точке: ещё не неудача, сначала послушаем эфир
    step = scanning ? Choosing : Think;
    return;
  }
  why = reason;
  if (scanning) step = Choosing;              // радио уже слушает эфир для кого-то: услышит — выберем заново
  else try_next();
}

void leave() {
  ask_radio(RADIO_LEAVE);
  step = Think;
  current = -1;
}

void finish_trial(uint32_t reason) {
  if (!reason) {
    const radio_network* const audible = find_heard(trial.network.name);
    trial.network.hidden = !audible;          // вошли, а в списке её не было
    current = remember(trial.network);
    step = Joined;
    shortcut = true;
    rest = rest_first;
  }
  why = reason;
  answer(trial.token, reason ? OS_E_IO : OS_OK, reason);
  wipe(&trial, sizeof trial);
}

// Привести дела в порядок после любого события.
void think() {
  if (!on) {
    if (step != Think) leave();
    return;
  }
  if (trial.network.name[0]) {
    if (trial.running || scanning) return;
    step = Think;
    current = -1;
    trial.running = true;
    const radio_network* const at = find_heard(trial.network.name);
    if (!join(trial.network, at ? at->channel : 0, at ? at->mac : nullptr)) finish_trial(WIFI_WHY_REFUSED);
    if (trial.running) return;
  }
  if (step != Think || !any_known()) return;
  if (shortcut && last.place >= 0 && !scanning) {
    shortcut = false;
    current = last.place;
    candidate = candidate_count = 0;
    if (join(known[current], last.channel, last.mac)) { step = Joining; return; }
    current = -1;
  }
  step = Choosing;
  listen();
  if (!scanning) rest_a_while();
}

// ---- События ----

void radio_news(const os_request& r) {
  if (r.code == RADIO_SCANNED) {
    uint32_t ret[4];
    scanning = false;
    if (static_cast<int32_t>(r.arg[0]) >= 0 && ask_radio(RADIO_FOUND, nullptr, 0, heard, sizeof heard, ret) == OS_OK) {
      heard_count = ret[0] < heard_limit ? ret[0] : heard_limit;
      for (int i = 0; i < heard_count; ++i) heard[i].name[32] = 0;
    }
    for (Listener& l : listeners) if (l.holder) { answer_listener(l.token); l = {}; }
    if (step == Choosing && !trial.network.name[0]) { choose(); try_next(); }
    return;
  }
  if (r.code != RADIO_CHANGED) return;
  const uint32_t fresh = r.arg[0], reason = r.arg[1];
  if (fresh == RADIO_JOINING) { started = true; return; }
  if (!started) return;
  if (fresh == RADIO_JOINED) {
    if (trial.running) { finish_trial(WIFI_WHY_NONE); }
    else if (step == Joining) { step = Joined; shortcut = true; why = WIFI_WHY_NONE; rest = rest_first; }
    else return;
    radio_network here = {};
    if (ask_radio(RADIO_STATE, nullptr, 0, &here, sizeof here) == OS_OK) keep_last(here);
    if (current >= 0) os_print(OS_LOG_INFO, "joined \"%s\", channel %lu, signal %d dBm, failures before: %lu", known[current].name, static_cast<unsigned long>(r.arg[3]),
                               static_cast<int>(here.signal), static_cast<unsigned long>(failures));
    failures = 0;
    return;
  }
  if (reason == RADIO_WHY_ASKED) return;      // сами велели выйти
  started = false;
  if (trial.running) {
    finish_trial(reason);
  } else if (step == Joining) {
    // Связи ещё не было, потерять её нельзя: точка есть, а на просьбу впустить ответа не пришло.
    failed(reason == RADIO_WHY_LOST ? static_cast<uint32_t>(WIFI_WHY_NO_ANSWER) : reason, r.arg[2], r.arg[3]);
  } else if (step == Joined) {
    os_print(OS_LOG_WARNING, "connection lost (%s)", Details(r.arg[2], r.arg[3]).text);
    why = WIFI_WHY_LOST;
    step = scanning ? Choosing : Think;       // think() первым делом попробует вернуться к той же точке
  }
}

void deadline_passed() {
  if (trial.running) {
    ask_radio(RADIO_LEAVE);
    finish_trial(WIFI_WHY_NO_ANSWER);
  } else if (step == Joining) {
    ask_radio(RADIO_LEAVE);
    failed(WIFI_WHY_NO_ANSWER);
  } else if (step == Resting) {
    step = Think;
  }
}

void settings_changed() {
  static Network before[known_limit];
  memcpy(before, known, sizeof known);
  read_settings();
  const bool same = !memcmp(before, known, sizeof known);
  const bool gone = current >= 0 && strcmp(before[current].name, known[current].name) != 0;
  if (last.place >= 0 && strcmp(before[last.place].name, known[last.place].name) != 0) drop_last();  // на этом месте уже другая сеть
  wipe(before, sizeof before);
  if (same) return;
  if (gone && (step == Joined || step == Joining)) leave();
  if (step == Resting) { step = Think; rest = rest_first; }
}

// ---- Вызовы ----

bool good_password(const char* password) {    // 5 и 13 букв — WEP; 64 — готовый ключ WPA
  const size_t length = strlen(password);
  return !length || length == 5 || length == 13 || (length >= 8 && length < WIFI_PASSWORD_SIZE);
}

int begin_join(const os_request& r, const char* input) {
  if (os_right(r.token, "wifi") != 1) return OS_E_DENIED;
  const size_t name = strlen(input);
  const char* const password = name < r.in_size ? input + name + 1 : "";
  if (!name || name >= WIFI_NAME_SIZE || strlen(password) >= WIFI_PASSWORD_SIZE || !good_password(password)) return OS_E_BAD_VALUE;
  if (trial.network.name[0]) return OS_E_BUSY;
  bool room = find_known(input) >= 0;
  for (const Network& n : known) room |= !n.name[0];
  if (!room) return OS_E_FULL;
  strcpy(trial.network.name, input);
  strcpy(trial.network.password, password);
  trial.token = r.token;
  if (!on) { on = true; ask_settings(SETTINGS_SET, 0, "wifi.on\0" "1", 9, nullptr, 0); }
  return OS_OK;
}

int forget(const os_request& r, const char* input) {
  if (os_right(r.token, "wifi") != 1) return OS_E_DENIED;
  const int place = find_known(input);
  if (place < 0) return OS_E_NOT_FOUND;
  drop_setting(place, "name");
  drop_setting(place, "password");
  drop_setting(place, "hidden");
  if (place == last.place) drop_last();
  wipe(&known[place], sizeof known[place]);
  if (place == current && (step == Joined || step == Joining)) leave();
  return OS_OK;
}

// Возвращает true, если на вызов ответим позже.
bool serve(const os_request& r, const char* input, int& status, uint32_t ret[4]) {
  // По именам сетей вокруг узнают, где стоит плата. Программе с диска об этом не говорим; есть ли связь — пожалуйста.
  const bool outsider = stranger(r) && os_right(r.token, "wifi") != 1;
  if (outsider && (r.code == WIFI_SCAN || r.code == WIFI_KNOWN)) { status = OS_E_DENIED; return false; }
  switch (r.code) {
    case WIFI_STATE: {
      radio_network here = {};
      uint32_t info[4] = {};
      ask_radio(RADIO_STATE, nullptr, 0, &here, sizeof here, info);
      ret[0] = state();
      ret[1] = why;
      if (ret[0] == WIFI_JOINED) { ret[2] = info[3]; ret[3] = here.channel; }
      const char* const name = outsider ? "" : trial.running ? trial.network.name : current >= 0 ? known[current].name : step == Joined ? here.name : "";
      status = os_store(r.token, 0, name, strlen(name) + 1);
      return false;
    }
    case WIFI_SCAN:
      if (!on) { status = OS_E_STOPPED; return false; }
      listen();
      if (!scanning) { status = OS_E_IO; return false; }
      if (take_waiter(listeners, r)) return true;
      status = OS_E_FULL;
      return false;
    case WIFI_JOIN: return (status = begin_join(r, input)) == OS_OK;
    case WIFI_FORGET: status = forget(r, input); return false;
    case WIFI_KNOWN: {
      uint32_t index = r.arg[0];
      status = OS_E_NOT_FOUND;
      for (const Network& n : known) if (n.name[0] && !index--) { status = os_store(r.token, 0, n.name, strlen(n.name) + 1); break; }
      return false;
    }
    case WIFI_SWITCH:
      status = OS_E_DENIED;
      if (os_right(r.token, "wifi") != 1) return false;
      status = ask_settings(SETTINGS_SET, 0, r.arg[0] ? "wifi.on\0" "1" : "wifi.on\0" "0", 9, nullptr, 0);
      if (status == OS_OK) on = r.arg[0] != 0;
      if (!on && trial.network.name[0]) finish_trial(WIFI_WHY_REFUSED);
      return false;
    case WIFI_WATCH:
      status = watchers.add(r);
      return false;
    case WIFI_PASSWORD:
      status = OS_E_DENIED;
      if (os_right(r.token, "wifi.password") != 1) return false;
      status = OS_E_NOT_FOUND;
      if (trial.running || step != Joined || current < 0) return false;
      {
        const Network& here = known[current];
        const uint32_t name = strlen(here.name) + 1;
        status = os_store(r.token, 0, here.name, name);
        if (status >= 0) status = os_store(r.token, name, here.password, strlen(here.password));
      }
      return false;
  }
  status = OS_E_NO_OPERATION;
  return false;
}

}  // namespace

int main() {
  radio = os_open("radio");
  settings = os_open("settings");
  const int port = os_serve("wifi"), news = os_port(), changes = os_port();
  if (radio < 0 || settings < 0 || port < 0 || news < 0 || changes < 0) return 1;
  watch_settings(changes);
  read_settings();
  read_last();
  ask_radio(RADIO_WATCH, nullptr, 0, nullptr, 0, nullptr, news);

  // Служба могла упасть и запуститься снова, а радио всё это время держало связь: тогда продолжаем с того же места.
  radio_network here = {};
  uint32_t ret[4] = {};
  if (ask_radio(RADIO_STATE, nullptr, 0, &here, sizeof here, ret) == OS_OK && ret[0] != RADIO_FREE) {
    current = ret[0] == RADIO_JOINED ? find_known(here.name) : -1;
    if (current >= 0) { step = Joined; started = true; keep_last(here); }
    else ask_radio(RADIO_LEAVE);
  }

  static char input[WIFI_NAME_SIZE + WIFI_PASSWORD_SIZE + 1];
  for (;;) {
    think();
    tell();
    uint32_t wait = never;
    if (trial.running || step == Joining || step == Resting) {
      const int32_t left = static_cast<int32_t>(deadline_at - now());
      if (left <= 0) { deadline_passed(); continue; }
      wait = left;
    }
    os_request r;
    if (os_receive(0, &r, input, sizeof input - 1, wait) < 0) continue;
    if (r.port == news) { radio_news(r); continue; }
    if (r.port == changes) {
      if (r.code == OS_CODE_DISCONNECT) watch_settings(changes);  // служба настроек перезапустилась
      settings_changed();
      continue;
    }
    if (r.code == OS_CODE_DISCONNECT) { watchers.client_left(r.client); continue; }
    int status = OS_E_TOO_BIG;
    uint32_t answer_ret[4] = {};
    bool later = false;
    if (r.in_size < sizeof input) {
      input[r.in_size] = 0;
      later = serve(r, input, status, answer_ret);
    }
    wipe(input, sizeof input);
    if (r.passed > 0 && (r.code != WIFI_WATCH || status < 0)) os_close(r.passed);
    if (!later) os_reply(r.token, status < 0 ? status : OS_OK, answer_ret, nullptr, 0);
  }
}
