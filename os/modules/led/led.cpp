// Драйвер: цветной светодиод WS2812 (abi/led.h).
//
// У WS2812 один провод и свои часы. Бит — это импульс: короткий — 0, длинный — 1, а весь бит длится 1,2 мкс. Цвет — 24
// бита: зелёный, красный, синий, старшие вперёд. Отмеряет импульсы блок RMT микросхемы, процессор только даёт ему три байта.
#include "led.h"
#include "os_driver.h"
#include "driver/rmt_tx.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"

namespace {

rmt_channel_handle_t channel;
rmt_encoder_handle_t encoder;
SemaphoreHandle_t busy;
uint8_t color[3];                                  // RMT читает его, пока передаёт
int64_t sent_at;

int set(uint32_t rgb) {
  constexpr rmt_transmit_config_t once = {};
  xSemaphoreTake(busy, portMAX_DELAY);
  // Цвет светодиод меняет, только когда линия помолчит 0,3 мс. Следующий раньше этого он примет за продолжение.
  if (esp_timer_get_time() - sent_at < 1000) vTaskDelay(2);
  color[0] = rgb >> 8;
  color[1] = rgb >> 16;
  color[2] = rgb;
  const bool good = rmt_transmit(channel, encoder, color, sizeof color, &once) == ESP_OK;
  sent_at = esp_timer_get_time();
  xSemaphoreGive(busy);
  return good ? OS_OK : OS_E_IO;
}

int handle(void*, const os_request* request, os_driver_call*) {
  switch (request->code) {
    case OS_CODE_DISCONNECT: return OS_OK;
    case LED_SET: return request->kind == OS_KIND_PROGRAM ? static_cast<int>(OS_E_DENIED) : set(request->arg[0]);
    default: return OS_E_NO_OPERATION;
  }
}

constexpr rmt_symbol_word_t pulse(uint16_t high, uint16_t low) {  // десятые доли микросекунды
  rmt_symbol_word_t symbol = {};
  symbol.level0 = 1; symbol.duration0 = high;
  symbol.level1 = 0; symbol.duration1 = low;
  return symbol;
}

}  // namespace

extern "C" int driver_start() {
  const int pin = os_driver_board("led.ws2812");
  if (pin < 0) return OS_E_NOT_FOUND;              // на этой плате светодиода нет
  rmt_tx_channel_config_t line = {};
  line.gpio_num = static_cast<gpio_num_t>(pin);
  line.clk_src = RMT_CLK_SRC_DEFAULT;
  line.resolution_hz = 10'000'000;
  line.mem_block_symbols = 48;                     // весь цвет помещается сразу: 24 бита
  line.trans_queue_depth = 1;
  rmt_bytes_encoder_config_t bits = {};
  bits.bit0 = pulse(3, 9);
  bits.bit1 = pulse(9, 3);
  bits.flags.msb_first = 1;
  busy = xSemaphoreCreateMutex();
  if (!busy) return OS_E_NO_MEMORY;
  if (rmt_new_tx_channel(&line, &channel) != ESP_OK || rmt_new_bytes_encoder(&bits, &encoder) != ESP_OK || rmt_enable(channel) != ESP_OK) return OS_E_IO;
  set(0);                                          // после сброса светодиод помнит прежний цвет
  return os_driver_provide("led", handle, nullptr);
}
