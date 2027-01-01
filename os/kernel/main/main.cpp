// Ядро ОС VDAC4 для ESP32-S31.
//
// Ядро умеет только то, без чего не живёт ни один модуль: память, процессы, обмен между ними и загрузку
// модулей. О дисках, экране, сети и Evo оно не знает ничего — это модули.
#include "esp_app_desc.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "journal.hpp"
#include "memory.hpp"
#include "module.hpp"
#include "process.hpp"
#include "release.h"
#include "trap.hpp"
#include "trial.hpp"

static const char* const tag = "kernel";

extern "C" void app_main() {
  os::journal_begin();
  os::trial_begin();
  ESP_LOGI(tag, OS_TITLE " kernel %s", esp_app_get_description()->version);
  // Программам и службам — 26 МБ PSRAM из 32. Остальное — драйверам и буферам ядра: с музыкой, Bluetooth и сетью сразу у него остаётся
  // свободными ещё три с лишним (28.12.2026; при 24 МБ пять стояли без дела, а «Просмотру» рядом с «Музыкой» памяти не хватало).
  constexpr uint32_t program_memory = 26 * 1024 * 1024;
  if (!os::pages.begin(program_memory)) {
    ESP_LOGE(tag, "no PSRAM: the OS cannot start");
    return;
  }
  os::psram_begin();
  os::trap_begin();
  os::processes_begin();
  os::board_begin();
  os::modules_begin();
  ESP_LOGI(tag, "program memory: %lu pages, internal kernel memory: %u KB", os::pages.total(),
           static_cast<unsigned>(os::internal_free() / 1024));
}
