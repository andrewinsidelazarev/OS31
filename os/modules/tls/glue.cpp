// Что Mbed TLS просит у системы: случайные числа и время.
#include "glue.hpp"
#include "clock.h"
#include "mbedtls/platform_time.h"
#include "os.h"
#include "psa/crypto.h"

static int clock_service, clock_port;
static int64_t zero;                      // сколько секунд с 1970 года было, когда включилась ОС; 0 — время неизвестно

extern "C" psa_status_t mbedtls_psa_external_get_random(mbedtls_psa_external_random_context_t*, uint8_t* output, size_t size, size_t* done) {
  if (os_random(output, size) < 0) return PSA_ERROR_INSUFFICIENT_ENTROPY;
  *done = size;
  return PSA_SUCCESS;
}
extern "C" mbedtls_ms_time_t mbedtls_ms_time() { return static_cast<mbedtls_ms_time_t>(os_clock_us() / 1000); }
extern "C" time_t tls_time(time_t* to) {
  const time_t now = static_cast<time_t>(zero + static_cast<int64_t>(os_clock_us() / 1000000));
  if (to) *to = now;
  return now;
}
bool time_known() { return zero != 0; }

void time_changed(bool watch_again) {
  os_call c;
  if (watch_again) {
    do {
      c = {};
      c.code = CLOCK_WATCH;
      c.pass = clock_port;
      c.timeout_ms = OS_FOREVER;
    } while (os_do_call(clock_service, &c) == OS_E_RESTARTED);
  }
  int status;
  do {
    c = {};
    c.code = CLOCK_GET;
    c.timeout_ms = OS_FOREVER;
    status = os_do_call(clock_service, &c);
  } while (status == OS_E_RESTARTED);
  if (status == OS_OK) zero = c.ret[3] == CLOCK_UNKNOWN ? 0 : static_cast<int64_t>(c.ret[0]) - static_cast<int64_t>(os_clock_us() / 1000000);
}
bool time_begin(int port) {
  clock_port = port;
  if ((clock_service = os_open("clock")) < 0) return false;
  time_changed(true);
  return true;
}
