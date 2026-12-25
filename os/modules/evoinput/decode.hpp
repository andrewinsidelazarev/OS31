// Кадр INPUT от Evo → события устройств. Кадр: [джойстик][кнопки мыши][X][Y][байты PS/2…].
#pragma once
#include <stddef.h>
#include "input.h"

namespace evo {

class Decoder {
 public:
  // Три устройства Evo; порядок — как в devices().
  enum { Keyboard = 0, Mouse = 1, Joystick = 2, Count = 3 };
  class Sink { public: virtual ~Sink() = default; virtual void item(int device, const input_item& item) = 0; };

  void reset() { *this = Decoder(); }                      // Evo сбросили: что было нажато, неизвестно
  void frame(const uint8_t* data, size_t size, Sink& sink);

 private:
  void mouse(uint8_t port, uint8_t x, uint8_t y, Sink& sink);
  void key(uint8_t byte, Sink& sink);

  bool mouse_seen_ = false, extended_ = false, releasing_ = false;
  uint8_t pause_ = 0;                                      // внутри кода клавиши Pause
  uint8_t mouse_port_ = 0, x_ = 0, y_ = 0, joystick_ = 0;
};

}  // namespace evo
