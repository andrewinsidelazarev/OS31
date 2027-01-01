// Служба update: обновление ОС (abi/update.h).
//
// Потоков три. Главный отвечает на вызовы. Рабочий делает долгое: спрашивает сервер, ставит, проверяет новую версию после
// запуска. Третий ждёт выпуск из домашней сети (lan.cpp). Дело у них всегда одно: claim() в base.cpp.
#include "base.hpp"
#include "core.hpp"
#include "files.h"
#include "install.hpp"
#include "lan.hpp"
#include "server.hpp"
#include "trial.hpp"

namespace {

enum Job : uint32_t { None, Trial, Check, FromServer, FromFile, Back };
volatile uint32_t job;                            // что делать рабочему потоку
uint32_t asker;                                   // Check: чей вызов ждёт ответа
uint32_t agreed;                                  // FromServer: на какую сборку человек согласился; 0 — на любую
char path[1024];
slots_info me;

void order(Job what) { job = what; os_wake_word(&job, 1); }

void end(const Result& result, const char* what) {
  if (result.good() && !result.core) { restart(); return; }
  if (result.good()) { finish(result); return; }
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
        Result r = server_ask(release);
        if (r.good() && agreed && release.offer.build != agreed) r = bad(UPDATE_E_CHANGED);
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
  // Спросить сервер (UPDATE_CHECK) — уже поход в сеть от имени ОС: чужой программе и это нельзя.
  if (!allowed && (r.code == UPDATE_CHECK || (r.code == UPDATE_TANG ? r.arg[0] != UPDATE_TANG_SHOW : r.code >= UPDATE_INSTALL && r.code <= UPDATE_LAN))) { os_reply(r.token, OS_E_DENIED, ret, nullptr, 0); return; }
  switch (r.code) {
    case UPDATE_STATE: {
      static update_state state;
      state_of(state);
      os_reply(r.token, OS_OK, ret, &state, sizeof state);
      return;
    }
    case UPDATE_CHECK:
      if (!claim(UPDATE_ASKING)) { status = OS_E_BUSY; break; }
      only_asking();
      asker = r.token;
      order(Check);
      return;                                     // ответит рабочий поток
    case UPDATE_INSTALL:
      if (r.in_size >= sizeof path) { status = OS_E_TOO_BIG; break; }
      if (!claim(UPDATE_ASKING)) { status = OS_E_BUSY; break; }
      if ((status = protect(FILES_BUSY_UPDATE)) != OS_OK) break;
      if (r.in_size && os_fetch(r.token, 0, path, r.in_size) != static_cast<int>(r.in_size)) {
        status = OS_E_BAD_HANDLE;
        finish({status});
        break;
      }
      path[r.in_size] = 0;
      agreed = r.arg[0];
      order(*path ? FromFile : FromServer);
      break;
    case UPDATE_BACK: {
      slots_info other = {};
      if (!claim(UPDATE_ASKING)) { status = OS_E_BUSY; break; }
      if (ask(slots, SLOTS_INFO, {1}, nullptr, 0, &other, sizeof other) != OS_OK || other.state != SLOTS_GOOD) { status = OS_E_NOT_FOUND; finish({}); break; }
      if ((status = protect(FILES_BUSY_UPDATE)) != OS_OK) break;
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
    case UPDATE_TANG:
      if (r.arg[0] > UPDATE_TANG_KEEP) { status = OS_E_BAD_VALUE; break; }
      if (r.arg[0] == UPDATE_TANG_WRITE) {
        if (!claim(UPDATE_ASKING)) { status = OS_E_BUSY; break; }
        if ((status = protect(FILES_BUSY_CORE)) != OS_OK) break;
        core_keep();                              // не выйдет — второй раз сама ОС его не предложит
        memcpy(path, core_file, sizeof core_file);
        order(FromFile);
      } else if (phase() != UPDATE_IDLE) {
        status = OS_E_BUSY;                       // пока ядро пишут, экрана нет; а на пробе версия, может быть, ещё и не останется
      } else {
        if (r.arg[0] == UPDATE_TANG_KEEP) core_keep();
        const CoreFacts now = core_facts();
        ret[0] = now.state;
        ret[1] = now.written;
        ret[2] = now.good;
      }
      break;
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
  screen = os_open("screen");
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
