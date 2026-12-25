#include "decode.hpp"

namespace evo {
namespace {

// PS/2, набор 2 → код USB HID. Нажатие — один байт, отпускание — F0 и тот же байт. У «расширенных» клавиш (стрелки,
// Insert, правый Ctrl…) впереди ещё E0: «E0 75» — стрелка вверх нажата, «E0 F0 75» — отпущена.
constexpr uint8_t plain[132] = {
  /* 00 */ 0, 66, 0, 62, 60, 58, 59, 69, 0, 67, 65, 63, 61, 43, 53, 0,
  /* 10 */ 0, 226, 225, 0, 224, 20, 30, 0, 0, 0, 29, 22, 4, 26, 31, 0,
  /* 20 */ 0, 6, 27, 7, 8, 33, 32, 0, 0, 44, 25, 9, 23, 21, 34, 0,
  /* 30 */ 0, 17, 5, 11, 10, 28, 35, 0, 0, 0, 16, 13, 24, 36, 37, 0,
  /* 40 */ 0, 54, 14, 12, 18, 39, 38, 0, 0, 55, 56, 15, 51, 19, 45, 0,
  /* 50 */ 0, 0, 52, 0, 47, 46, 0, 0, 57, 229, 40, 48, 0, 49, 0, 0,
  /* 60 */ 0, 100, 0, 0, 0, 0, 42, 0, 0, 89, 0, 92, 95, 0, 0, 0,
  /* 70 */ 98, 99, 90, 93, 94, 96, 41, 83, 68, 87, 91, 86, 85, 97, 71, 0,
  /* 80 */ 0, 0, 0, 64,
};
constexpr uint8_t extended[][2] = {
  {0x11, INPUT_KEY_RIGHT_ALT}, {0x14, INPUT_KEY_RIGHT_CTRL}, {0x1F, INPUT_KEY_LEFT_GUI}, {0x27, INPUT_KEY_RIGHT_GUI}, {0x2F, INPUT_KEY_MENU},
  {0x4A, INPUT_KEY_PAD_SLASH}, {0x5A, INPUT_KEY_PAD_ENTER}, {0x69, INPUT_KEY_END}, {0x6B, INPUT_KEY_LEFT}, {0x6C, INPUT_KEY_HOME},
  {0x70, INPUT_KEY_INSERT}, {0x71, INPUT_KEY_DELETE}, {0x72, INPUT_KEY_DOWN}, {0x74, INPUT_KEY_RIGHT}, {0x75, INPUT_KEY_UP},
  {0x7A, INPUT_KEY_PAGE_DOWN}, {0x7C, INPUT_KEY_PRINT}, {0x7D, INPUT_KEY_PAGE_UP},
};

input_item pressed(uint8_t code, bool down) { return {0, INPUT_KEYBOARD, code, down, 0, 0}; }

}  // namespace

void Decoder::frame(const uint8_t* data, size_t size, Sink& sink) {
  if (size < 4) return;
  const uint8_t joystick = data[0] & 0x1F;  // джойстика нет — Evo шлёт 0
  if (joystick != joystick_) {
    joystick_ = joystick;
    sink.item(Joystick, {0, INPUT_JOYSTICK, joystick, 0, 0, 0});
  }
  mouse(data[1], data[2], data[3], sink);
  for (size_t i = 4; i < size; ++i) key(data[i], sink);
}

// Счётчики мыши Kempston считают по кругу 0…255, поэтому сдвиг — разность со знаком. Кнопки в порту: нажата — 0. Колесо —
// четыре старших разряда того же порта, растёт, когда крутят на себя.
void Decoder::mouse(uint8_t port, uint8_t x, uint8_t y, Sink& sink) {
  if (!mouse_seen_) {
    if (port == 0xFF && x == 0xFF && y == 0xFF) return;  // мыши нет: порты никто не отдаёт
    mouse_seen_ = true;  // появилась: её счётчики — начало отсчёта
    x_ = x;
    y_ = y;
    mouse_port_ = port | 7;  // кнопки — «отпущены»: нажатая даст событие
  }
  const int dx = static_cast<int8_t>(x - x_), dy = -static_cast<int8_t>(y - y_);  // у порта Y растёт вверх
  int wheel = ((mouse_port_ >> 4) - (port >> 4)) & 15;
  if (wheel > 7) wheel -= 16;
  const bool buttons = (port ^ mouse_port_) & 7;
  x_ = x;
  y_ = y;
  mouse_port_ = port;
  if (dx || dy || wheel || buttons)
    sink.item(Mouse, {0, INPUT_MOUSE, static_cast<uint8_t>(~port & 7), static_cast<uint16_t>(dx), static_cast<uint16_t>(dy), static_cast<uint16_t>(wheel)});
}

void Decoder::key(uint8_t byte, Sink& sink) {
  if (byte == 0xFF) {  // очередь контроллера AVR переполнилась: что пропало, неизвестно, поэтому всё считается отпущенным
    extended_ = releasing_ = false;
    pause_ = 0;
    sink.item(Keyboard, {});
    return;
  }
  // Клавиша Pause — особая: «E1 14 77» нажата, «E1 F0 14 F0 77» отпущена.
  if (byte == 0xE1) { pause_ = 1; releasing_ = false; return; }
  if (byte == 0xE0) { extended_ = true; return; }
  if (byte == 0xF0) { releasing_ = true; return; }
  const bool wide = extended_, down = !releasing_;
  extended_ = releasing_ = false;
  if (pause_) {
    if (byte == 0x14) return;
    pause_ = 0;
    if (byte == 0x77) { sink.item(Keyboard, pressed(INPUT_KEY_PAUSE, down)); return; }
  }
  uint8_t code = 0;
  if (!wide) code = byte < sizeof plain ? plain[byte] : 0;
  else for (const auto& e : extended) if (e[0] == byte) code = e[1];  // «E0 12» и «E0 59» — ложный Shift у Print Screen: пропустить
  if (code) sink.item(Keyboard, pressed(code, down));
}

}  // namespace evo
