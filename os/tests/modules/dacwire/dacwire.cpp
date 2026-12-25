// Проверка на плате: что на самом деле идёт по проводам к ЦАП.
//
// У микросхемы два контроллера I2S. Одним пользуется драйвер dac, а второй здесь слушает те же три вывода, как слушал бы их сам ЦАП.
// Ничего припаивать не надо: сигнал вывода заводится внутрь микросхемы.
//
// Вызов 1: слушать, arg[0] — частота, arg[1] — сколько кадров записать. ЦАП уже должен играть: часы у них общие. Вызов 2: сколько записано; сколько кадров и за сколько мкс
// пришло между двумя отметками времени: отсюда настоящая частота.
// Вызов 3: записанное с кадра arg[0]. Вызов 4: перестать.
#include "os_driver.h"
#include "driver/i2s_std.h"
#include "esp_heap_caps.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"

namespace {

constexpr uint32_t part = 120, parts = 4, limit = 40'000, frame_size = 8;
i2s_chan_handle_t channel;
uint8_t* sound;
uint32_t wanted, count;
uint64_t first_at, last_at;                           // когда пришли первый и последний полный кусок
uint32_t first, last;                                // и сколько кадров было к этому времени
bool working;
SemaphoreHandle_t done;

void listen(void*) {
  while (__atomic_load_n(&working, __ATOMIC_SEQ_CST) && count < wanted) {
    size_t got = 0;
    const uint32_t size = (wanted - count < part ? wanted - count : part) * frame_size;
    i2s_channel_read(channel, sound + count * frame_size, size, &got, 50);
    count += got / frame_size;
    if (got != part * frame_size) continue;
    last_at = esp_timer_get_time();
    last = count;
    if (count > part * parts && !first) { first = count; first_at = last_at; }
  }
  xSemaphoreGive(done);
  vTaskDelete(nullptr);
}

void stop() {
  if (!channel) return;
  __atomic_store_n(&working, false, __ATOMIC_SEQ_CST);
  xSemaphoreTake(done, portMAX_DELAY);
  i2s_channel_disable(channel);
  i2s_del_channel(channel);
  channel = nullptr;
}

int start(uint32_t rate, uint32_t frames) {
  stop();
  if (!frames || frames > limit) return OS_E_BAD_VALUE;
  if (!sound && !(sound = static_cast<uint8_t*>(heap_caps_malloc(limit * frame_size, MALLOC_CAP_SPIRAM)))) return OS_E_NO_MEMORY;
  i2s_chan_config_t line = I2S_CHANNEL_DEFAULT_CONFIG(1 - os_driver_board("dac.i2s"), I2S_ROLE_SLAVE);
  line.dma_desc_num = parts;
  line.dma_frame_num = part;
  if (i2s_new_channel(&line, nullptr, &channel) != ESP_OK) { channel = nullptr; return OS_E_NO_MEMORY; }
  i2s_std_config_t config = {.clk_cfg = I2S_STD_CLK_DEFAULT_CONFIG(rate / 2), .slot_cfg = I2S_STD_PHILIPS_SLOT_DEFAULT_CONFIG(I2S_DATA_BIT_WIDTH_32BIT, I2S_SLOT_MODE_STEREO), .gpio_cfg = {}};
  config.clk_cfg.clk_src = I2S_CLK_SRC_APLL;           // такт приходит по проводу, а ловить его надо часами вчетверо быстрее: теми же, что у ЦАП
  config.gpio_cfg.mclk = config.gpio_cfg.dout = GPIO_NUM_NC;
  config.gpio_cfg.bclk = static_cast<gpio_num_t>(os_driver_board("dac.bck"));
  config.gpio_cfg.ws = static_cast<gpio_num_t>(os_driver_board("dac.lrck"));
  config.gpio_cfg.din = static_cast<gpio_num_t>(os_driver_board("dac.data"));
  wanted = frames;
  count = first = last = 0;
  working = true;
  if (i2s_channel_init_std_mode(channel, &config) != ESP_OK || i2s_channel_enable(channel) != ESP_OK
      || xTaskCreatePinnedToCore(listen, "dacwire", 3072, nullptr, 20, nullptr, 1) != pdPASS) {
    i2s_del_channel(channel);
    channel = nullptr;
    return OS_E_IO;
  }
  return OS_OK;
}

int handle(void*, const os_request* request, os_driver_call* call) {
  switch (request->code) {
    case OS_CODE_DISCONNECT: stop(); return OS_OK;
    case 1: return start(request->arg[0], request->arg[1]);
    case 2:
      os_driver_result(call, count, last - first, static_cast<uint32_t>(last_at - first_at), 0);
      return OS_OK;
    case 3:
      if (request->arg[0] > count || request->out_size > (count - request->arg[0]) * frame_size) return OS_E_BAD_VALUE;
      return os_driver_store(call, 0, sound + request->arg[0] * frame_size, request->out_size);
    case 4: stop(); return OS_OK;
    default: return OS_E_NO_OPERATION;
  }
}

}  // namespace

extern "C" int driver_start() {
  if (os_driver_board("dac.i2s") < 0) return OS_E_NOT_FOUND;
  done = xSemaphoreCreateBinary();
  return done ? os_driver_provide("dacwire", handle, nullptr) : static_cast<int>(OS_E_NO_MEMORY);
}
