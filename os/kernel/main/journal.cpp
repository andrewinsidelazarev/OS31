// Журнал ОС в памяти.
//
// Строки уходят по кабелю USB, но плата в Evo стоит без кабеля. Поэтому ядро держит у себя последние 128 КБ журнала — кольцо: новые
// строки ложатся поверх самых старых. Отдаёт их драйвер journal.
//
// ПЕРЕЗАПУСК. Кольцо лежит в той части PSRAM, которую при старте не обнуляют, а питание PSRAM при перезапуске не пропадает. Значит,
// после сбоя журнал продолжается с того же места, и видно, чем кончилась прошлая жизнь. Сбой самого ядра печатает ESP-IDF, мимо
// журнала, поэтому причину и место мы дописываем сами (esp_panic_handler). После выключения в памяти мусор: начинаем с пустого.
//
// МЕСТО в журнале — сколько байтов записано с его начала. Оно только растёт, и читатель просто помнит, где остановился.
#include "journal.hpp"
#include <algorithm>
#include <cstdarg>
#include <cstdio>
#include <cstring>
#include "os_driver.h"
#include "esp_attr.h"
#include "esp_cache.h"
#include "esp_log.h"
#include "esp_private/panic_internal.h"
#include "esp_random.h"
#include "esp_system.h"
#include "freertos/FreeRTOS.h"
#include "riscv/rvruntime-frames.h"

namespace {

constexpr uint32_t ring_size = 128 * 1024;                   // степень двойки: место переполнится через 4 ГБ и не собьётся
constexpr uint32_t mark = 0x4A4F5552, cache_line = 64;

struct alignas(cache_line) Kept {
  uint32_t mark, run, written, check;                        // run — номер этого журнала: после выключения он другой
  alignas(cache_line) char text[ring_size];
};
EXT_RAM_NOINIT_ATTR Kept kept;
portMUX_TYPE lock = portMUX_INITIALIZER_UNLOCKED;
vprintf_like_t to_cable;                                     // куда журнал шёл до нас: в USB

uint32_t check_of(const Kept& k) { return ~(k.mark ^ k.run ^ k.written); }

// Процессор пишет в свой кэш, а в PSRAM оно попадёт когда-нибудь потом. Плату сбросит сторож — «потом» не наступит, и последние
// строки, самые нужные, пропадут. Поэтому записанное сразу отправляем в память.
void keep(const void* from, uint32_t size) {
  const uint32_t begin = reinterpret_cast<uint32_t>(from) & ~(cache_line - 1), end = (reinterpret_cast<uint32_t>(from) + size + cache_line - 1) & ~(cache_line - 1);
  esp_cache_msync(reinterpret_cast<void*>(begin), end - begin, ESP_CACHE_MSYNC_FLAG_DIR_C2M);
}

void add(const char* text, uint32_t size) {
  portENTER_CRITICAL_SAFE(&lock);
  const uint32_t at = kept.written % ring_size, first = std::min(size, ring_size - at);
  memcpy(kept.text + at, text, first);
  memcpy(kept.text, text + first, size - first);
  kept.written += size;
  kept.check = check_of(kept);
  portEXIT_CRITICAL_SAFE(&lock);
  keep(kept.text + at, first);
  if (size > first) keep(kept.text, size - first);
  keep(&kept, sizeof(uint32_t) * 4);
}

int line_out(const char* format, va_list arguments) {
  char text[256];                                            // строка модуля короче; длинную строку ESP-IDF обрежем
  va_list copy;
  va_copy(copy, arguments);
  const int size = vsnprintf(text, sizeof text, format, copy);
  va_end(copy);
  if (size >= static_cast<int>(sizeof text)) text[sizeof text - 2] = '\n';
  if (size > 0) add(text, std::min<uint32_t>(size, sizeof text - 1));
  return to_cable(format, arguments);
}

const char* reason() {
  switch (esp_reset_reason()) {
    case ESP_RST_SW: return "the OS asked for it";
    case ESP_RST_PANIC: return "the kernel crashed";
    case ESP_RST_INT_WDT: case ESP_RST_TASK_WDT: case ESP_RST_WDT: return "the kernel hung";
    case ESP_RST_BROWNOUT: return "the power sagged";
    case ESP_RST_EXT: case ESP_RST_USB: case ESP_RST_JTAG: return "the button or the USB cable";
    default: return "reason unknown";
  }
}

}  // namespace

namespace os {

void journal_begin() {
  const bool alive = esp_reset_reason() != ESP_RST_POWERON && kept.mark == mark && kept.check == check_of(kept);
  if (!alive) { kept.mark = mark; kept.run = esp_random() | 1; kept.written = 0; }
  kept.check = check_of(kept);
  to_cable = esp_log_set_vprintf(line_out);
  if (!alive) return;
  char text[100];
  add(text, snprintf(text, sizeof text, "\n---- The board restarted: %s ----\n", reason()));
}

// Строку службы или программы ведёт в журнал ядро само, а не макросом ESP_LOGx. Макрос смотрит, не велено ли строки с такой
// меткой приглушить, а метка у нас — имя модуля. Драйвер radio приглушает болтовню библиотеки Espressif с меткой «wifi», и
// вместе с ней пропадали строки нашей службы wifi: журнал молчал о том, почему плата не вошла в сеть.
static void print(const char* format, ...) {
  va_list arguments;
  va_start(arguments, format);
  line_out(format, arguments);
  va_end(arguments);
}
void journal_line(char level, const char* from, const char* text) {
  print("%c (%lu) %s: %s\n", level, static_cast<unsigned long>(esp_log_timestamp()), from, text);
}

}  // namespace os

// Прочесть с места from. Такого уже нет или ещё не было — с самого старого. Возвращает, сколько прочитано.
extern "C" uint32_t os_driver_journal(uint32_t from, char* to, uint32_t room, os_journal_place* place) {
  portENTER_CRITICAL_SAFE(&lock);
  const uint32_t end = kept.written, ready = std::min(end, ring_size);
  if (end - from > ready) from = end - ready;
  const uint32_t size = std::min(end - from, room), at = from % ring_size, first = std::min(size, ring_size - at);
  memcpy(to, kept.text + at, first);
  memcpy(to + first, kept.text, size - first);
  *place = {from + size, kept.run, end};
  portEXIT_CRITICAL_SAFE(&lock);
  return size;
}

// Ядро упало. Сначала — строка в журнал, потом обычная печать ESP-IDF и перезапуск.
extern "C" void __real_esp_panic_handler(panic_info_t* info);
extern "C" void __wrap_esp_panic_handler(panic_info_t* info) {
  static bool entered;                                       // сбой внутри этой печати второй раз сюда не пустит
  if (!entered) {
    entered = true;
    const auto* const frame = static_cast<const RvExcFrame*>(info->frame);
    const char* const why = g_panic_abort && g_panic_abort_details ? g_panic_abort_details : info->reason ? info->reason : info->description ? info->description : "abort";
    char text[220];
    const int size = snprintf(text, sizeof text, "\nKERNEL CRASH on core %d: %s\n  pc 0x%08lx, called from 0x%08lx, sp 0x%08lx, mcause 0x%lx, mtval 0x%08lx\n", info->core, why,
                              static_cast<unsigned long>(frame->mepc), static_cast<unsigned long>(frame->ra), static_cast<unsigned long>(frame->sp), static_cast<unsigned long>(frame->mcause),
                              static_cast<unsigned long>(frame->mtval));
    portMUX_INITIALIZE(&lock);                               // упасть могли и под этим замком
    add(text, std::min<uint32_t>(size, sizeof text - 1));
  }
  __real_esp_panic_handler(info);
}
