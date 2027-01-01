// Блочное устройство глазами службы files: вызовы abi/block.h и память о том, цел ли носитель.
#pragma once
#include "block.h"
#include "env.hpp"
#include "light.hpp"
#include "os.h"

namespace files {

extern Light light;                       // светодиод: идёт запись

class BlockClient {
 public:
  struct Info { uint32_t block_size, blocks, step, flags, media; };

  explicit BlockClient(int handle) : handle_(handle) {}
  void close() { os_close(handle_); }

  // Спросить, что за носитель. Удачный ответ начинает работу с ним заново.
  int info(Info& to) {
    os_call call = {};
    char name[sizeof device_] = {};
    call.out = name; call.out_size = sizeof name - 1;
    const int status = run(BLOCK_INFO, call);
    if (status < 0) return status;
    lost_ = write_failed_ = false;
    memcpy(device_, name, sizeof name);
    to = {call.ret[0], call.ret[1], call.ret[2], call.ret[3] & (1u << BLOCK_MEDIA_SHIFT) - 1, call.ret[3] >> BLOCK_MEDIA_SHIFT};
    return OS_OK;
  }
  // Во время f_read FatFs читает также FAT и каталог. Потоковым может быть
  // только чтение в переданный вызывающим буфер, вне окон FatFs и кэша.
  void fast_read(void* to, uint32_t size) {
    fast_read_ = reinterpret_cast<uintptr_t>(to);
    bytes_ = size;
  }
  int read(uint32_t block, uint32_t offset, void* to, uint32_t size) {
    os_call call = {};
    call.arg[0] = block; call.arg[1] = offset;
    call.out = to; call.out_size = size;
    if (size && size <= bytes_ && reinterpret_cast<uintptr_t>(to) - fast_read_ <= bytes_ - size)
      call.arg[2] = BLOCK_READ_FAST;
    const int status = run(BLOCK_READ, call);
    return status == OS_OK && call.out_done != size ? OS_E_IO : status;
  }
  int read_direct(uint32_t block, void* to, uint32_t size) {
    if (direct_) {
      os_call call = {};
      call.arg[0] = block;
      call.out = to; call.out_size = size;
      const int status = run(BLOCK_READ_DIRECT, call);
      if (status != OS_E_NO_OPERATION) return status == OS_OK && call.out_done != size ? OS_E_IO : status;
      direct_ = false;
    }
    return read(block, 0, to, size);
  }
  int smart(block_smart& result) {
    os_call call = {};
    call.out = &result; call.out_size = sizeof result;
    const int status = run(BLOCK_SMART, call);
    if (status == OS_E_NO_OPERATION) {
      result = {};
      return OS_OK;
    }
    return status == OS_OK && call.out_done != sizeof result ? OS_E_IO : status;
  }
  int write(uint32_t block, uint32_t offset, const void* from, uint32_t size) {
    ++writes_;
    os_call call = {};
    call.arg[0] = block; call.arg[1] = offset;
    call.in = from; call.in_size = size;
    light.show(LIGHT_WRITTEN);
    return note(run(BLOCK_WRITE, call));
  }
  int erase(uint32_t block, uint32_t count) {
    os_call call = {};
    call.arg[0] = block; call.arg[1] = count;
    return run(BLOCK_ERASE, call);
  }
  int sync() { os_call call = {}; return note(run(BLOCK_SYNC, call)); }

  // Носитель сменился или пропал вместе с устройством: до следующего info() работать не с чем.
  bool lost() const { return lost_; }
  // Записать не удалось: что теперь на диске, неизвестно.
  bool write_failed() const { return write_failed_; }
  uint32_t writes() const { return writes_; }
  uint32_t used_at() const { return used_at_; }  // когда устройство последний раз ответило без ошибки
  const char* device() const { return device_; }

 private:
  uintptr_t fast_read_ = 0;
  uint32_t bytes_ = 0;
  int run(uint32_t code, os_call& call) {
    call.code = code;
    call.timeout_ms = OS_FOREVER;  // сколько ждать диск, знает его модуль; он упал — ядро закончит вызов само
    const int status = os_do_call(handle_, &call);
    switch (status) {
      case OS_OK: used_at_ = env::millis(); break;
      case OS_E_NO_MEDIA: case OS_E_STOPPED: case OS_E_RESTARTED: case OS_E_ABSENT: case OS_E_BAD_HANDLE:
        lost_ = true;
        return OS_E_NO_MEDIA;
    }
    return status;
  }
  int note(int status) {
    if (status < 0 && !lost_) write_failed_ = true;
    return status;
  }

  const int handle_;
  bool lost_ = false, write_failed_ = false;
  bool direct_ = true;
  uint32_t used_at_ = 0;
  uint32_t writes_ = 0;  // не стирать том, если за время подтверждения на диск успели что-то записать
  char device_[48] = {};
};

}  // namespace files
