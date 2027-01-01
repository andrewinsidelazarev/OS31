#include "guard.hpp"
#include "store.hpp"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

namespace files {
struct Activity {
  Activity* next;
  files_guard info;
  bool stop;
};

namespace {
// Один замок для регистрации работ и TAKE. Нет ожидания диска или чужой службы под замком.
// Номер работы независим от номера проверки и от PID. Смена владельца делает старый STOP бесполезным.
env::Mutex lock;
Activity* list;
uint32_t serial = static_cast<uint32_t>(os_clock_us());
uint32_t client;
files_guard held;

void identify(files_guard& info, const os_request& r, uint32_t operation) {
  info.process = r.process;
  info.operation = operation;
  if (!++serial) ++serial;
  info.cookie = serial;
  strncpy(info.name, r.from, sizeof info.name - 1);
}

bool background(const Job& job, const char* disk, bool write) {
  const os_request& r = job.request;
  const bool system = !strcmp(disk, "sys");
  if (system && !write) return true;             // общие файлы самой ОС
  if (r.kind != OS_KIND_SERVICE) return false;
  const char* name = r.from;
  if (write) return system && (!strcmp(name, "settings") || !strcmp(name, "lastlog") || !strcmp(name, "update"));
  if (!strcmp(name, "formats")) return (r.arg[0] & FILES_OUTSIDE) || !strncmp(job.path, "/SYSTEM31/", 10);
  return !strcmp(name, "library") || !strcmp(name, "programs") || !strcmp(name, "shell") ||
         !strcmp(name, "evodisk") || !strcmp(name, "zifi") || !strcmp(name, "preferences");
}

// Установщик, загрузчик игры и WC держат исходный файл открытым и при TAKE.
bool source(uint32_t reason, uint32_t process, const files_guard& work) {
  return work.operation == FILES_BUSY_READ && work.process == process &&
         (reason == FILES_BUSY_UPDATE || reason == FILES_BUSY_CORE || reason == FILES_BUSY_EVO || reason == FILES_BUSY_WC);
}

int operate(const os_request& r, files_guard& out) {
  env::Guard guard(lock);
  const uint32_t arg = r.arg[1];
  switch (r.arg[0]) {
    case FILES_GUARD_TAKE:
      if (arg < FILES_BUSY_RESTART || arg > FILES_BUSY_SYSTEM) return OS_E_BAD_VALUE;
      if (client) return OS_E_BUSY;
      for (Activity* a = list; a; a = a->next) if (!source(arg, r.process, a->info)) return OS_E_BUSY;
      client = r.client;
      held = {};
      identify(held, r, arg);
      held.count = 1;
      return OS_OK;
    case FILES_GUARD_DROP:
      if (client != r.client) return OS_E_DENIED;
      client = 0;
      return OS_OK;
    case FILES_GUARD_LOOK: {
      if (r.out_size < sizeof out) return OS_E_TOO_BIG;
      if (client) { out = held; return OS_OK; }
      if (!list) return OS_E_NOT_FOUND;
      uint32_t count = 0;
      const Activity* first = list;
      for (Activity* a = list; a; a = a->next) {
        ++count;
        // Если всё равно придётся ждать, нет смысла предлагать прервать проверку.
        if (first->info.can_stop && !a->info.can_stop) first = a;
      }
      out = first->info;
      out.count = count;
      return OS_OK;
    }
    case FILES_GUARD_STOP:
      if (!arg) return OS_E_BAD_VALUE;
      if (client && arg == held.cookie) return OS_E_DENIED;
      for (Activity* a = list; a; a = a->next) if (arg == a->info.cookie) {
        if (!a->info.can_stop) return OS_E_DENIED;
        a->stop = true;
        return OS_OK;
      }
      return OS_E_NOT_FOUND;
  }
  return OS_E_BAD_VALUE;
}
}  // namespace

int guard_call(const os_request& r) {
  if (r.kind != OS_KIND_SERVICE) return OS_E_DENIED;
  if (os_right(r.token, "system.update") != 1 &&
      (r.arg[0] == FILES_GUARD_STOP || (os_right(r.token, "disk") != 1 && os_right(r.token, "screen.core") != 1))) return OS_E_DENIED;
  if (r.in_size) return OS_E_BAD_VALUE;
  files_guard out = {};
  const int status = operate(r, out);
  if (status != OS_OK || r.arg[0] != FILES_GUARD_LOOK) return status;
  const int sent = os_store(r.token, 0, &out, sizeof out);
  return sent < 0 ? sent : static_cast<int>(OS_OK);
}

void guard_leave(uint32_t gone) {
  env::Guard guard(lock);
  if (client == gone) client = 0;
}

int begin_activity(Job& job, const char* disk, bool write) {
  const os_request& r = job.request;
  uint32_t kind;
  if (r.code == FILES_AUDIT_START) {
    kind = r.arg[0] & FILES_AUDIT_SURFACE ? FILES_BUSY_SURFACE :
           r.arg[0] & FILES_AUDIT_REPAIR ? FILES_BUSY_REPAIR : FILES_BUSY_CHECK;
  } else if (r.code == FILES_FORMAT_START) {
    kind = FILES_BUSY_FORMAT;
  } else {
    // READ, WRITE, RESIZE и SYNC покрывает запись самого открытого файла до конца CLOSE.
    if ((!write && r.code != FILES_OPEN) || background(job, disk, write)) return OS_OK;
    kind = write ? FILES_BUSY_WRITE : FILES_BUSY_READ;
  }
  auto* work = static_cast<Activity*>(calloc(1, sizeof(Activity)));
  if (!work) return OS_E_NO_MEMORY;
  if (job.part) snprintf(work->info.volume, sizeof work->info.volume, "%s-p%u", disk, static_cast<unsigned>(job.part + 1));
  else strncpy(work->info.volume, disk, sizeof work->info.volume - 1);
  {
    env::Guard guard(lock);
    identify(work->info, r, kind);
    if (!client || source(held.operation, held.process, work->info)) {
      work->next = list;
      job.activity = list = work;
      return OS_OK;
    }
  }
  free(work);
  return OS_E_BUSY;
}

void end_activity(Activity*& work) {
  if (!work) return;
  {
    env::Guard guard(lock);
    for (Activity** link = &list; *link; link = &(*link)->next) if (*link == work) { *link = work->next; break; }
  }
  free(work);
  work = nullptr;
}

void audit_started(Activity* work) {
  if (!work) return;
  env::Guard guard(lock);
  work->info.can_stop = work->info.operation == FILES_BUSY_CHECK || work->info.operation == FILES_BUSY_SURFACE;
}

bool audit_stopped(Activity* work, uint32_t permille) {
  if (!work) return false;
  env::Guard guard(lock);
  work->info.permille = permille;
  return work->stop;
}
}  // namespace files
