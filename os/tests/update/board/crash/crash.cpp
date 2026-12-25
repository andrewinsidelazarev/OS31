#include "os_driver.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
extern "C" int driver_start() {
  xTaskCreate([](void*) { vTaskDelay(pdMS_TO_TICKS(4000)); *reinterpret_cast<volatile int*>(4) = 1; }, "crash", 4096, nullptr, 5, nullptr);
  return 0;
}
