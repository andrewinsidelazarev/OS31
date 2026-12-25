// Проверка светодиода на плате: читает его провод так, как прочёл бы сам WS2812, и пишет в журнал каждый новый цвет.
//   build.ps1 -Extra tests/light/board
//
// Вывод светодиода работает на выход, но микросхема умеет одновременно и читать уровень на нём. Импульсы короче микросекунды,
// поэтому провод опрашивается без остановки, а пока идут 24 бита, прерывания этого ядра процессора закрыты: это 30 мкс.
// Чтение вывода занимает 0,26 мкс, почти как самый короткий импульс, поэтому отдельные цвета модуль пропускает.
#include "os_driver.h"
#include <cstdio>
#include "esp_cpu.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "soc/gpio_reg.h"
#include "soc/io_mux_reg.h"

namespace {

constexpr uint32_t mhz = 320;
int pin;                                           // 32 и дальше

bool level() { return REG_READ(GPIO_IN1_REG) >> (pin - 32) & 1; }

void watch(void*) {
  uint32_t shown = ~0u, shortest[2] = {~0u, ~0u}, longest[2] = {};
  static uint32_t edges[48];                       // когда уровень менялся, в тактах: вверх, вниз, вверх, вниз…
  for (int64_t rest = 0;; ++rest) {
    if (!(rest & 0x3FFFF)) vTaskDelay(1);          // дать поработать остальным
    if (!level()) continue;
    const uint32_t old = RV_CLEAR_CSR(mstatus, MSTATUS_MIE), start = esp_cpu_get_cycle_count();
    int count = 1;
    edges[0] = start;
    for (bool now = true; count < 48;) {
      const bool next = level();
      const uint32_t at = esp_cpu_get_cycle_count();
      if (next != now) edges[count++] = at;
      now = next;
      if (at - start > 40 * mhz) break;
    }
    RV_SET_CSR(mstatus, old & MSTATUS_MIE);
    if (count < 48) continue;                      // начало пропущено: поток отвлекли
    uint32_t bits = 0;
    for (int i = 0; i < 24; ++i) {
      const uint32_t high = (edges[2 * i + 1] - edges[2 * i]) * 100 / mhz;
      const int bit = high > 60;
      bits = bits << 1 | bit;
      if (i && high < shortest[bit]) shortest[bit] = high;
      if (i && high > longest[bit]) longest[bit] = high;
    }
    const uint32_t rgb = (bits >> 8 & 0xFF) << 16 | (bits >> 16) << 8 | (bits & 0xFF);  // по проводу: зелёный, красный, синий
    if (rgb == shown) continue;
    shown = rgb;
    char text[96];
    snprintf(text, sizeof text, "ledwatch: %06lX, bit 0 high %lu-%lu, bit 1 high %lu-%lu, x0.01 us", rgb, shortest[0], longest[0], shortest[1], longest[1]);
    os_driver_log(OS_LOG_INFO, text);
  }
}

}  // namespace

extern "C" int driver_start() {
  pin = os_driver_board("led.ws2812");
  if (pin != 60) return OS_E_NOT_FOUND;            // другому выводу — другой регистр в следующей строке
  REG_SET_BIT(IO_MUX_GPIO60_REG, FUN_IE);
  xTaskCreatePinnedToCore(watch, "ledwatch", 4096, nullptr, 1, nullptr, 1);
  return OS_OK;
}
