// Проверка на плате: ядро читает свою PSRAM, пока на соседнем ядре процессора идёт программа.
//
// Кэш данных у ядер процессора общий. Если программа крутится в коротком цикле и всё время трогает память, обращение соседнего ядра
// процессора может ждать своей очереди долго, до следующего такта системных часов (1 мс). Чип после сброса терпит только 65535 тактов
// и отвечает ошибкой, поэтому ядро этот предел снимает (kernel/main/memory.cpp). Без этого проверка останавливает всю ОС.
//
// Вызов 1: читать arg[0] миллисекунд на ядре процессора arg[1]. В ответе: сколько проходов дали неверную сумму, сколько микросекунд
// ждало самое медленное чтение и сколько килобайт прочитано. Кусок больше кэша данных (64 КБ), поэтому каждая строка кэша берётся
// из самой PSRAM.
#include "os_driver.h"
#include "esp_cpu.h"
#include "esp_heap_caps.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/queue.h"
#include "freertos/task.h"
#include "riscv/csr.h"
#include "riscv/encoding.h"

namespace {

constexpr uint32_t size = 512 * 1024, line = 64, cycles_in_us = 320;
uint8_t* area;
uint32_t right_sum;

struct Reading { uint32_t ms, wrong, longest, passes; QueueHandle_t done; };

void read(void* argument) {
  Reading& r = *static_cast<Reading*>(argument);
  const int64_t end = esp_timer_get_time() + r.ms * 1000;
  do {
    const uint32_t old = RV_CLEAR_CSR(mstatus, MSTATUS_MIE);  // чтобы в срок чтения не попадала работа других потоков
    uint32_t sum = 0, before = esp_cpu_get_cycle_count();
    for (uint32_t i = 0; i < size; i += line) {
      for (uint32_t k = 0; k < line; ++k) sum += static_cast<volatile uint8_t*>(area)[i + k];
      const uint32_t now = esp_cpu_get_cycle_count();
      if (now - before > r.longest) r.longest = now - before;
      before = now;
    }
    RV_SET_CSR(mstatus, old & MSTATUS_MIE);
    r.wrong += sum != right_sum;
    ++r.passes;
  } while (esp_timer_get_time() < end);
  const uint8_t ready = 1;
  xQueueSend(r.done, &ready, portMAX_DELAY);
  vTaskDelete(nullptr);
}

int handle(void*, const os_request* request, os_driver_call* call) {
  if (request->code == OS_CODE_DISCONNECT) return OS_OK;
  if (request->code != 1 || request->arg[1] > 1) return OS_E_NO_OPERATION;
  Reading r = {request->arg[0], 0, 0, 0, xQueueCreate(1, 1)};
  uint8_t ready;
  if (!r.done) return OS_E_NO_MEMORY;
  const bool started = xTaskCreatePinnedToCore(read, "membus", 3072, &r, 12, nullptr, request->arg[1]) == pdPASS;
  if (started) xQueueReceive(r.done, &ready, portMAX_DELAY);
  vQueueDelete(r.done);
  if (!started) return OS_E_NO_MEMORY;
  os_driver_result(call, r.wrong, r.longest / cycles_in_us, r.passes * (size / 1024), 0);
  return OS_OK;
}

}  // namespace

extern "C" int driver_start() {
  area = static_cast<uint8_t*>(heap_caps_malloc(size, MALLOC_CAP_SPIRAM));
  if (!area) return OS_E_NO_MEMORY;
  for (uint32_t i = 0; i < size; ++i) right_sum += area[i] = i * 7 + (i >> 8);
  return os_driver_provide("membus", handle, nullptr);
}
