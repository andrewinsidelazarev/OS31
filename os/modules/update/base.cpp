#include "base.hpp"
#include <cstdio>
#include "files.h"
#include "net.h"
#include "settings.h"
#include "tls.h"

int slots, settings, net, tls, files;

int ask(int handle, uint32_t code, Numbers arg, const void* in, uint32_t in_size, void* out, uint32_t out_size, uint32_t* ret, uint32_t* got) {
  os_call c;
  int status;
  do {
    c = {};
    c.code = code;
    memcpy(c.arg, arg.value, sizeof c.arg);
    c.in = in; c.in_size = in_size;
    c.out = out; c.out_size = out_size;
    c.timeout_ms = OS_FOREVER;
    status = os_do_call(handle, &c);
  } while (status == OS_E_RESTARTED && handle != net && handle != tls);
  if (ret) memcpy(ret, c.ret, sizeof c.ret);
  if (got) *got = c.out_done;
  return status;
}

Result ask_network(int handle, uint32_t code, Numbers arg, const void* in, uint32_t in_size, void* out, uint32_t out_size, uint32_t* ret) {
  uint32_t own[4];
  if (!ret) ret = own;
  const int status = ask(handle, code, arg, in, in_size, out, out_size, ret);
  if (status == OS_OK) return {};
  if (status == OS_E_IO) return bad(ret[0], ret[1]);
  return bad(NET_E_LOST);                         // вышло время или служба сети перезапустилась
}

bool get_setting(const char* key, char* to, size_t room) {
  uint32_t got;
  const int status = ask(settings, SETTINGS_GET, {}, key, strlen(key), to, room - 1, nullptr, &got);
  to[status == OS_OK ? got : 0] = 0;
  return status == OS_OK;
}
int put_setting(const char* key, const char* value, uint32_t flags) {
  if (!value) return ask(settings, SETTINGS_REMOVE, {}, key, strlen(key));
  char both[SETTINGS_KEY_SIZE + SETTINGS_VALUE_SIZE];
  const int size = snprintf(both, sizeof both, "%s%c%s", key, 0, value);
  return size >= static_cast<int>(sizeof both) ? static_cast<int>(OS_E_TOO_BIG) : ask(settings, SETTINGS_SET, {flags}, both, size);
}

char* cut(char*& rest, char end) {
  char* const part = rest;
  while (*rest && *rest != end) ++rest;
  if (*rest) *rest++ = 0;
  return part;
}
uint32_t now_ms() { return static_cast<uint32_t>(os_clock_us() / 1000); }

bool online() {
  net_info info;
  for (uint32_t i = 0; ask(net, NET_INFO, {i}, nullptr, 0, &info, sizeof info) == OS_OK; ++i) if (info.flags & NET_ONLINE) return true;
  return false;
}

void describe(const Result& r, char* to, size_t room) {
  const char* text = nullptr;
  if (r.status == OS_E_BUSY) text = "another update is in progress";
  else if (r.status == OS_E_NOT_FOUND) text = "there is no other version to return to";
  else if (r.status != OS_OK && r.status != OS_E_IO) { snprintf(to, room, "error %d", r.status); return; }
  else switch (r.status ? r.why : 0) {
    case 0: text = ""; break;
    case NET_E_REFUSED: text = "the server does not accept connections"; break;
    case NET_E_RESET: case TLS_E_CUT: text = "the connection was cut"; break;
    case NET_E_LOST: text = "the other side does not answer"; break;
    case NET_E_NO_WAY: case NET_E_NO_DNS: text = "the network is not connected"; break;
    case NET_E_PROXY: text = r.more == 407 ? "the proxy server wants a name and a password" : r.more ? "the proxy server refused" : "the proxy server does not answer"; break;
    case NET_E_NO_NAME: text = "the server name was not found"; break;
    case TLS_E_NO_TIME: text = "the OS does not know the time yet, so the server certificate cannot be checked"; break;
    case TLS_E_NOT_TRUSTED: case TLS_E_EXPIRED: case TLS_E_TOO_EARLY: case TLS_E_OTHER_NAME: case TLS_E_BAD_CERTIFICATE:
      text = "the server certificate is not trusted. Details: tls SERVER"; break;
    case UPDATE_E_SERVER: snprintf(to, room, "the server answered with error %u", static_cast<unsigned>(r.more)); return;
    case UPDATE_E_NOTHING: text = "no release is published on the server"; break;
    case UPDATE_E_ANSWER: text = "the server answer is not a release description"; break;
    case UPDATE_E_NOT_RELEASE: text = "this is not an OS release, or it is damaged"; break;
    case UPDATE_E_OTHER_CHIP: text = "this release is for another board"; break;
    case UPDATE_E_OTHER_LAYOUT: text = "this release needs another flash layout: install it over USB"; break;
    case UPDATE_E_SHORT: text = "the file ends too early"; break;
    case UPDATE_E_SPOILED: text = "the checksum does not match: the data is damaged"; break;
    case UPDATE_E_FLASH: text = "the flash memory failed"; break;
    case UPDATE_E_FILE:
      if (r.more == static_cast<uint32_t>(-OS_E_NOT_FOUND)) text = "no such file";
      else { snprintf(to, room, "the file cannot be read, error -%u", static_cast<unsigned>(r.more)); return; }
      break;
    case UPDATE_E_SOURCE: text = "the setting update.source is not an https address"; break;
    default: snprintf(to, room, "connection error %u", static_cast<unsigned>(r.why)); return;
  }
  snprintf(to, room, "%s", text);
}

// ---- Чем занята служба ----

static os_mutex lock;
static uint32_t phase_now, done_now, total_now;
static Result last_result;

bool claim(uint32_t next) {
  os_lock(&lock);
  const bool free_now = phase_now == UPDATE_IDLE;
  if (free_now) { phase_now = next; done_now = total_now = 0; last_result = {}; }
  os_unlock(&lock);
  return free_now;
}
void set_phase(uint32_t next, uint32_t total) { os_lock(&lock); phase_now = next; done_now = 0; total_now = total; os_unlock(&lock); }
void progress(uint32_t done) { os_lock(&lock); done_now = done; os_unlock(&lock); }
void finish(const Result& result) { os_lock(&lock); phase_now = UPDATE_IDLE; last_result = result; os_unlock(&lock); }
uint32_t phase() { os_lock(&lock); const uint32_t now = phase_now; os_unlock(&lock); return now; }

void fill_state(update_state& to) {
  os_lock(&lock);
  to.phase = phase_now; to.done = done_now; to.total = total_now;
  const Result r = last_result;
  os_unlock(&lock);
  to.status = r.status; to.why = r.why; to.more = r.more;
  describe(r, to.text, sizeof to.text);
}

void restart() {
  set_phase(UPDATE_RESTARTING);
  for (uint32_t i = 0; ; ++i) {                   // записанное на диски Evo может ещё лежать в памяти службы files
    files_volume v;
    if (ask(files, FILES_VOLUME, {i}, nullptr, 0, &v, sizeof v) != OS_OK) break;
    if (v.state != FILES_VOLUME_READY) continue;
    char name[sizeof v.name + 1];
    snprintf(name, sizeof name, "/%s", v.name);
    ask(files, FILES_FLUSH, {}, name, strlen(name));
  }
  os_print(OS_LOG_INFO, "restarting");
  os_sleep_ms(1000);                              // консоль и компьютер в сети успеют узнать, что всё получилось
  ask(slots, SLOTS_RESTART, {});
}
