// Драйвер journal: отдаёт службам журнал, который хранит ядро. Договор — в abi/journal.h.
#include "journal.h"
#include "os_driver.h"

namespace {

int read(const os_request* request, os_driver_call* call) {
  uint32_t at = request->arg[0], done = 0;
  os_journal_place place;
  for (;;) {
    char part[256];                                // стек ядра у потока клиента невелик
    const uint32_t left = request->out_size - done, room = left < sizeof part ? left : sizeof part;
    const uint32_t size = os_driver_journal(at, part, room, &place);
    if (done && place.next - size != at) break;    // пока читали, это место уже затёрли: пропуск — на границе вызовов, а не внутри
    if (!done) at = place.next - size;             // просили то, чего уже нет
    if (!size) break;
    const int stored = os_driver_store(call, done, part, size);
    if (stored < 0) return stored;
    done += size;
    at = place.next;
  }
  os_driver_result(call, at, place.run, place.end, 0);
  return OS_OK;
}

int handle(void*, const os_request* request, os_driver_call* call) {
  switch (request->code) {
    case OS_CODE_DISCONNECT: return OS_OK;
    case JOURNAL_READ: return read(request, call);
    default: return OS_E_NO_OPERATION;
  }
}

}  // namespace

extern "C" int driver_start() { return os_driver_provide("journal", handle, nullptr); }
