// Проверка на плате без Tang: вместо драйвера tang — модель ПЛИС в памяти. Сначала в ней TS-Config, по просьбе к BL616 — ядро ОС.
// Команды ускорителя не рисуются, но разбираются: каждая написанная строка идёт в журнал.
//
//   build.ps1 -Without tang -Extra <папка с этим модулем>
#include <stdio.h>
#include <string.h>
#include "esp_heap_caps.h"
#include "esp_timer.h"
#include "letters.h"
#include "os_driver.h"
#include "tang.h"

namespace {

uint32_t core = TANG_CORE_TS, scratch, answer, mode = 1, flash_at, buffer[16], words[1200], count, total, lines;
int64_t boot_at;
uint32_t* part;

void command_text() {
  char text[200];
  uint32_t size = 0;
  for (uint32_t i = 0; i < (words[0] & 0xFFFF) && size < sizeof text - 4; ++i) {
    const uint32_t number = words[3 + i / 2] >> (i % 2 * 16) & 0xFFFF;
    const uint32_t code = number < sizeof letters / sizeof *letters ? letters[number] : '?';
    if (code < 0x80) text[size++] = static_cast<char>(code);
    else if (code < 0x800) { text[size++] = static_cast<char>(0xC0 | code >> 6); text[size++] = static_cast<char>(0x80 | (code & 63)); }
    else { text[size++] = static_cast<char>(0xE0 | code >> 12); text[size++] = static_cast<char>(0x80 | (code >> 6 & 63)); text[size++] = static_cast<char>(0x80 | (code & 63)); }
  }
  text[size] = 0;
  char line[260];
  snprintf(line, sizeof line, "TEXT %3d,%3d: %s", static_cast<int>(words[1]) / 256, static_cast<int>(words[2]) / 256, text);
  if (++lines < 200) os_driver_log(OS_LOG_INFO, line);
}
uint32_t length() {                               // слов в команде, которая лежит в words; 0 — неизвестная
  const uint32_t low = words[0] & 0xFFFF;
  switch (words[0] >> 24) {
    case 0: case 1: case 2: case 0x20: case 0x31: case 0x32: return 1;
    case 3: case 0x10: case 0x11: return 4;
    case 4: case 5: return 3;
    case 0x12: return count < 3 ? 3 : 3 + ((words[2] & 0xFFFF) + 3) / 4 * (words[2] >> 16);  // здесь выгружают только байты
    case 0x21: case 0x30: return 2;
    case 0x40: return 5;
    case 0x42: return 3 + (low + 1) / 2;
    case 0x43: return 15;
  }
  return 0;
}
void push(uint32_t word) {
  ++total;
  if (count == sizeof words / 4) return;
  words[count++] = word;
  const uint32_t size = length();
  if (!size || size > sizeof words / 4) { char line[80]; snprintf(line, sizeof line, "UNKNOWN COMMAND %08x", static_cast<unsigned>(words[0])); os_driver_log(OS_LOG_ERROR, line); count = 0; return; }
  if (count < size) return;
  if (words[0] >> 24 == 0x42) command_text();
  if (words[0] >> 24 == 0x20) os_driver_log(OS_LOG_INFO, "FLIP");
  count = 0;
}

uint32_t get(uint32_t at) {
  if (boot_at && esp_timer_get_time() > boot_at) { boot_at = 0; core = TANG_CORE_OS; scratch = count = total = 0; }
  if (boot_at) return ~0u;
  if (at == TANG_ID) return TANG_ID_VALUE;
  if (at == TANG_VERSION) return core << 24 | (core == TANG_CORE_OS ? 0x01000A : 0x010146);
  if (at == TANG_SCRATCH) return scratch;
  if (core == TANG_CORE_OS) return at == 0x08 ? 3 | (mode & 1) << 5 : at == 0x10 ? 512 ^ 256 : at == 0x40 ? mode : 0;
  if (at == 0x30) return answer;
  return at >= 0x80 && at < 0xC0 ? buffer[(at - 0x80) / 4] : 0;
}
void put(uint32_t at, uint32_t word) {
  char line[100];
  if (at == TANG_SCRATCH) scratch = word;
  else if (at == 0xF0) { core = TANG_CORE_TS; os_driver_log(OS_LOG_INFO, "back to TS-Config"); }
  else if (core == TANG_CORE_OS) {
    if (at >= 0x40000) push(word);
    else if (at == 0x40) { mode = word; snprintf(line, sizeof line, "MODE %u", static_cast<unsigned>(word)); os_driver_log(OS_LOG_INFO, line); }
    else if (at == 0x44) { count = 0; os_driver_log(OS_LOG_INFO, "CTRL: reset"); }
  } else if (at >= 0x80 && at < 0xC0) buffer[(at - 0x80) / 4] = word;
  else if (at == 0x48) {
    if (word & 0xFF) flash_at = buffer[0] & 0xFFFFFF;
    else { memset(buffer, 0xFF, sizeof buffer); if (flash_at == 0x400000) { buffer[4] = 0xA5C30600; buffer[5] = 0; buffer[6] = 0x081B0000; } flash_at += 64; }
  } else if (at == 0x200) {
    answer = 0xC2100000 | (word & 0xFFFF);
    boot_at = esp_timer_get_time() + 600'000;
    os_driver_log(OS_LOG_INFO, "BL616: loading slot 4");
  }
}

int handle(void*, const os_request* r, os_driver_call* call) {
  switch (r->code) {
    case TANG_POWERED: os_driver_result(call, 1, 0, 0, 0); return OS_OK;
    case TANG_CLOCK: os_driver_result(call, r->arg[0], 0, 0, 0); return r->arg[0] > 27'000'000 ? OS_E_IO : OS_OK;
    case TANG_READ: {
      uint32_t out[TANG_READ_WORDS];
      for (uint32_t i = 0; i < r->out_size / 4; ++i) out[i] = get(r->arg[0] + i * 4);
      return os_driver_store(call, 0, out, r->out_size) < 0 ? OS_E_BAD_ADDRESS : OS_OK;
    }
    case TANG_WRITE:
      if (r->in_size > TANG_WRITE_WORDS * 4 || os_driver_fetch(call, 0, part, r->in_size) < 0) return OS_E_BAD_VALUE;
      for (uint32_t i = 0; i < r->in_size / 4; ++i) put(r->arg[0] + i % 256 * 4, part[i]);
      return OS_OK;
  }
  return OS_OK;
}

}  // namespace

extern "C" int driver_start() {
  part = static_cast<uint32_t*>(heap_caps_malloc(TANG_WRITE_WORDS * 4, MALLOC_CAP_SPIRAM));
  return part ? os_driver_provide("tang.link", handle, nullptr) : static_cast<int>(OS_E_NO_MEMORY);
}
