#include "box.hpp"
#include <stdlib.h>
#include <string.h>
#include "inside.h"

namespace files {
namespace {

// Модуль ушёл или перезапустился: архивы для него теперь незнакомы.
bool lost(int status) {
  switch (status) {
    case OS_E_TIMEOUT: case OS_E_STOPPED: case OS_E_RESTARTED: case OS_E_ABSENT: case OS_E_BAD_HANDLE: return true;
  }
  return false;
}
constexpr uint32_t patience = 10000;              // отвечает модуль сразу (INSIDE_PATIENCE): молчит — значит, с ним что-то не так

}  // namespace

// Итог: OS_OK, not_yet или ошибка. Файл — не архив, — и ошибка та же, какой ответил диск.
int Box::ask(uint32_t code, const Job& job, uint32_t from, void* out, uint32_t room, os_call& call) {
  const char* const rest = job.path[job.box.length] ? job.path + job.box.length : "/";
  memcpy(path_, job.path, job.box.length);
  path_[job.box.length] = 0;
  strcpy(path_ + job.box.length + 1, rest);
  call = {};
  call.code = code;
  call.arg[0] = from;
  memcpy(&call.arg[1], job.box.about, sizeof job.box.about);
  call.in = path_;
  call.in_size = job.box.length + 1 + strlen(rest);
  call.out = out;
  call.out_size = room;
  call.timeout_ms = patience;
  const int status = os_do_call(port_, &call);
  if (status == INSIDE_LATER) return not_yet;
  return lost(status) ? job.box.was : status;    // OS_E_ABSENT — это не архив
}

int Box::open(const Job& job, File*& file) {
  os_call call;
  const int status = ask(INSIDE_OPEN, job, 0, nullptr, 0, call);
  if (status < 0) return status;
  Packed* const opened = static_cast<Packed*>(calloc(1, sizeof(Packed)));
  if (!opened) {
    os_call end = {};
    end.code = INSIDE_CLOSE;
    end.arg[0] = call.ret[0];
    end.timeout_ms = patience;
    os_do_call(port_, &end);
    return OS_E_NO_MEMORY;
  }
  opened->packed = call.ret[0];
  opened->size = opened->valid = static_cast<uint64_t>(call.ret[2]) << 32 | call.ret[1];
  file = opened;
  return OS_OK;
}
int Box::close(File* file) {
  os_call call = {};
  call.code = INSIDE_CLOSE;
  call.arg[0] = static_cast<Packed*>(file)->packed;
  call.timeout_ms = patience;
  os_do_call(port_, &call);
  free(file);
  return OS_OK;
}
int Box::get(File& file, uint64_t at, void* to, uint32_t size) {
  os_call call = {};
  call.code = INSIDE_READ;
  call.arg[0] = static_cast<Packed&>(file).packed;
  call.arg[1] = static_cast<uint32_t>(at);
  call.arg[2] = static_cast<uint32_t>(at >> 32);
  call.out = to;
  call.out_size = size;
  call.timeout_ms = patience;
  const int status = os_do_call(port_, &call);
  if (status == INSIDE_LATER) return not_yet;
  if (lost(status)) return file.dead = OS_E_NO_MEDIA;
  return status < 0 ? status : static_cast<int>(call.ret[0] < size ? call.ret[0] : size);
}

int Box::with_path(const Job& job, uint32_t ret[4], bool& more) {
  const os_request& r = job.request;
  if (r.code != FILES_STAT && r.code != FILES_LIST) return OS_E_READ_ONLY;
  const bool list = r.code == FILES_LIST;
  os_call call;
  const int status = list ? ask(INSIDE_LIST, job, r.arg[0], buffer(), static_cast<uint32_t>(r.out_size < chunk ? r.out_size : chunk), call)
                          : ask(INSIDE_LOOK, job, 0, nullptr, 0, call);
  if (status == not_yet) { more = true; return OS_OK; }
  if (status < 0) return status;
  memcpy(ret, call.ret, sizeof call.ret);
  if (!list) ret[0] |= FILES_READ_ONLY;
  const int stored = list && call.out_done ? os_store(r.token, 0, buffer(), call.out_done) : static_cast<int>(OS_OK);
  return stored < 0 ? stored : static_cast<int>(OS_OK);
}

}  // namespace files
