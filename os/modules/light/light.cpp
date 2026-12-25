// Служба light: светодиод показывает, чем занята ОС (abi/light.h).
//
// Пока ОС запускается, он погашен. Запустилась — белый. О делах службы сообщают событиями; каждое показывается не меньше
// step миллисекунд, чтобы глаз успел заметить, а идущее без перерыва — всё время.
#include "light.h"
#include <cstdlib>
#include "led.h"
#include "os.h"
#include "settings.h"

namespace {

constexpr uint32_t step = 80, start_limit = 8000;  // мс
constexpr uint32_t colors[] = {0xFFFFFF, 0x00FF00, 0xFF0000, 0x0000FF};  // готова, принято, отдано, записано
constexpr uint32_t kinds = sizeof colors / sizeof *colors;
int led, settings, brightness = 10;               // в полную силу такой светодиод слепит
uint32_t shown = ~0u;

uint32_t now_ms() { return static_cast<uint32_t>(os_clock_us() / 1000); }

void show(uint32_t color) {
  uint32_t dim = 0;
  for (int shift = 0; shift < 24; shift += 8) dim |= ((color >> shift & 255) * brightness + 99) / 100 << shift;
  if (dim == shown) return;
  shown = dim;
  os_call c = {};
  c.code = LED_SET;
  c.arg[0] = dim;
  c.timeout_ms = OS_FOREVER;
  os_do_call(led, &c);
}

void read_brightness() {
  static constexpr char key[] = "light.brightness";
  char text[8] = {};
  os_call c = {};
  c.code = SETTINGS_GET;
  c.in = key; c.in_size = sizeof key - 1;
  c.out = text; c.out_size = sizeof text - 1;
  c.timeout_ms = OS_FOREVER;
  int value = 10;
  if (os_do_call(settings, &c) == OS_OK) value = atoi(text);
  brightness = value < 0 ? 0 : value > 100 ? 100 : value;
}
void watch_settings(int changes) {
  static constexpr char prefix[] = "light.";
  os_call c = {};
  c.code = SETTINGS_WATCH;
  c.in = prefix; c.in_size = sizeof prefix - 1;
  c.pass = changes;
  c.timeout_ms = OS_FOREVER;
  os_do_call(settings, &c);
  read_brightness();
}

bool started() {                                  // все модули, кому пора, уже работают
  os_module_info m;
  for (uint32_t i = 0; os_module(i, &m) == OS_OK; ++i) if (m.state == OS_MODULE_WAITING) return false;
  return true;
}

}  // namespace

int main() {
  led = os_open("led");
  settings = os_open("settings");
  const int port = os_serve("light"), changes = os_port();
  if (led < 0 || settings < 0 || port < 0 || changes < 0) return 1;
  watch_settings(changes);
  bool told[kinds] = {}, ready = false;           // told — с прошлого показа о деле сообщали снова
  const uint32_t start = now_ms();
  uint32_t kind = 0, next = start;                // что показано; когда сменить
  for (;;) {
    const int32_t left = static_cast<int32_t>(next - now_ms());
    os_request r;
    const int status = os_receive(0, &r, nullptr, 0, ready && !kind ? static_cast<uint32_t>(OS_FOREVER) : left > 0 ? left : 0);
    if (status >= 0) {
      if (r.token) os_reply(r.token, OS_E_NO_OPERATION, nullptr, nullptr, 0);
      if (r.passed > 0) os_close(r.passed);
      if (r.port == changes) {
        if (r.code == OS_CODE_DISCONNECT) watch_settings(changes); else read_brightness();
        if (ready) show(colors[kind]);
      } else if (!r.token && r.code && r.code < kinds) {
        told[r.code] = true;
      }
    }
    const uint32_t now = now_ms();
    if ((!ready || kind) && static_cast<int32_t>(next - now) > 0) continue;
    next = now + step;
    if (!ready && !(ready = started() || now - start > start_limit)) continue;
    // Следующее по кругу дело, о котором сообщали; нет таких — белый.
    uint32_t chosen = 0;
    for (uint32_t i = 1; i <= kinds && !chosen; ++i) if (told[(kind + i) % kinds]) chosen = (kind + i) % kinds;
    kind = chosen;
    told[kind] = false;
    show(colors[kind]);
  }
}
