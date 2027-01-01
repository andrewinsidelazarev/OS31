#include "shelf.hpp"
#include <string.h>
#include "paths.hpp"
#include "shelf.h"

namespace files {

Shelf::Shelf(const char* names, uint32_t count, uint32_t id, uint32_t owner, Holder holder, int port) : Store(names, id, owner, holder), port_(port) {
  files_volume views[volume_limit] = {};
  for (; count_ < count; ++count_, names += strlen(names) + 1) {
    strcpy(names_[count_], names);
    strcpy(views[count_].name, names);
    views[count_].state = FILES_VOLUME_READY;     // читать нечего: том готов сразу
    views[count_].system = FILES_SHELVES;
    views[count_].flags = FILES_VOLUME_READ_ONLY | FILES_VOLUME_SHELF;
  }
  show(views, count_);
}

int Shelf::part_of(const char* name, size_t length) const {
  for (uint32_t i = 0; i < count_; ++i) if (strlen(names_[i]) == length && !memcmp(names_[i], name, length)) return static_cast<int>(i);
  return -1;
}

int Shelf::ask(uint32_t code, uint32_t part, uint32_t from, const char* path, void* out, uint32_t room, os_call& call) {
  call = {};
  call.code = code;
  call.arg[0] = part;
  call.arg[1] = from;
  call.in = path;
  call.in_size = strlen(path);
  call.out = out;
  call.out_size = room;
  call.timeout_ms = 10000;                        // модуль ходит не на диск, а в память: молчит — значит, с ним что-то не так
  const int status = os_do_call(port_, &call);
  switch (status) {
    case OS_E_TIMEOUT: case OS_E_STOPPED: case OS_E_RESTARTED: case OS_E_ABSENT: case OS_E_BAD_HANDLE: return OS_E_NO_MEDIA;
  }
  return status;
}

int Shelf::look(uint32_t part, const char* path) {
  if (!path[1]) return FILES_IS_FOLDER;           // сам том
  os_call call;
  const int status = ask(SHELF_LOOK, part, 0, path, target_, link_text, call);
  if (status < 0) return status;
  target_[call.out_done] = 0;
  if (call.ret[0] == FILES_IS_LINK && (target_[0] != '/' || strlen(target_) != call.out_done || !good_target(target_))) return OS_E_NOT_FOUND;
  return static_cast<int>(call.ret[0]);
}
const char* Shelf::link_at(uint32_t part, const char* path) { return look(part, path) == FILES_IS_LINK ? target_ : nullptr; }

// Файлов здесь нет: на «не найдено» общая часть поищет ссылку и пойдёт по ней.
int Shelf::open(const Job& job, File*&) {
  const int kind = look(job.part, job.path);
  if (kind == FILES_IS_FOLDER) return OS_E_BAD_VALUE;
  if (kind < 0 && kind != OS_E_NOT_FOUND) return kind;
  return job.request.arg[0] & (FILES_CREATE | FILES_NEW) ? OS_E_READ_ONLY : OS_E_NOT_FOUND;
}

int Shelf::with_path(const Job& job, uint32_t ret[4], bool&) {
  const os_request& r = job.request;
  switch (r.code) {
    case FILES_CHECK: case FILES_FLUSH: case FILES_SPACE: return OS_OK;  // места полка не занимает: размер — ноль
    case FILES_STAT: {
      const int kind = look(job.part, job.path);
      if (kind < 0) return kind;
      if (kind == FILES_IS_LINK && !(r.arg[0] & FILES_ITSELF)) return OS_E_NOT_FOUND;
      ret[0] = static_cast<uint32_t>(kind) | FILES_READ_ONLY;
      return OS_OK;
    }
    case FILES_LIST: {
      os_call call;
      const int status = ask(SHELF_LIST, job.part, r.arg[0], job.path, buffer(), static_cast<uint32_t>(r.out_size < chunk ? r.out_size : chunk), call);
      if (status < 0) return status;
      ret[0] = call.ret[0];
      const int stored = call.out_done ? os_store(r.token, 0, buffer(), call.out_done) : static_cast<int>(OS_OK);
      return stored < 0 ? stored : static_cast<int>(OS_OK);
    }
  }
  return OS_E_READ_ONLY;
}

}  // namespace files
