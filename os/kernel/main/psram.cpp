// Ошибки контроллера PSRAM. ESP-IDF на любую из них останавливает чип, а одну из них может вызвать обычная программа.
//
// Программа прыгнула по запретному адресу. Процессор снимает её, но следующую строку команд к этому мигу уже запросил — заранее, в
// расчёте, что она понадобится. Режим успел смениться на режим ядра, а там адреса не переводятся: виртуальный адрес программы ушёл в
// память как настоящий. За концом PSRAM (0x52000000–0x5FFFFFFF) памяти нет, и контроллер сообщает об ошибке. Чтение это пустое, его
// итог никому не нужен. Но одного такого прыжка хватало, чтобы перезапустить всю ОС.
//
// Когда по такому адресу читает само ядро, исключения тоже нет: процессор молча получает мусор. Значит, в ядре ошибка, и узнать о ней
// можно только здесь. Поэтому чтение, которого не объяснить прыжком программы, попадает в журнал.
#include <atomic>
#include <iterator>
#include "process.hpp"
#include "esp_attr.h"
#include "esp_intr_alloc.h"
#include "esp_log.h"
#include "esp_private/esp_psram_mspi.h"
#include "soc/interrupts.h"
#include "soc/soc.h"
#include "soc/spi_mem_s_reg.h"

namespace os {

constexpr uint32_t bad_read = 1 << 7;                                                  // чтение там, где памяти нет
constexpr uint32_t fatal = 1 << 5 | 1 << 6 | 1 << 8 | 1 << 9 | 1 << 26;                // порча данных, запрет, запись мимо, переполнение
constexpr uint32_t line = 64, page = 1 << 16;                                          // от адреса контроллер помнит только место в странице

static volatile uint32_t jumps[16];                                                    // куда программы прыгали последними
static std::atomic<uint32_t> jump_count;

void psram_note_jump(uint32_t address) { jumps[jump_count++ % std::size(jumps)] = address; }

static bool IRAM_ATTR explains(uint32_t jump, uint32_t address) {
  const uint32_t ahead = (address - (jump & ~(line - 1))) % page;
  return ahead <= 2 * line;
}

static void IRAM_ATTR on_error(void*) {
  const uint32_t events = REG_READ(SPI_MEM_S_INT_RAW_REG), address = REG_READ(SPI_MEM_S_AXI_ERR_ADDR_REG);
  REG_WRITE(SPI_MEM_S_INT_CLR_REG, events);
  if (events & fatal) {
    ESP_DRAM_LOGE("psram", "PSRAM error: events 0x%lx, address 0x%lx", events, address);
    abort();
  }
  if (!(events & bad_read)) return;
  for (const volatile uint32_t& jump : jumps) if (explains(jump, address)) return;
  for (int core = 0; core < 2; ++core) {                                               // программу ещё не успели снять
    const Thread* const thread = Thread::running(core);
    if (thread && (explains(thread->context->x[0], address) || explains(thread->context->value, address))) return;
  }
  static uint32_t told;
  const uint32_t now = xTaskGetTickCountFromISR() | 1;
  if (told && now - told < 10000) return;                                              // в журнал — не чаще раза в 10 секунд
  told = now;
  ESP_DRAM_LOGE("psram", "a read where there is no memory, page offset 0x%lx: an error in the kernel or in a driver", address);
}

void psram_begin() {
  ESP_ERROR_CHECK(esp_psram_mspi_unregister_isr());                                    // обработчик ESP-IDF
  intr_handle_t handle;
  ESP_ERROR_CHECK(esp_intr_alloc(ETS_MSPI_PSRAM_INTR_SOURCE, ESP_INTR_FLAG_IRAM, on_error, nullptr, &handle));
  REG_WRITE(SPI_MEM_S_INT_CLR_REG, bad_read | fatal);
  REG_WRITE(SPI_MEM_S_INT_ENA_REG, bad_read | fatal);
}

}  // namespace os
