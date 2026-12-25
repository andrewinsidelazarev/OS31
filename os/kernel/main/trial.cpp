// Пробный запуск новой копии ОС.
//
// Кто запустится, решает загрузчик ESP-IDF. Новую копию он запускает один раз и сразу отмечает, что она на пробе. Плата
// перезапустилась, а отметка осталась, — значит, копия не справилась, и загрузчик берёт прежнюю.
//
// Упавшее ядро перезапускается само. А зависшее — нет, поэтому на время пробы ядро заводит аппаратного сторожа, RTC
// watchdog: он сбросит плату, что бы с ней ни случилось. Снимет его драйвер slots, когда служба update решит, что новая
// версия исправна. Заводить сторожа — дело ядра, а не драйвера: негодным может оказаться и драйвер.
#include "trial.hpp"
#include "esp_log.h"
#include "esp_ota_ops.h"
#include "hal/wdt_hal.h"
#include "slots.h"
#include "soc/rtc.h"

namespace os {

void trial_begin() {
  esp_ota_img_states_t state = ESP_OTA_IMG_UNDEFINED;
  const esp_partition_t* const running = esp_ota_get_running_partition();
  esp_log_level_set("esp_image", ESP_LOG_WARN);   // проверку каждого куска ядра при обновлении в журнал не писать
  const bool trial = running && esp_ota_get_state_partition(running, &state) == ESP_OK && state == ESP_OTA_IMG_PENDING_VERIFY;
  // Сторож уже идёт: его завёл загрузчик на время запуска, и ESP-IDF оставила его нам (sdkconfig.defaults).
  wdt_hal_context_t watchdog = RWDT_HAL_CONTEXT_DEFAULT();
  wdt_hal_write_protect_disable(&watchdog);
  if (trial) {
    const uint32_t ticks = static_cast<uint64_t>(SLOTS_TRIAL_MS) * rtc_clk_slow_freq_get_hz() / 1000;
    wdt_hal_feed(&watchdog);
    wdt_hal_config_stage(&watchdog, WDT_STAGE0, ticks, WDT_STAGE_ACTION_RESET_RTC);
    ESP_LOGW("kernel", "this version is on trial: if it fails, the previous one comes back");
  } else {
    wdt_hal_disable(&watchdog);
  }
  wdt_hal_write_protect_enable(&watchdog);
}

}  // namespace os

extern "C" void os_driver_trial_end() {
  wdt_hal_context_t watchdog = RWDT_HAL_CONTEXT_DEFAULT();
  wdt_hal_write_protect_disable(&watchdog);
  wdt_hal_disable(&watchdog);
  wdt_hal_write_protect_enable(&watchdog);
}
