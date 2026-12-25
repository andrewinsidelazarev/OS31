#include <cstdlib>
#include "../echo.h"
#include "os.h"

static const int constant = 5;
static uint32_t data_code[2] = {0x00008067, 0x00008067};  // команда ret среди данных
static volatile float half = 0.5f;

// Два места для чужой команды в самом конце страницы, за 32 и за 28 байтов до него: туда программа check вписывает lr.w
extern "C" void page_end();
__asm__(".section .text.page_end, \"ax\", @progbits\n.balign 4096\n.space 4096 - 32\n.global page_end\npage_end: .word 0xEEEE00FF\n.word 0xEEEE01FF\n.text\n");

static int deep(int n) { volatile char room[2048]; room[0] = n; return n ? deep(n + 1) + room[0] : 0; }

int main() {
  char what[32] = {};
  os_arguments(what, sizeof what - 1);
  const auto is = [&](const char* name) { return !strcmp(what, name); };
  if (is("code")) return 42;
  if (is("read kernel")) return *reinterpret_cast<volatile int*>(0x2F010000);
  if (is("read psram")) return *reinterpret_cast<volatile int*>(0x51000000);
  if (is("read flash")) return *reinterpret_cast<volatile int*>(0x40000000);
  if (is("write register")) *reinterpret_cast<volatile int*>(0x20390000) = 1;
  if (is("write constant")) *const_cast<volatile int*>(&constant) = 6;
  if (is("write code")) *reinterpret_cast<volatile int*>(0x10000000) = 0;
  if (is("run data")) reinterpret_cast<void (*)()>(data_code)();
  if (is("null")) return *reinterpret_cast<volatile int*>(0);
  if (is("stack")) return deep(1);
  if (is("privileged")) __asm__ volatile("csrw mstatus, zero");
  if (is("mret")) __asm__ volatile("mret");
  if (is("unknown")) __asm__ volatile(".word 0xFFFFFFFF");
  if (is("abort")) abort();
  if (is("page end")) page_end();
  if (is("spin")) for (;;) half = half * 1.0f;
  if (is("poll")) { static volatile int flag = 0; while (!flag) {} }
  if (is("sleep")) os_sleep_ms(OS_FOREVER);
  if (is("memory")) { int n = 0; while (os_map(4096)) ++n; return n; }
  if (is("hold")) {  // снять во время вызова службы
    os_call call = {};
    call.code = ECHO_SILENT;
    call.timeout_ms = OS_FOREVER;
    return os_do_call(os_open("echo"), &call);
  }
  if (is("hammer") || is("hammer rust")) {  // без остановки вызывать службу и сверять каждый байт ответа
    const int echo = os_open(is("hammer") ? "echo" : "echo.rust");
    static uint8_t out[20000], in[20000];
    uint32_t seed = os_clock_us() | 1;
    int calls = 0;
    for (const uint64_t end = os_clock_us() + 2500000; os_clock_us() < end; ++calls) {
      seed = seed * 1103515245 + 12345;
      const uint32_t size = seed >> 8 & 15 ? seed >> 12 & 511 : (seed >> 12) % sizeof in;  // чаще мелкие, иногда большие
      for (uint32_t i = 0; i < size; ++i) in[i] = seed >> 3 ^ i;
      os_call call = {};
      call.code = ECHO_COPY;
      call.arg[0] = seed;
      call.in = in; call.in_size = size;
      call.out = out; call.out_size = size;
      call.timeout_ms = 5000;
      const int status = os_do_call(echo, &call);
      if (status == OS_E_RESTARTED) continue;
      if (status != 7) return status;
      if (call.ret[0] != seed || call.out_done != size || memcmp(in, out, size)) return -1000;
    }
    return calls;
  }
  if (is("spawn")) return os_spawn(&constant, 4, nullptr, 0, nullptr);
  if (is("denied")) return os_open("settings");  // этого в описании нет
  return -100;
}
