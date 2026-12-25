// Служба update: обновление ОС (abi/update.h).
//
// Потоков три. Главный отвечает на вызовы. Рабочий делает долгое: спрашивает сервер, ставит, проверяет новую версию после
// запуска. Третий ждёт выпуск из домашней сети (lan.cpp). Дело у них всегда одно: claim() в base.cpp.
#include "base.hpp"
#include "install.hpp"
#include "lan.hpp"
#include "server.hpp"
#include "trial.hpp"

namespace {

enum Job : uint32_t { None, Trial, Check, FromServer, FromFile, Back };
volatile uint32_t job;                            // что делать рабочему потоку
uint32_t asker;                                   // Check: чей вызов ждёт ответа
char path[1024];
slots_info me;

void order(Job what) { job = what; os_wake_word(&job, 1); }

void end(const Result& result, const char* what) {
  if (result.good()) { restart(); return; }
  char why[120];
  describe(result, why, sizeof why);
  os_print(OS_LOG_ERROR, "%s failed: %s", what, why);
  finish(result);
}

void work(void*) {
  static Release release;
  for (;;) {
    os_wait_word(&job, None, OS_FOREVER);
    const uint32_t now = job;
    job = None;
    switch (now) {
      case Trial: trial_run(); break;
      case Check: {
        const Result r = server_ask(release);
        const uint32_t ret[4] = {r.good() ? newer(release.offer.version, me.version) : r.why, r.more};
        finish(r);                                // раньше ответа: спросивший может сразу велеть ставить
        os_reply(asker, r.status, ret, r.good() ? &release.offer : nullptr, r.good() ? sizeof release.offer : 0);
        break;
      }
      case FromServer: {
        const Result r = server_ask(release);
        end(r.good() ? server_install(release) : r, "update from the server");
        break;
      }
      case FromFile: end(install_file(path), "update from a file"); break;
      case Back: end(go_back(), "return to the previous version"); break;
    }
  }
}

void state_of(update_state& to) {
  to = {};
  fill_state(to);
  memcpy(to.version, me.version, sizeof to.version);
  to.build = me.build;
  slots_info other = {};
  if (to.phase != UPDATE_LOADING && to.phase != UPDATE_CHECKING) ask(slots, SLOTS_INFO, {1}, nullptr, 0, &other, sizeof other);  // пока копию пишут, её нет
  memcpy(to.other_version, other.version, sizeof to.other_version);
  to.other_build = other.build;
  to.other_state = other.state;
  trial_last(to);
}

void answer(const os_request& r) {
  int status = OS_OK;
  uint32_t ret[4] = {};
  const bool allowed = os_right(r.token, "system.update") == 1;
  if (!allowed && r.code >= UPDATE_INSTALL && r.code <= UPDATE_LAN) { os_reply(r.token, OS_E_DENIED, ret, nullptr, 0); return; }
  switch (r.code) {
    case UPDATE_STATE: {
      static update_state state;
      state_of(state);
      os_reply(r.token, OS_OK, ret, &state, sizeof state);
      return;
    }
    case UPDATE_CHECK:
      if (!claim(UPDATE_ASKING)) { status = OS_E_BUSY; break; }
      asker = r.token;
      order(Check);
      return;                                     // ответит рабочий поток
    case UPDATE_INSTALL:
      if (r.in_size >= sizeof path) { status = OS_E_TOO_BIG; break; }
      if (!claim(UPDATE_ASKING)) { status = OS_E_BUSY; break; }
      if (r.in_size) os_fetch(r.token, 0, path, r.in_size);
      path[r.in_size] = 0;
      order(*path ? FromFile : FromServer);
      break;
    case UPDATE_BACK: {
      slots_info other = {};
      if (!claim(UPDATE_ASKING)) { status = OS_E_BUSY; break; }
      if (ask(slots, SLOTS_INFO, {1}, nullptr, 0, &other, sizeof other) != OS_OK || other.state != SLOTS_GOOD) { status = OS_E_NOT_FOUND; finish({}); break; }
      order(Back);
      break;
    }
    case UPDATE_LAN: {
      char code[code_size + 1];
      const int on = r.arg[0] > UPDATE_LAN_NEW ? static_cast<int>(OS_E_BAD_VALUE) : lan_switch(r.arg[0], code);
      if (on < 0) { status = on; break; }
      ret[0] = on;
      ret[1] = UPDATE_PORT;
      os_reply(r.token, OS_OK, ret, on ? code : nullptr, on ? code_size : 0);
      return;
    }
    default: status = OS_E_NO_OPERATION;
  }
  os_reply(r.token, status, ret, nullptr, 0);
}

}  // namespace

int main() {
  slots = os_open("slots");
  settings = os_open("settings");
  net = os_open("net");
  tls = os_open("tls");
  files = os_open("files");
  const int port = os_serve("update");
  if (slots < 0 || settings < 0 || port < 0) return 1;
  if (ask(slots, SLOTS_INFO, {0}, nullptr, 0, &me, sizeof me) != OS_OK) return 2;
  const bool trial = trial_begin();
  if (trial) { claim(UPDATE_TRIAL); job = Trial; }
  static os_thread worker;
  if (os_thread_start(&worker, work, nullptr, 32 * 1024, 4) < 0) return 3;
  lan_begin();
  for (;;) {
    os_request r;
    if (os_receive(port, &r, nullptr, 0, OS_FOREVER) < 0) continue;
    if (r.passed > 0) os_close(r.passed);
    if (r.token) answer(r);
  }
}
