#include "env.hpp"
#include <stdarg.h>
#include <stdio.h>
#include "os.h"

namespace env {

uint32_t millis() { return static_cast<uint32_t>(os_clock_us() / 1000); }
void sleep(uint32_t ms) { os_sleep_ms(ms); }

void print(int level, const char* format, ...) {
  char text[160];
  va_list arguments;
  va_start(arguments, format);
  vsnprintf(text, sizeof text, format, arguments);
  va_end(arguments);
  os_log(level, text);
}

static_assert(sizeof(os_mutex) == sizeof(uint32_t));
void Mutex::lock() { os_lock(reinterpret_cast<os_mutex*>(&state_)); }
void Mutex::unlock() { os_unlock(reinterpret_cast<os_mutex*>(&state_)); }

void Signal::raise() {
  __atomic_fetch_add(&raised_, 1, __ATOMIC_SEQ_CST);
  os_wake_word(&raised_, 0x7FFFFFFF);
}
void Signal::wait(uint32_t ms) {
  if (__atomic_load_n(&raised_, __ATOMIC_SEQ_CST) == seen_) os_wait_word(&raised_, seen_, ms);
  seen_ = __atomic_load_n(&raised_, __ATOMIC_SEQ_CST);
}

}  // namespace env
