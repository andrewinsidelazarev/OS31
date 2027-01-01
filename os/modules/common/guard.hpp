// Отдельная связь с files на время действия, прерывающего работу ОС.
// Защита принадлежит этой связи. Если ответ потерялся, её снимет закрытие связи.
#pragma once
#include "files.h"
#include "os.h"

inline int take_files_guard(uint32_t reason) {
  const int handle = os_open("files");
  if (handle < 0) return handle;
  os_call call = {};
  call.code = FILES_GUARD;
  call.arg[0] = FILES_GUARD_TAKE;
  call.arg[1] = reason;
  call.timeout_ms = OS_FOREVER;
  const int status = os_do_call(handle, &call);
  if (status == OS_OK) return handle;
  os_close(handle);
  return status;
}

// Не повторять после перезапуска files: прежнего резерва в новой службе уже нет.
inline int check_files_guard(int handle, uint32_t reason) {
  files_guard info = {};
  os_call call = {};
  call.code = FILES_GUARD;
  call.arg[0] = FILES_GUARD_LOOK;
  call.out = &info;
  call.out_size = sizeof info;
  call.timeout_ms = OS_FOREVER;
  const int status = os_do_call(handle, &call);
  if (status == OS_E_NOT_FOUND) return OS_E_RESTARTED;
  if (status != OS_OK) return status;
  return call.out_done == sizeof info && info.operation == reason ? OS_OK : OS_E_BUSY;
}

inline void drop_files_guard(int handle) {
  if (handle < 0) return;
  os_call call = {};
  call.code = FILES_GUARD;
  call.arg[0] = FILES_GUARD_DROP;
  call.timeout_ms = OS_FOREVER;
  os_do_call(handle, &call);
  os_close(handle);
}
