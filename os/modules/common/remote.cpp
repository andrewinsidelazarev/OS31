#include "remote.hpp"

namespace evo {

// Срока у вызова нет: сколько ждать Evo, решает служба evo. Она упала — ядро закончит вызов само.
uint8_t Remote::run(os_call& call) {
  call.timeout_ms = OS_FOREVER;
  const int status = os_do_call(handle_, &call);
  if (status == OS_OK) return EVO_OK;
  if (status == OS_E_RESTARTED) forgotten_ = true;
  if (status == OS_E_IO && call.ret[0]) return static_cast<uint8_t>(call.ret[0]);
  if (status == OS_E_BAD_VALUE) return EVO_E_PARAM;
  if (status == OS_E_NO_MEMORY || status == OS_E_FULL) return EVO_E_MEMORY;
  return EVO_E_SESSION;  // служба evo перезапустилась: связь с Evo начнётся заново
}

uint8_t Remote::order(uint8_t code, const uint8_t* data, size_t size, uint8_t* answer, size_t capacity, size_t* answered, uint32_t session) {
  os_call call = {};
  call.code = EVO_ORDER;
  call.arg[0] = code; call.arg[1] = session;
  call.in = data; call.in_size = size;
  call.out = answer; call.out_size = answer ? capacity : 0;
  const uint8_t result = run(call);
  if (answered) *answered = call.out_done;
  return result;
}
uint8_t Remote::read(uint8_t device, uint32_t sector, uint32_t count, uint8_t* data, uint32_t session) {
  os_call call = {};
  call.code = EVO_READ;
  call.arg[0] = device; call.arg[1] = sector; call.arg[2] = count; call.arg[3] = session;
  call.out = data; call.out_size = count * EVO_SECTOR;
  return run(call);
}
uint8_t Remote::write(uint8_t device, uint32_t sector, uint32_t count, const uint8_t* data, uint32_t session) {
  os_call call = {};
  call.code = EVO_WRITE;
  call.arg[0] = device; call.arg[1] = sector; call.arg[2] = count; call.arg[3] = session;
  call.in = data; call.in_size = count * EVO_SECTOR;
  return run(call);
}
uint8_t Remote::store(uint8_t device, uint32_t sector, uint32_t count, const uint8_t* data, uint32_t session) {
  os_call call = {};
  call.code = EVO_STORE;
  call.arg[0] = device; call.arg[1] = sector; call.arg[2] = count; call.arg[3] = session;
  call.in = data; call.in_size = count * EVO_SECTOR;
  return run(call);
}

Orders::State Remote::state() {
  os_call call = {};
  call.code = EVO_STATE;
  if (run(call) != EVO_OK) return {};
  return {call.ret[0], static_cast<uint8_t>(call.ret[1]), static_cast<uint16_t>(call.ret[2]), call.ret[3]};
}
int Remote::watch(int port) {
  os_call call = {};
  call.code = EVO_WATCH;
  call.pass = port;
  call.timeout_ms = OS_FOREVER;
  const int status = os_do_call(handle_, &call);
  if (status == OS_E_RESTARTED) forgotten_ = true;
  return status;
}

}  // namespace evo
