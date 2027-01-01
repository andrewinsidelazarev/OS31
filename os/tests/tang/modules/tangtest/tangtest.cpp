// Проверка на плате: верно ли драйвер tang говорит на языке LINK. Слушает его драйвер tangwire. Плата должна лежать отдельно от VDAC4.
//
//   build.ps1 -Extra tests\tang\modules -Flash -Run 40 -Stop "=== TANG DONE"
#include <stdio.h>
#include <string.h>
#include "os.h"
#include "tang.h"

namespace {

int tang, wire, wrong, rules;
uint32_t words[2048], heard[600][2];

void rule(bool good, const char* what) {
  ++rules;
  if (!good) { ++wrong; os_print(OS_LOG_ERROR, "WRONG: %s", what); }
}
int call(int to, uint32_t code, uint32_t a, uint32_t b, const void* in, size_t in_size, void* out, size_t out_size, uint32_t (&ret)[4]) {
  os_call c = {};
  c.code = code; c.arg[0] = a; c.arg[1] = b;
  c.in = in; c.in_size = in_size; c.out = out; c.out_size = out_size;
  c.timeout_ms = OS_FOREVER;
  const int status = os_do_call(to, &c);
  memcpy(ret, c.ret, sizeof ret);
  return status;
}
uint32_t value_of(uint32_t word) { return 0x56444334u ^ word * 0x9E3779B1u; }

void write(uint32_t address, uint32_t count, bool grows, const char* what) {
  uint32_t ret[4];
  const uint32_t parts = (count + 255) / 256;
  for (uint32_t i = 0; i < count; ++i) words[i] = value_of(i + 77);
  rule(call(wire, 2, parts, 0, nullptr, 0, nullptr, 0, ret) == OS_OK, "the listener starts");
  rule(call(tang, TANG_WRITE, address, grows, words, count * 4, nullptr, 0, ret) == OS_OK, what);
  const int status = call(wire, 3, 0, 0, nullptr, 0, heard, sizeof heard, ret);
  bool same = status == OS_OK && ret[0] == count && ret[2] == parts && ret[1] == 16 + 8 * (count - (parts - 1) * 256);
  for (uint32_t i = 0; same && i < count; ++i) same = heard[i][0] == address / 4 + (grows ? i : i % 256) && heard[i][1] == words[i];
  rule(same, what);
  if (!same) os_print(OS_LOG_ERROR, "status %d, words %u, clocks %u, exchanges %u, first %08x = %08x", status, (unsigned)ret[0], (unsigned)ret[1], (unsigned)ret[2], (unsigned)heard[0][0], (unsigned)heard[0][1]);
}
void read(uint32_t address, uint32_t count, uint32_t extra, const char* what) {
  uint32_t ret[4], got[TANG_READ_WORDS] = {};
  call(tang, TANG_CLOCK, 100'000, extra, nullptr, 0, nullptr, 0, ret);
  rule(call(wire, 2, 1, 0, nullptr, 0, nullptr, 0, ret) == OS_OK, "the listener starts");
  rule(call(tang, TANG_READ, address, 0, nullptr, 0, got, count * 4, ret) == OS_OK, what);
  call(wire, 3, 0, 0, nullptr, 0, heard, sizeof heard, ret);
  bool same = ret[1] == 24 + extra + 8 * count;
  for (uint32_t i = 0; i < count; ++i) {           // лишний такт ожидания — ответ на тетраду дальше
    const uint32_t here = value_of(address / 4 + i), next = value_of(address / 4 + i + 1);
    const uint32_t right = extra ? here << 4 * extra | next >> (32 - 4 * extra) : here;
    if (got[i] != right) { same = false; os_print(OS_LOG_ERROR, "word %u: %08x instead of %08x", (unsigned)i, (unsigned)got[i], (unsigned)right); break; }
  }
  rule(same, what);
  if (!same) os_print(OS_LOG_ERROR, "clocks %u", (unsigned)ret[1]);
}

}  // namespace

int main() {
  tang = os_open("tang.link");
  wire = os_open("tangwire");
  uint32_t ret[4];
  if (tang < 0 || wire < 0) { os_print(OS_LOG_ERROR, "=== TANG DONE: no driver"); return 1; }
  if (call(wire, 1, 0, 0, nullptr, 0, nullptr, 0, ret) != OS_OK || !ret[0]) { os_print(OS_LOG_ERROR, "=== TANG DONE: something is attached to the line, not checked"); return 1; }
  rule(call(tang, TANG_POWERED, 0, 0, nullptr, 0, nullptr, 0, ret) == OS_OK && !ret[0], "no Tang: no power");
  rule(ret[1] == 0x7F && ret[2] && ret[3], "no board: no contact on all the seven lines");
  rule(call(tang, TANG_READ, 0, 0, nullptr, 0, words, 4, ret) == OS_E_ABSENT, "no clock yet: nothing to read with");
  rule(call(tang, TANG_CLOCK, 100'000, 0, nullptr, 0, nullptr, 0, ret) == OS_OK && ret[0] == 100'000, "the clock is set");
  write(0x3C, 1, false, "one word");
  write(0x44, 3, false, "three words, the address grows");
  write(0x40000, 256, false, "a full exchange");
  write(0x40000, 300, false, "two exchanges to the same place");
  write(0x200, 300, true, "two exchanges in a row");
  read(0x00, 1, 0, "one word is read");
  read(0x00, 16, 0, "sixteen words are read");
  read(0x3C4, 2, 0, "another address");
  read(0x10, 4, 1, "one more clock of waiting");
  read(0x10, 4, 2, "two more clocks of waiting");
  static constexpr uint32_t speeds[] = {40'000'000, 26'666'667, 20'000'000, 1'000'000};
  for (const uint32_t hz : speeds) {
    rule(call(tang, TANG_CLOCK, hz, 1, nullptr, 0, nullptr, 0, ret) == OS_OK, "the speed is set");
    const uint64_t start = os_clock_us();
    rule(call(tang, TANG_WRITE, 0x40000, 0, words, sizeof words, nullptr, 0, ret) == OS_OK, "2048 words are sent");
    const uint32_t took = static_cast<uint32_t>(os_clock_us() - start);
    os_print(OS_LOG_INFO, "%u kHz: 8 KB in %u us, %u KB/s", (unsigned)(hz / 1000), (unsigned)took, (unsigned)(8'000'000u / took));
  }
  rule(call(tang, TANG_POWERED, 0, 0, nullptr, 0, nullptr, 0, ret) == OS_OK && !ret[0] && ret[1] == 0x7F, "the same after the work");
  rule(call(tang, TANG_READ, 0, 0, nullptr, 0, words, 4, ret) == OS_E_ABSENT, "the line is released");
  call(tang, TANG_CLOCK, 100'000, 0, nullptr, 0, nullptr, 0, ret);
  write(0x3C, 1, false, "one word after the line was released");
  rule(call(tang, TANG_CLOCK, 41'000'000, 0, nullptr, 0, nullptr, 0, ret) == OS_E_BAD_VALUE, "too fast");
  rule(call(tang, TANG_WRITE, 2, 0, words, 4, nullptr, 0, ret) == OS_E_BAD_VALUE, "an odd address");
  rule(call(tang, TANG_READ, 0, 0, nullptr, 0, words, (TANG_READ_WORDS + 1) * 4, ret) == OS_E_BAD_VALUE, "too much at once");
  os_print(wrong ? OS_LOG_ERROR : OS_LOG_INFO, "=== TANG DONE: %d rules, wrong %d", rules, wrong);
  return 0;
}
