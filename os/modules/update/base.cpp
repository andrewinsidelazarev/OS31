#include "base.hpp"
#include <cstdio>
#include "files.h"
#include "guard.hpp"
#include "net.h"
#include "screen.h"
#include "settings.h"
#include "tls.h"

int slots, settings, net, tls, files, screen;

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

int read_setting(const char* key, char* to, size_t room) {
  uint32_t got;
  const int status = ask(settings, SETTINGS_GET, {}, key, strlen(key), to, room - 1, nullptr, &got);
  to[status == OS_OK ? got : 0] = 0;
  return status;
}
bool get_setting(const char* key, char* to, size_t room) { return read_setting(key, to, room) == OS_OK; }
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
uint32_t crc32(uint32_t sum, const uint8_t* data, uint32_t size) {
  sum = ~sum;
  while (size--) {
    sum ^= *data++;
    for (int i = 0; i < 8; ++i) sum = sum >> 1 ^ (sum & 1 ? 0xEDB88320u : 0);
  }
  return ~sum;
}

bool online() {
  net_info info;
  for (uint32_t i = 0; ask(net, NET_INFO, {i}, nullptr, 0, &info, sizeof info) == OS_OK; ++i) if (info.flags & NET_ONLINE) return true;
  return false;
}

void describe(const Result& r, char* to, size_t room) {
  const char* text = nullptr;
  if (r.status == OS_E_BUSY) text = "the system is busy, wait for the other operation to finish";
  else if (r.status == OS_E_NOT_FOUND) text = "there is no other version to return to";
  else if (r.status != OS_OK && r.status != OS_E_IO) { snprintf(to, room, "error %d", r.status); return; }
  else switch (r.status ? r.why : 0) {
    case 0: text = ""; break;
    case NET_E_REFUSED: text = "the server does not accept connections"; break;
    case NET_E_RESET: case TLS_E_CUT: text = "the connection was cut"; break;
    case NET_E_LOST: text = "the other side does not answer"; break;
    case NET_E_NO_WAY: case NET_E_NO_DNS: text = "the network is not connected"; break;
    case NET_E_FORBIDDEN: text = "updates are not allowed to use the Internet: Settings, Network, Program access"; break;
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
      else if (no_room(r)) text = "there is not enough free space on the internal disk of the board";
      else { snprintf(to, room, "the file cannot be read, error -%u", static_cast<unsigned>(r.more)); return; }
      break;
    case UPDATE_E_SOURCE: text = "the setting update.source is not an https address"; break;
    case UPDATE_E_OLDER: text = "this release is older than the OS that is installed"; break;
    case UPDATE_E_CHANGED: text = "the server has another release by now. Check for updates again"; break;
    case UPDATE_E_NOT_CORE: text = "this is not an OS core for Tang, or it is damaged"; break;
    case UPDATE_E_CORE:
      text = r.more == SCREEN_CORE_FLASH ? "the flash memory of Tang failed" : r.more == SCREEN_CORE_RETURNED ? "the new core of Tang does not work, the previous one is back"
             : r.more == SCREEN_CORE_SILENT ? "the new core of Tang does not work, and the previous one is not restored" : "Tang does not answer or is busy with another core";
      break;
    default: snprintf(to, room, "connection error %u", static_cast<unsigned>(r.why)); return;
  }
  snprintf(to, room, "%s", text);
}

// ---- Чем занята служба ----

static os_mutex lock;
static uint32_t phase_now, done_now, total_now;
static bool placed;                       // последним делом было ставить версию, а не спрашивать о ней
static Result last_result;
static int reservation = -1;                      // у текущего дела от protect до finish либо перезагрузки
static uint32_t purpose;

bool claim(uint32_t next) {
  os_lock(&lock);
  const bool free_now = phase_now == UPDATE_IDLE;
  if (free_now) { phase_now = next; done_now = total_now = 0; last_result = {}; placed = true; }
  os_unlock(&lock);
  return free_now;
}
int protect(uint32_t reason) {
  const int handle = take_files_guard(reason);
  if (handle < 0) { finish({handle}); return handle; }
  reservation = handle;
  purpose = reason;
  return OS_OK;
}
Result still_protected() { return {check_files_guard(reservation, purpose)}; }
void only_asking() { os_lock(&lock); placed = false; os_unlock(&lock); }
namespace {
net_flow tale;                            // рассказ о передаче; way 0 — рассказывать не о чем
uint32_t tale_told;

void tell(uint32_t state) {
  uint32_t ret[4] = {};
  tale.state = static_cast<uint8_t>(state);
  tale_told = now_ms();
  // Ответа не вышло — и ладно: виджет не стоит того, чтобы из-за него остановилось обновление.
  if (ask(net, NET_FLOW, {}, &tale, sizeof tale, nullptr, 0, ret) == OS_OK) tale.number = ret[0];
}
void tell_moved(uint32_t done) {
  if (!tale.way) return;
  tale.done[0] = done;
  if (now_ms() - tale_told >= 250) tell(NET_FLOW_RUNS);
}
}  // namespace

void carry(const net_address* from, const char* host) {
  tale = {};
  snprintf(tale.host, sizeof tale.host, "%s", host);
  tale.way = NET_COMES;
  if (from) tale.peer = *from;
}
void carry_name(const char* name, uint32_t size) {
  snprintf(tale.name, sizeof tale.name, "%s", name);
  tale.total[0] = size;
}
void carried(const Result& result) {
  // Ошибки сети и защищённого соединения — обрыв. Остальное случилось уже у нас, и связь тут ни при чём.
  const bool ours = result.status != OS_E_IO || result.why >= UPDATE_E_SERVER;
  if (tale.way && tale.number) tell(result.good() ? NET_FLOW_DONE : no_room(result) ? NET_FLOW_FULL : ours ? NET_FLOW_FAILED : NET_FLOW_BROKEN);
  tale = {};
}
void set_phase(uint32_t next, uint32_t total) { os_lock(&lock); phase_now = next; done_now = 0; total_now = total; os_unlock(&lock); }
void progress(uint32_t done) { os_lock(&lock); done_now = done; os_unlock(&lock); tell_moved(done); }
void finish(const Result& result) {
  // Пока снимаем защиту, claim не отдаст место следующему делу. Вызов files — без замка.
  drop_files_guard(reservation);
  reservation = -1;
  os_lock(&lock);
  phase_now = UPDATE_IDLE;
  last_result = result;
  os_unlock(&lock);
}
uint32_t phase() { os_lock(&lock); const uint32_t now = phase_now; os_unlock(&lock); return now; }

void fill_state(update_state& to) {
  os_lock(&lock);
  to.phase = phase_now; to.done = done_now; to.total = total_now;
  to.placed = placed;
  const Result r = last_result;
  os_unlock(&lock);
  to.status = r.status; to.why = r.why; to.more = r.more;
  describe(r, to.text, sizeof to.text);
}

Result save_disks() {
  Result result;
  for (uint32_t i = 0; ; ++i) {                   // записанное на диски Evo может ещё лежать в памяти службы files
    files_volume v;
    const int found = ask(files, FILES_VOLUME, {i}, nullptr, 0, &v, sizeof v);
    if (found == OS_E_NOT_FOUND) return result;
    if (found != OS_OK) return {found};
    if (v.state != FILES_VOLUME_READY) continue;
    char name[sizeof v.name + 1];
    snprintf(name, sizeof name, "/%s", v.name);
    const int status = ask(files, FILES_FLUSH, {}, name, strlen(name));
    if (status != OS_OK) {
      os_print(OS_LOG_ERROR, "volume %s not saved: error %d", name, status);
      if (status == OS_E_BUSY) result = {status};
      else if (result.good()) result = bad(UPDATE_E_FILE, static_cast<uint32_t>(-status));
    }
  }
}
void restart() {
  set_phase(UPDATE_RESTARTING);
  os_print(OS_LOG_INFO, "restarting");
  os_sleep_ms(1000);                              // консоль и компьютер в сети успеют узнать, что всё получилось
  const int status = ask(slots, SLOTS_RESTART, {});
  // При штатном сбросе ответа не будет, при отказе не оставляем другие службы заблокированными.
  finish(status == OS_OK ? bad(UPDATE_E_FLASH) : Result{status});
}
