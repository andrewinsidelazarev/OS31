// Приём выпуска по домашней сети. На том конце — tools/send.ps1.
//
// НАЙТИ ПЛАТУ. Компьютер шлёт всей сети посылку UDP «VDAC4 OS?» на порт UPDATE_PORT, плата отвечает строкой
//   VDAC4 OS имя версия сборка MAC
//
// РАЗГОВОР по TCP, порт тот же, строки кончаются \n:
//   плата:      vdac4-os 1                        номер этого порядка разговора
//               name / version / build / trial 0|1
//               last kept|returned|stopped версия сборка почему       — чем кончилось прошлое обновление, если было
//               nonce 64 цифры                    каждый раз новые
//               (пустая строка)
//   компьютер:  install размер sha256 подпись
//   плата:      send        — подпись верна, можно слать; иначе — error слова
//   компьютер:  байты файла
//   плата:      done        — записано и сверено, перезапускаюсь; иначе — error слова. Ядро для Tang — тем же порядком, только без перезапуска
//
// ПОДПИСЬ — HMAC-SHA256 от «VDAC4 OS install\n nonce \n размер \n sha256 \n» с кодом платы вместо ключа. Сам код по сети не
// ходит. Подслушанная подпись бесполезна: в следующий раз nonce другой, а к этому подойдёт только тот же самый файл.
#include "lan.hpp"
#include <cstdio>
#include <cstdlib>
#include "files.h"
#include "install.hpp"
#include "net.h"
#include "settings.h"
#include "sha256.hpp"
#include "trial.hpp"

namespace {

constexpr char code_key[] = "update.code";
constexpr uint32_t answer_ms = 20000;             // столько ждём компьютер
volatile uint32_t changes;                        // приём включили, выключили или сменили код
os_mutex code_lock;

void hex(const uint8_t* from, size_t size, char* to) { for (size_t i = 0; i < size; ++i) snprintf(to + 2 * i, 3, "%02x", from[i]); }

bool read_code(char to[code_size + 1]) { return get_setting(code_key, to, code_size + 1) && strlen(to) == code_size; }

int say(uint32_t socket, const char* text) { return ask(net, NET_SEND, {socket, answer_ms}, text, strlen(text)); }

void greet(uint32_t socket, const char* nonce) {
  static update_state state;
  slots_info me = {};
  net_info info = {};
  ask(slots, SLOTS_INFO, {0}, nullptr, 0, &me, sizeof me);
  ask(net, NET_INFO, {0}, nullptr, 0, &info, sizeof info);
  trial_last(state);
  char text[500];
  int size = snprintf(text, sizeof text, "vdac4-os 1\nname %s\nversion %s\nbuild %08X\ntrial %d\n", info.name, me.version, static_cast<unsigned>(me.build), phase() == UPDATE_TRIAL);
  static constexpr const char* words[] = {"", "kept", "returned", "stopped"};
  if (state.last) size += snprintf(text + size, sizeof text - size, "last %s %s %08X %s\n", words[state.last], state.last_version, static_cast<unsigned>(state.last_build), state.last_text);
  snprintf(text + size, sizeof text - size, "nonce %s\n\n", nonce);
  say(socket, text);
}

bool read_line(uint32_t socket, char* to, size_t room) {
  const uint32_t start = now_ms();
  for (size_t size = 0; size + 1 < room && now_ms() - start < answer_ms; ++size) {  // по байту: дальше в потоке идёт сам файл
    uint32_t ret[4];
    if (ask(net, NET_RECEIVE, {socket, answer_ms}, nullptr, 0, to + size, 1, ret) != OS_OK || !ret[0]) return false;
    if (to[size] == '\n') { to[size] = 0; return true; }
  }
  return false;
}

// «install размер sha256 подпись» → размер и сумма. Подпись сравнивается за одно и то же время, верна она или нет.
bool check_order(char* line, const char* nonce, uint32_t& size, uint8_t sha256[32]) {
  char* rest = line;
  const char* const word = cut(rest);
  const char* const number = cut(rest);
  const char* const sum = cut(rest);
  if (strcmp(word, "install") || strlen(sum) != 64 || strlen(rest) != 64) return false;
  char text[250], code[code_size + 1], right[65];
  uint8_t mac[32];
  if (!read_code(code)) return false;
  const int length = snprintf(text, sizeof text, "VDAC4 OS install\n%s\n%s\n%s\n", nonce, number, sum);
  if (length >= static_cast<int>(sizeof text)) return false;
  hmac_sha256(code, code_size, text, length, mac);
  hex(mac, sizeof mac, right);
  uint8_t difference = 0;
  for (int i = 0; i < 64; ++i) difference |= right[i] ^ rest[i];
  if (difference) return false;
  size = strtoul(number, nullptr, 10);
  for (int i = 0; i < 32; ++i) { const char pair[3] = {sum[2 * i], sum[2 * i + 1], 0}; sha256[i] = static_cast<uint8_t>(strtoul(pair, nullptr, 16)); }
  return true;
}

// Компьютер ещё шлёт файл. Закрыть соединение, не дочитав, — значит оборвать его, и наш ответ с причиной пропал бы по дороге. Поэтому
// недолго слушаем дальше и выбрасываем: увидит ответ — замолчит и закроет сам.
void listen_out(uint32_t socket) {
  static uint8_t waste[4096];
  const uint32_t start = now_ms();
  uint32_t ret[4] = {1};
  while (now_ms() - start < 5000 && ret[0]) if (ask(net, NET_RECEIVE, {socket, 1000}, nullptr, 0, waste, sizeof waste, ret) != OS_OK) return;
}

void talk(uint32_t socket) {
  uint8_t random[32], sha256[32];
  char nonce[65], line[256];
  uint32_t size;
  os_random(random, sizeof random);
  hex(random, sizeof random, nonce);
  greet(socket, nonce);
  if (!read_line(socket, line, sizeof line)) return;  // только спросил, что за плата, и ушёл
  if (!check_order(line, nonce, size, sha256)) {
    os_print(OS_LOG_WARNING, "someone in the network sent an update with a wrong code");
    os_sleep_ms(1000);                            // перебирать коды будет незачем
    say(socket, "error the code is wrong\n");
    return;
  }
  if (!claim(UPDATE_LOADING)) { say(socket, "error another update is in progress\n"); return; }
  // Что пришлют (ОС или ядро Tang), узнаем из файла. До разрешения передачи не трогаем ни один слот.
  const int status = protect(FILES_BUSY_UPDATE);
  if (status != OS_OK) {
    say(socket, status == OS_E_BUSY ? "error the system is busy, wait for the other operation to finish\n" : "error cannot reserve the system for an update\n");
    return;
  }
  say(socket, "send\n");
  struct Stream { uint32_t socket; Source source; } stream = {socket, {}};
  stream.source = {[](void* self, uint8_t* to, uint32_t size) -> int {
    Stream& s = *static_cast<Stream*>(self);
    uint32_t ret[4];
    s.source.failure = ask_network(net, NET_RECEIVE, {s.socket, answer_ms}, nullptr, 0, to, size, ret);
    return s.source.failure.good() ? static_cast<int>(ret[0]) : -1;
  }, &stream, {}};
  net_address from = {};
  ask(net, NET_ADDRESS, {socket, 1}, nullptr, 0, &from, sizeof from);
  carry(&from);
  const Result result = install(stream.source, size, sha256);
  carried(result);
  if (result.good()) {
    say(socket, "done\n");
    if (result.core) { finish(result); return; }
    ask(net, NET_CLOSE, {socket});
    restart();
    return;
  }
  char why[120], answer[140];
  describe(result, why, sizeof why);
  os_print(OS_LOG_ERROR, "update from the network failed: %s", why);
  snprintf(answer, sizeof answer, "error %s\n", why);
  say(socket, answer);
  finish(result);
  listen_out(socket);
}

void tell_about(uint32_t socket) {                // кто-то в сети ищет плату
  struct { net_address from; char text[32]; } in;
  uint32_t ret[4];
  if (ask(net, NET_RECEIVE_FROM, {socket, 0}, nullptr, 0, &in, sizeof in, ret) != OS_OK) return;
  if (ret[0] < 9 || memcmp(in.text, "VDAC4 OS?", 9)) return;
  slots_info me = {};
  net_info info = {};
  ask(slots, SLOTS_INFO, {0}, nullptr, 0, &me, sizeof me);
  ask(net, NET_INFO, {0}, nullptr, 0, &info, sizeof info);
  struct { net_address to; char text[120]; } out;
  out.to = in.from;
  const int size = snprintf(out.text, sizeof out.text, "VDAC4 OS %s %s %08X %02X%02X%02X%02X%02X%02X\n", info.name, me.version, static_cast<unsigned>(me.build), info.mac[0], info.mac[1],
                            info.mac[2], info.mac[3], info.mac[4], info.mac[5]);
  ask(net, NET_SEND_TO, {socket}, &out, sizeof out.to + size);
}

// Ждать гостей, пока приём не выключат. Вернулась — что-то не так с сетью или приём переключили.
void serve(uint32_t mark) {
  uint32_t ret[4], tcp = 0, udp = 0;
  if (ask(net, NET_OPEN, {NET_TCP}, nullptr, 0, nullptr, 0, ret) == OS_OK) tcp = ret[0];
  if (ask(net, NET_OPEN, {NET_UDP}, nullptr, 0, nullptr, 0, ret) == OS_OK) udp = ret[0];
  bool good = tcp && udp && ask(net, NET_BIND, {tcp, UPDATE_PORT}) == OS_OK && ask(net, NET_LISTEN, {tcp, 2}) == OS_OK && ask(net, NET_BIND, {udp, UPDATE_PORT}) == OS_OK;
  while (good && changes == mark) {
    const net_want wants[2] = {{tcp, NET_CAN_RECEIVE}, {udp, NET_CAN_RECEIVE}};
    uint32_t ready[2] = {};
    const int status = ask(net, NET_READY, {2000}, wants, sizeof wants, ready, sizeof ready);
    if (status == OS_E_TIMEOUT) continue;
    good = status == OS_OK && !((ready[0] | ready[1]) & NET_FAILED);
    if (!good) break;
    if (ready[1] & NET_CAN_RECEIVE) tell_about(udp);
    if (ready[0] & NET_CAN_RECEIVE && ask(net, NET_ACCEPT, {tcp, 0}, nullptr, 0, nullptr, 0, ret) == OS_OK) {
      const uint32_t guest = ret[0];
      ask(net, NET_SET, {guest, NET_NO_DELAY, 1});
      talk(guest);
      ask(net, NET_CLOSE, {guest});
    }
  }
  if (tcp) ask(net, NET_CLOSE, {tcp});
  if (udp) ask(net, NET_CLOSE, {udp});
}

void run(void*) {
  for (;;) {
    const uint32_t mark = changes;
    char code[code_size + 1];
    if (!read_code(code)) { os_wait_word(&changes, mark, OS_FOREVER); continue; }
    serve(mark);
    if (changes == mark) os_sleep_ms(1000);       // служба net перезапускается
  }
}

}  // namespace

void lan_begin() {
  static os_thread thread;
  os_thread_start(&thread, run, nullptr, 16 * 1024, 4);
}

int lan_switch(uint32_t what, char code[code_size + 1]) {
  os_lock(&code_lock);
  // Не прочлась — не значит «выключено»: так и скажем, иначе человек поверил бы, что закрыл дверь, а она открыта.
  const int known = read_setting(code_key, code, code_size + 1);
  bool on = known == OS_OK && strlen(code) == code_size, changed = false;
  int status = known == OS_OK || known == OS_E_NOT_FOUND ? static_cast<int>(OS_OK) : known;
  if (status < 0 && what != UPDATE_LAN_NEW) {
    os_unlock(&code_lock);
    return status;
  }
  if (what == UPDATE_LAN_NEW || (what == UPDATE_LAN_ON && !on)) {
    static constexpr char letters[] = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";  // 32 знака без похожих: нет I, O, 0 и 1
    uint8_t random[code_size];
    os_random(random, sizeof random);
    for (uint32_t i = 0; i < code_size; ++i) code[i] = letters[random[i] & 31];
    code[code_size] = 0;
    status = put_setting(code_key, code, SETTINGS_SECRET);
    on = changed = status == OS_OK;
  } else if (what == UPDATE_LAN_OFF && on) {
    status = put_setting(code_key, nullptr);
    on = !(changed = status == OS_OK);
  }
  if (changed) { changes = changes + 1; os_wake_word(&changes, 1); }
  os_unlock(&code_lock);
  return status < 0 ? status : on;
}
