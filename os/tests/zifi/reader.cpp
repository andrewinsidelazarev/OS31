// Разбор zifi.ini той же программой, что стоит в прошивке ESP32-S3: Firmware/src/config.cpp. Проверка сверяет с ней каждый записанный файл.
#include <cstdio>
#include <cstring>

#include "zifi/config.hpp"

extern "C" __declspec(dllexport) int s3_read(const unsigned char* text, size_t size, char* out, size_t room) {
  static zifi::IniConfig config;
  char error[64] = {};
  if (!config.parse(text, size, error, sizeof error)) {
    snprintf(out, room, "%s", error);
    return 0;
  }
  snprintf(out, room, "%s\n%s\n%d\n%s\n%u", config.ssid(), config.password(), config.timezoneHours(), config.proxyHost(), config.proxyPort());
  return 1;
}
