// Вызовы, на которые нельзя ответить сразу: общее для служб net и tls.
//
// Каждый такой вызов становится ожиданием (Wait). После любого события служба пробует довести его до конца: пришли
// данные — отдать, появилось место — взять ещё, вышел срок — сказать об этом. Поэтому поток у службы один, а ждать
// могут сразу многие.
#pragma once
#include <cstdlib>
#include "net.h"
#include "os.h"
#include "waiters.hpp"

namespace waits {

struct Answer { int status; uint32_t ret[4]; };
constexpr Answer done(uint32_t a = 0, uint32_t b = 0) { return {OS_OK, {a, b}}; }
constexpr Answer failed(int status) { return {status, {}}; }
constexpr Answer refused(uint32_t why, uint32_t more = 0) { return {OS_E_IO, {why, more}}; }
constexpr Answer pending = {1, {}};       // ещё не получилось: ждать дальше
constexpr Answer answered = {2, {}};      // ответ клиенту уже ушёл

inline void reply(uint32_t token, const Answer& answer) { if (answer.status <= 0) os_reply(token, answer.status, answer.ret, nullptr, 0); }

struct Wait {
  Wait* next;
  uint32_t token, client, code, socket, flags, size, done;  // size — сколько байтов данных в вызове, done — сколько уже передано
  bool endless;
  uint32_t deadline;
  net_want* wants;                        // NET_READY: о каких сокетах спросили, их size штук

  bool late(uint32_t now) const { return !endless && static_cast<int32_t>(deadline - now) <= 0; }
};

inline Wait wait_for(const os_request& r) {
  Wait w = {};
  w.token = r.token;
  w.client = r.client;
  w.code = r.code;
  w.socket = r.arg[0];
  return w;
}

// W — Wait или его потомок без указателей на память, limit — сколько ожиданий держать.
template <class W, int limit>
class Queue {
 public:
  bool dirty = false;                     // что-то случилось: проверить ожидания

  // Попытку сделает ближайший advance().
  void start(W& wait, uint32_t ms, uint32_t now) {
    if (count_ >= limit) sweep();
    wait.endless = ms == OS_FOREVER;
    wait.deadline = now + ms;
    W* const w = count_ < limit ? static_cast<W*>(malloc(sizeof(W))) : nullptr;
    if (!w) { free(wait.wants); reply(wait.token, failed(OS_E_FULL)); return; }
    *w = wait;
    w->next = nullptr;
    Wait** last = &first_;                // по порядку прихода
    while (*last) last = &(*last)->next;
    *last = w;
    ++count_;
    dirty = true;
  }

  // Пройти по всем ожиданиям: attempt(W&) говорит, что вышло.
  template <class Attempt> void attempt_all(Attempt attempt) {
    for (Wait** link = &first_; *link; ) {
      const Answer answer = attempt(*static_cast<W*>(*link));
      if (answer.status == pending.status) { link = &(*link)->next; continue; }
      reply((*link)->token, answer);
      remove(link);
    }
  }
  // Ответить тем, чей срок вышел. NET_READY сам знает, что в этом случае сказать.
  template <class Attempt> void expire(uint32_t now, Attempt attempt) {
    for (Wait** link = &first_; *link; ) {
      W& w = *static_cast<W*>(*link);
      if (!w.late(now)) { link = &w.next; continue; }
      if (w.code == NET_READY) {
        const Answer answer = attempt(w);
        if (answer.status == pending.status) { link = &w.next; continue; }
        reply(w.token, answer);
      } else {
        reply(w.token, w.code == NET_SEND && w.done ? waits::done(w.done) : failed(OS_E_TIMEOUT));
      }
      remove(link);
    }
  }
  uint32_t left(uint32_t now) const {     // сколько мс до ближайшего срока
    uint32_t least = OS_FOREVER;
    for (const Wait* w = first_; w; w = w->next) {
      if (w->endless) continue;
      const uint32_t ms = w->late(now) ? 0 : w->deadline - now;
      if (ms < least) least = ms;
    }
    return least;
  }

  template <class Action> void each(Action action) { for (Wait* w = first_; w; w = w->next) action(*static_cast<W*>(w)); }
  // Раньше этот же сокет взялся заполнять другой поток: его слова не перебивать.
  bool sending_before(const Wait& w) const {
    for (const Wait* other = first_; other && other != &w; other = other->next) if (other->code == NET_SEND && other->socket == w.socket) return true;
    return false;
  }
  bool sending(uint32_t socket) const {
    for (const Wait* w = first_; w; w = w->next) if (w->code == NET_SEND && w->socket == socket) return true;
    return false;
  }

 private:
  Wait* first_ = nullptr;
  int count_ = 0;

  void remove(Wait** link) {
    W* const w = static_cast<W*>(*link);
    *link = w->next;
    free(w->wants);
    free(w);
    --count_;
  }
  // Выбросить вызовы, которых клиенты уже не ждут (waiters.hpp).
  void sweep() {
    for (Wait** link = &first_; *link; ) {
      if (abandoned((*link)->token)) remove(link);
      else link = &(*link)->next;
    }
  }
};

// ---- NET_READY ----

constexpr uint32_t want_limit = 64;

inline Answer start_ready(Wait& w, const os_request& r) {
  const uint32_t count = r.in_size / sizeof(net_want);
  if (!count || count > want_limit || r.in_size % sizeof(net_want) || r.out_size < count * 4) return failed(OS_E_BAD_VALUE);
  w.wants = static_cast<net_want*>(malloc(r.in_size));
  if (!w.wants) return failed(OS_E_NO_MEMORY);
  if (os_fetch(r.token, 0, w.wants, r.in_size) != static_cast<int>(r.in_size)) { free(w.wants); return failed(OS_E_BAD_HANDLE); }
  w.size = count;
  return pending;
}
// ready_of(сокет) — что у него готово; нет такого — NET_FAILED.
template <class ReadyOf> Answer ready_more(const Wait& w, uint32_t now, ReadyOf ready_of) {
  uint32_t masks[want_limit], count = 0;
  for (uint32_t i = 0; i < w.size; ++i) {
    masks[i] = ready_of(w.wants[i].socket) & (w.wants[i].what | NET_FAILED);
    count += masks[i] != 0;
  }
  if (!count && !w.late(now)) return pending;
  if (os_store(w.token, 0, masks, w.size * sizeof *masks) < 0) return failed(OS_E_BAD_HANDLE);
  return done(count);                     // срок вышел, а готовых нет — это не ошибка, а ноль
}

// ---- NET_WATCH сокета ----

struct Watch {
  int port;                               // порт программы для событий; 0 — не следит
  uint32_t what, told;                    // о чём просила сообщать; о чём уже сказано

  void set(int new_port, uint32_t mask) { close(); port = new_port; what = mask | NET_FAILED; told = 0; }
  void close() { if (port) os_close(port); port = 0; }
  // Сказать о том, что стало готово. false — очередь программы полна: повторить позже.
  bool tell(uint32_t socket, uint32_t ready) {
    if (!port) return true;
    const uint32_t mask = ready & what, fresh = mask & ~told, arg[4] = {socket, mask};
    if (fresh && os_post(port, NET_SOCKET, arg) == OS_E_FULL) return false;
    told = mask;
    return true;
  }
};

}  // namespace waits
