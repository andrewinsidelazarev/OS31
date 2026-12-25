// Описание платы: какая линия на каком выводе GPIO.
//
// Это текст в своём разделе flash, отдельно от ядра и модулей. Поэтому одна и та же ОС работает на платах с разной
// разводкой, а обновление ОС разводку не трогает. Примеры — в папке boards.
//
// Третье слово в строке вывода — что делать с ним, пока его не взял драйвер: up и down — слабая подтяжка вверх или вниз,
// low — выдавать ноль. Нужно линиям, которые в плату заведены, а драйвера для них ещё нет: вывод без подтяжки, на котором
// висит дорожка, ловит всё, что идёт рядом. Espressif советует такие выводы без присмотра не оставлять.
#include "module.hpp"
#include <cstdlib>
#include <cstring>
#include "driver/gpio.h"
#include "esp_attr.h"
#include "esp_log.h"
#include "esp_partition.h"
#include "esp_private/esp_gpio_reserve.h"
#include "hal/gpio_ll.h"
#include "os_driver.h"
#include "soc/soc_caps.h"

namespace os {

static const char* const tag = "board";

struct Line { char name[OS_NAME_SIZE]; int value; };
static Line lines[48];
static int line_count;

static bool hold(int pin, const char* how) {
  const bool low = !strcmp(how, "low"), up = !strcmp(how, "up");
  if (!low && !up && strcmp(how, "down")) return false;
  gpio_set_level(static_cast<gpio_num_t>(pin), 0);
  gpio_config_t config = {};
  config.pin_bit_mask = BIT64(pin);
  config.mode = low ? GPIO_MODE_OUTPUT : GPIO_MODE_INPUT;
  config.pull_up_en = up ? GPIO_PULLUP_ENABLE : GPIO_PULLUP_DISABLE;
  config.pull_down_en = !low && !up ? GPIO_PULLDOWN_ENABLE : GPIO_PULLDOWN_DISABLE;
  const bool good = gpio_config(&config) == ESP_OK;
  esp_gpio_revoke(BIT64(pin));                    // вывод ничей: IDF считает занятым всякий выход и предупредила бы драйвер, который его возьмёт
  return good;
}

void board_begin() {
  EXT_RAM_BSS_ATTR static char text[4097];
  const esp_partition_t* const place = esp_partition_find_first(ESP_PARTITION_TYPE_ANY, ESP_PARTITION_SUBTYPE_ANY, "board");
  if (!place || esp_partition_read(place, 0, text, sizeof text - 1) != ESP_OK || !*text || *text == '\xFF') {
    ESP_LOGE(tag, "no board description: drivers of external lines will not work (build.ps1 -Board name -Flash)");
    return;
  }
  if (char* const end = strchr(text, '\xFF')) *end = 0;  // дальше — стёртая flash
  char* rest = nullptr;
  ESP_LOGI(tag, "%s", strtok_r(text, "\r\n", &rest));
  uint64_t used = 0;
  while (char* const line = strtok_r(nullptr, "\r\n", &rest)) {
    char* const space = strchr(line, ' ');
    if (*line == '#' || !space) continue;
    *space = 0;
    char* const how = strchr(space + 1, ' ');
    if (how) *how = 0;
    const bool pin = !strncmp(space + 1, "gpio", 4);
    const int value = atoi(space + (pin ? 5 : 1));
    // Ошибка в описании может остановить весь чип: на части выводов — flash и PSRAM самой ОС. Такую строку пропустить.
    const char* fault = strlen(line) >= OS_NAME_SIZE || line_count == sizeof lines / sizeof *lines ? "does not fit" : nullptr;
    if (pin && !GPIO_IS_VALID_GPIO(value)) fault = "no such pin";
    else if (pin && esp_gpio_is_reserved(BIT64(value))) fault = "pin is used by ESP memory";
    else if (pin && used & BIT64(value)) fault = "pin is listed twice";
    else if (how && (!pin || !hold(value, how + 1))) fault = "unknown state of the pin";
    if (fault) { ESP_LOGE(tag, "%s %s: %s", line, space + 1, fault); continue; }
    if (pin) used |= BIT64(value);
#if SOC_GPIO_SUPPORT_PIN_HYS_FILTER
    // Гистерезис входа. Вход без него считает сигнал единицей выше одного порога и нулём — ниже него же. Фронт с дрожью
    // вблизи порога (буферы, разъёмы, длинные дорожки чужой платы) такой вход принимает за несколько фронтов, и на
    // тактовой линии появляется лишний такт. С гистерезисом порогов два: вверх — повыше, вниз — пониже, и дрожь между
    // ними не видна. У ESP32-S31 гистерезис выключен, пока не прожжён бит eFuse HYS_EN_PAD либо пока его не включит
    // программа (IO_MUX: hys_sel, hys_en); драйверы ESP-IDF этого не делают. eFuse не трогаем: включаем сами, на каждом
    // выводе из описания платы.
    if (pin) gpio_ll_pin_input_hysteresis_enable(&GPIO, value);
#endif
    Line& to = lines[line_count++];
    strcpy(to.name, line);
    to.value = value;
  }
}

}  // namespace os

extern "C" int os_driver_board(const char* name) {
  for (int i = 0; i < os::line_count; ++i) if (!strcmp(os::lines[i].name, name)) return os::lines[i].value;
  return -1;
}
