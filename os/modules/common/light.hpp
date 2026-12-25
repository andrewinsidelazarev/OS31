// Показать светодиодом, чем занята служба (abi/light.h). Вызывать можно хоть на каждый байт: чаще, чем нужно глазу, не
// сообщает. Службы light нет — ничего не делает.
#pragma once
#include "light.h"
#include "os.h"

class Light {
 public:
  void begin() { handle_ = os_open("light"); }
  void show(uint32_t what) {
    const uint32_t now = static_cast<uint32_t>(os_clock_us() / 1000);
    if (handle_ < 0 || now - told_[what] < step) return;
    told_[what] = now;                            // потоки могут сообщить и дважды: не страшно
    os_post(handle_, what, nullptr);
  }

 private:
  static constexpr uint32_t step = 40;            // мс
  int handle_ = -1;
  uint32_t told_[4] = {};
};
