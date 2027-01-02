// Один JPEG из AVI. DMA читает и пишет только собственные буферы драйвера:
// страницы адресного пространства приложения не обязаны быть смежными.
#include "video.h"
#include "os_driver.h"
#include "driver/jpeg_decode.h"
#include "esp_heap_caps.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "tiles.hpp"
#include "blocks4.hpp"

namespace {
SemaphoreHandle_t mutex;
struct Lock {
  Lock() { xSemaphoreTake(mutex, portMAX_DELAY); }
  ~Lock() { xSemaphoreGive(mutex); }
};

struct Buffer {
  uint8_t* data;
  size_t size;

  bool reserve(size_t bytes, jpeg_dec_buffer_alloc_direction_t direction) {
    if (data && size >= bytes) return true;
    clear();
    const jpeg_decode_memory_alloc_cfg_t config = {.buffer_direction = direction};
    data = static_cast<uint8_t*>(jpeg_alloc_decoder_mem(bytes, &config, &size));
    return data != nullptr;
  }
  void clear() {
    if (data) heap_caps_free(data);
    data = nullptr;
    size = 0;
  }
};

jpeg_decoder_handle_t engine;
Buffer input, output;
// Одна полоса под той же блокировкой, что и DMA. Не держим третью копию кадра.
uint32_t strip[JPEG_HW_WIDTH / 16 * 65];
uint32_t last;

// DMA2D занимает сразу несколько прерываний на процессоре, открывшем
// декодер. Поток клиента может менять процессор. Открываем и закрываем
// движок на одном ядре, в первую очередь на свободном от стека Wi-Fi.
SemaphoreHandle_t finished;
int irq_cpu;
bool change_engine(int cpu, bool create) {
  struct Job { bool create; esp_err_t status; } job = {create, ESP_FAIL};
  const auto work = [](void* arg) {
    auto& j = *static_cast<Job*>(arg);
    if (j.create) {
      const jpeg_decode_engine_cfg_t config = {.timeout_ms = 100};
      jpeg_decoder_handle_t ready = nullptr;
      j.status = jpeg_new_decoder_engine(&config, &ready);
      if (j.status == ESP_OK) engine = ready;
    } else {
      j.status = jpeg_del_decoder_engine(engine);
      if (j.status == ESP_OK) engine = nullptr;
    }
    xSemaphoreGive(finished);
    vTaskSuspend(nullptr);
  };
  TaskHandle_t task;
  if (xTaskCreatePinnedToCore(work, "jpeg-irq", 4096, &job, 10, &task, cpu) != pdPASS) return false;
  xSemaphoreTake(finished, portMAX_DELAY);
  while (eTaskGetState(task) != eSuspended) vTaskDelay(1);
  vTaskDelete(task);
  if (job.status == ESP_OK) irq_cpu = cpu;
  return job.status == ESP_OK;
}

void release() {
  if (engine) change_engine(irq_cpu, false);
  input.clear();
  output.clear();
  last = 0;
}

// Уменьшаем прямо в буфере DMA до копирования в процесс плеера. Компоненты
// разнесены по слову с запасом на сумму четырёх значений RGB565.
inline uint32_t expand(uint32_t p) {
  return (p & 0xf81f) | ((p & 0x07e0) << 16);
}
void half(uint8_t* data, unsigned w, unsigned h) {
  auto* dst = reinterpret_cast<uint16_t*>(data);
  const auto* src = dst;
  for (unsigned y = 0; y < h; y += 2, src += w * 2) {
    for (unsigned x = 0; x < w; x += 2) {
      const auto* p = src + x;
      const uint32_t c = ((expand(p[0]) + expand(p[1]) + expand(p[w]) + expand(p[w + 1])
                           + 0x00401002u) >> 2) & 0x07e0f81fu;
      *dst++ = static_cast<uint16_t>(c | (c >> 16));
    }
  }
}

int decode(void*, const os_request* request, os_driver_call* call) {
  Lock lock;
  if (request->code == OS_CODE_DISCONNECT) {
    if (last == request->client) release();
    return OS_OK;
  }
  if (request->code != JPEG_HW_DECODE) return OS_E_NO_OPERATION;
  const uint32_t bytes = request->in_size;
  if (bytes < 4 || bytes > VIDEO_PACKET) return OS_E_BAD_VALUE;
  last = request->client;
  // Большинство кадров помещается в 32 КБ. Не выделять память заново на каждый кадр.
  if (!input.reserve((bytes + 32767) & ~32767u, JPEG_DEC_ALLOC_INPUT_BUFFER)) return OS_E_NO_MEMORY;
  const int got = os_driver_fetch(call, 0, input.data, bytes);
  if (got < 0) return got;
  if (uint32_t(got) != bytes || input.data[0] != 0xff || input.data[1] != 0xd8) return OS_E_BAD_VALUE;
  jpeg_decode_picture_info_t info = {};
  if (jpeg_decoder_get_info(input.data, bytes, &info) != ESP_OK) return OS_E_NO_OPERATION;
  const uint32_t w = info.width, h = info.height;
  if (!w || !h || w > JPEG_HW_WIDTH || h > JPEG_HW_HEIGHT || w % 16 ||
      info.sample_method != JPEG_DOWN_SAMPLING_YUV420) return OS_E_NO_OPERATION;
  const bool reduce = request->arg[0] == 2 && w >= 448 && h >= 2 && h % 2 == 0;
  const uint32_t div = reduce ? 2 : 1;
  const uint32_t visible = (w / div) * (h / div) * 2;
  const bool blocks = request->arg[0] == 4 && h % 4 == 0;
  if (request->out_size < (blocks ? visible / 4 : visible)) return OS_E_TOO_BIG;
  // При 640×360 последняя полоса MCU заканчивается на строке 368.
  const uint32_t padded = w * ((h + 15) & ~15u) * 2;
  if (!output.reserve(padded, JPEG_DEC_ALLOC_OUTPUT_BUFFER)) return OS_E_NO_MEMORY;
  if (!engine && !change_engine(1, true) && !change_engine(0, true)) return OS_E_BUSY;
  const jpeg_decode_cfg_t config = {
    .output_format = JPEG_DECODE_OUT_FORMAT_RGB565,
    .rgb_order = JPEG_DEC_RGB_ELEMENT_ORDER_BGR,  // младший байт первым
    .conv_std = JPEG_YUV_RGB_CONV_STD_BT601,
  };
  uint32_t decoded = 0;
  if (jpeg_decoder_process(engine, &config, input.data, bytes, output.data, padded, &decoded) != ESP_OK ||
      decoded != padded) {
    release();
    return OS_E_BAD_VALUE;
  }
  if (blocks) {
    // Полосы по 32 строки, не более 10240 байт, тот же scratch под мьютексом.
    const auto* rgb = reinterpret_cast<const uint16_t*>(output.data);
    auto* out = reinterpret_cast<blocks4::Block*>(strip);
    for (unsigned y = 0; y < h; y += 32) {
      const unsigned lines = h - y < 32 ? h - y : 32;
      for (unsigned k = 0; k < lines; k += 4)
        blocks4::band(rgb + (y + k) * w, w, out + (k / 4) * (w / 4));
      const unsigned n = lines * w / 2;
      const int sent = os_driver_store(call, y * w / 2, strip, n);
      if (sent < 0) return sent;
      if (unsigned(sent) != n) return OS_E_TOO_BIG;
    }
    os_driver_result(call, w, h, 0, 4);
    return OS_OK;
  }
  if (request->arg[0] == 3 && h % 8 == 0 && visible + visible / 64 <= request->out_size) {
    const auto* rows = reinterpret_cast<const tiles::Row*>(output.data);
    uint32_t offset = 0;
    for (unsigned y = 0; y < h; y += 8) {
      const unsigned n = 4 * tiles::pack(rows + y * (w / 16), w / 16, strip);
      const int sent = os_driver_store(call, offset, strip, n);
      if (sent < 0) return sent;
      if (unsigned(sent) != n) return OS_E_TOO_BIG;
      offset += n;
    }
    os_driver_result(call, w, h, 0, 3);
    return OS_OK;
  }
  if (reduce) half(output.data, w, h);
  const int sent = os_driver_store(call, 0, output.data, visible);
  if (sent < 0) return sent;
  if (uint32_t(sent) != visible) return OS_E_TOO_BIG;
  os_driver_result(call, w / div, h / div, reduce ? w : 0, reduce ? h : 0);
  return OS_OK;
}
}  // namespace

extern "C" int driver_start() {
  mutex = xSemaphoreCreateMutex();
  finished = xSemaphoreCreateBinary();
  if (!mutex || !finished) return OS_E_NO_MEMORY;
  return os_driver_provide("jpeg.hw", decode, nullptr);
}
