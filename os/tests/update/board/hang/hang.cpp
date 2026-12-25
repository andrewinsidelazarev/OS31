// Через 4 секунды занимает оба ядра процессора навсегда: ни службам, ни сети времени не достаётся.
#include "os_driver.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
extern "C" int driver_start() {
  for (int core = 0; core < 2; ++core)
    xTaskCreatePinnedToCore([](void*) { vTaskDelay(pdMS_TO_TICKS(4000)); for (;;) __asm__ volatile("nop"); }, "hang", 4096, nullptr, configMAX_PRIORITIES - 1, nullptr, core);
  return 0;
}
