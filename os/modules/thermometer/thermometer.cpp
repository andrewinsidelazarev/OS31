// Драйвер: датчик температуры в самой микросхеме (abi/thermometer.h).
//
// Датчик в микросхеме один, и им же пользуется Wi-Fi: от нагрева уходит частота передатчика, и её приходится поправлять. Поэтому включаем и
// читаем его теми же функциями ESP-IDF, что и Wi-Fi: очередь к датчику и счёт тех, кому он нужен, — внутри них.
#include "os_driver.h"
#include "thermometer.h"
#include "driver/temperature_sensor.h"
#include "esp_private/sar_periph_ctrl.h"
#include "hal/temperature_sensor_ll.h"

namespace {

int handle(void*, const os_request* request, os_driver_call* call) {
  switch (request->code) {
    case OS_CODE_DISCONNECT: return OS_OK;
    case THERMOMETER_READ: {
      // Готовая temperature_sensor_get_celsius считает с дробными числами, а поток, который взялся за них внутри ядра, навсегда остаётся на
      // том ядре процессора, где стоял. Поэтому складываем сами, в целых: градусы датчика минус его ошибка, измеренная на заводе. Она
      // записана в микросхеме в десятых долях градуса.
      bool other_range = false;                    // стало жарче или холоднее — датчик сам перешёл на другой диапазон
      const int degrees = temp_sensor_get_raw_value(&other_range);
      os_driver_result(call, degrees * 10 - temperature_sensor_ll_load_calib_param(), 0, 0, 0);
      return OS_OK;
    }
    default: return OS_E_NO_OPERATION;
  }
}

}  // namespace

extern "C" int driver_start() {
  temperature_sensor_config_t how = {};
  how.range_min = -10;                             // в этом диапазоне датчик точнее всего: ошибка до 1 °C
  how.range_max = 80;
  temperature_sensor_handle_t sensor;
  if (temperature_sensor_install(&how, &sensor) != ESP_OK || temperature_sensor_enable(sensor) != ESP_OK) return OS_E_IO;
  return os_driver_provide("thermometer", handle, nullptr);
}
