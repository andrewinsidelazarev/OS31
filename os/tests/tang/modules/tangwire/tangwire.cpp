// Проверка на плате, к которой не подключено НИЧЕГО: ведомый линии LINK вместо Tang.
//
// Ведущий — настоящий драйвер tang. Здесь ядро 1 процессора смотрит на те же выводы и ведёт себя, как fb_link.sv: биты принимает по
// фронту такта, тетрады ответа выдаёт по спаду. Второго хозяина у вывода быть не может, поэтому отвечает оно подтяжками: ведущий в
// это время линии данных отпустил, и подтяжка вверх — единица, вниз — ноль. Перезаряжается вывод около микросекунды, так что
// частота — 100 кГц.
//
// Вызов 1: одни ли мы. ret0 = 1 — на линии CS ничего не висит (на VDAC4 она подтянута, а без питания лежит на нуле).
// Вызов 2: слушать, arg0 — сколько обменов; вернётся, когда слушатель готов. Вызов 3: дождаться конца; ret: записано слов, тактов в
// последнем обмене, обменов; ответ — пары «номер слова, слово».
#include "os_driver.h"
#include "driver/gpio.h"
#include "esp_heap_caps.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "soc/io_mux_struct.h"
#include "soc/soc.h"
#include "soc/usb_serial_jtag_struct.h"
// Регистры по адресам: имена, которые им даёт компоновщик ядра, драйверам не видны.
#define IO_MUX (*reinterpret_cast<io_mux_dev_t*>(DR_REG_IO_MUX_BASE))
#define USB_SERIAL_JTAG (*reinterpret_cast<usb_serial_jtag_dev_t*>(DR_REG_USB_SERIAL_JTAG_BASE))
#include "hal/gpio_ll.h"
#include "soc/gpio_reg.h"

namespace {

constexpr uint32_t limit = 600, command_end = 8, address_end = 16, answer_start = address_end + 8;
gpio_num_t cs, sck, io[4];
uint32_t (*log)[2];
uint32_t logged, clocks, wanted, heard;
SemaphoreHandle_t ready, done;

inline bool level(gpio_num_t pin) { return pin < 32 ? REG_READ(GPIO_IN_REG) >> pin & 1 : REG_READ(GPIO_IN1_REG) >> (pin - 32) & 1; }
inline uint32_t nibble() {
  const uint32_t low = REG_READ(GPIO_IN_REG), high = REG_READ(GPIO_IN1_REG);
  uint32_t out = 0;
  for (int i = 0; i < 4; ++i) out |= ((io[i] < 32 ? low >> io[i] : high >> (io[i] - 32)) & 1) << i;
  return out;
}
inline void answer(uint32_t bits) {
  for (int i = 0; i < 4; ++i) {
    if (bits >> i & 1) { gpio_ll_pulldown_dis(&GPIO, io[i]); gpio_ll_pullup_en(&GPIO, io[i]); }
    else { gpio_ll_pullup_dis(&GPIO, io[i]); gpio_ll_pulldown_en(&GPIO, io[i]); }
  }
}
uint32_t value_of(uint32_t word) { return 0x56444334u ^ word * 0x9E3779B1u; }  // то же число считает tangtest

void one() {                                      // один обмен; CS уже на нуле
  uint32_t cycles = 0, command = 0, address = 0, word = 0, count = 0, at = 0, out = 0, given = 0;
  bool last = level(sck);
  while (!level(cs)) {
    const bool now = level(sck);
    if (now == last) continue;
    last = now;
    if (now) {
      const uint32_t bits = nibble();
      if (cycles < command_end) command = command << 1 | (bits & 1);
      else if (cycles < address_end) address = address << 4 | bits;
      else if (command == 1) {
        if (!count) at = address / 4;
        word = word << 4 | bits;
        if (++count % 8 == 0 && logged < limit) { log[logged][0] = at++; log[logged++][1] = word; }
      }
      ++cycles;
    } else if (command == 2 && cycles >= answer_start) {
      if (given % 8 == 0) out = value_of(address / 4 + given / 8);
      answer(out >> 28);
      out <<= 4;
      ++given;
    }
  }
  clocks = cycles;
}
void listen(void*) {
  while (!level(cs)) {}
  xSemaphoreGive(ready);
  for (heard = 0; heard < wanted; ++heard) {
    const int64_t start = esp_timer_get_time();
    while (level(cs)) if (esp_timer_get_time() - start > 500'000) goto out;
    uint32_t state;
    __asm__ volatile("csrrci %0, mstatus, 8" : "=r"(state));  // прерывание длиннее полутакта — и фронт пропущен
    one();
    __asm__ volatile("csrs mstatus, %0" : : "r"(state & 8));
    answer(15);
  }
out:
  xSemaphoreGive(done);
  vTaskDelete(nullptr);
}

int handle(void*, const os_request* request, os_driver_call* call) {
  switch (request->code) {
    case OS_CODE_DISCONNECT: return OS_OK;
    case 1: {                                     // своя подтяжка сильнее ничего и слабее чужих 10 кОм
      gpio_set_direction(cs, GPIO_MODE_INPUT);
      gpio_set_pull_mode(cs, GPIO_PULLDOWN_ONLY);
      vTaskDelay(2);
      const bool low = !gpio_get_level(cs);
      gpio_set_pull_mode(cs, GPIO_PULLUP_ONLY);
      vTaskDelay(2);
      os_driver_result(call, low && gpio_get_level(cs), 0, 0, 0);
      return OS_OK;
    }
    case 2:
      gpio_ll_input_enable(&GPIO, cs);
      gpio_ll_input_enable(&GPIO, sck);
      for (const gpio_num_t pin : io) gpio_ll_input_enable(&GPIO, pin);
      wanted = request->arg[0];
      logged = clocks = 0;
      if (xTaskCreatePinnedToCore(listen, "tangwire", 3072, nullptr, 22, nullptr, 1) != pdPASS) return OS_E_NO_MEMORY;
      xSemaphoreTake(ready, portMAX_DELAY);
      return OS_OK;
    case 3:
      xSemaphoreTake(done, portMAX_DELAY);
      os_driver_result(call, logged, clocks, heard, 0);
      return request->out_size >= logged * 8 ? os_driver_store(call, 0, log, logged * 8) < 0 ? OS_E_BAD_ADDRESS : OS_OK : OS_E_TOO_BIG;
    default: return OS_E_NO_OPERATION;
  }
}

}  // namespace

extern "C" int driver_start() {
  static constexpr const char* names[] = {"tang.io0", "tang.io1", "tang.io2", "tang.io3"};
  for (int i = 0; i < 4; ++i) io[i] = static_cast<gpio_num_t>(os_driver_board(names[i]));
  cs = static_cast<gpio_num_t>(os_driver_board("tang.cs"));
  sck = static_cast<gpio_num_t>(os_driver_board("tang.sck"));
  if (cs < 0) return OS_E_NOT_FOUND;
  ready = xSemaphoreCreateBinary();
  done = xSemaphoreCreateBinary();
  log = static_cast<uint32_t (*)[2]>(heap_caps_malloc(limit * sizeof *log, MALLOC_CAP_INTERNAL));
  return ready && done && log ? os_driver_provide("tangwire", handle, nullptr) : static_cast<int>(OS_E_NO_MEMORY);
}
