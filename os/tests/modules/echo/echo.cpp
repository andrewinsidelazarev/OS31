#include <cstdlib>
#include "../echo.h"
#include "os.h"

static char buffer[8192];
static uint32_t clients_gone;
static const char place[] = "/sys/Echo.app\0\0/sys/data";      // место программы: его ядро хранит вместе с ней

// Запустить программу, которую прислали, и оставить работать
static int launch(uint32_t token, uint32_t size) {
  char* const image = static_cast<char*>(os_map(size));
  if (!image) return OS_E_NO_MEMORY;
  int status = OS_OK;
  for (uint32_t done = 0; done < size && status >= 0; done += status) if (!(status = os_fetch(token, done, image + done, size - done))) status = OS_E_BAD_VALUE;
  os_launch how = {};
  how.place = place; how.place_size = sizeof place;
  if (status >= 0) status = os_spawn_with(image, size, "sleep", 5, &how);
  os_unmap(image, size);
  return status < 0 ? status : static_cast<int>(how.process);
}
// После сбоя: спросить у ядра о своих программах, взять их под присмотр, снять и дождаться
static int adopt(uint32_t* ret) {
  os_program_info info;
  char text[64];
  ret[1] = ret[2] = 0;
  int size, last = 0;
  while ((size = os_program(last, &info, text, sizeof text)) >= 0) {
    last = info.process;
    ret[1] += size == sizeof place && !memcmp(text, place, size) && !strcmp(info.name, "victim");
    const int child = os_take(info.process);
    if (child < 0) return child;
    if (os_take(info.process) != child) return -100;                 // вторая ручка той же программе не нужна
    struct os_exit e = {};
    os_kill(child);
    const int ended = os_wait(0, &e, 3000);                          // ноль — любая из своих
    ret[2] += ended == child && e.reason == OS_EXIT_KILLED;
    os_close(child);
  }
  ret[0] = last;
  return size == OS_E_NOT_FOUND ? static_cast<int>(OS_OK) : size;
}

int main() {
  const int port = os_serve("echo");
  if (os_serve("files") != OS_E_DENIED) return 1;  // чужой интерфейс занять нельзя
  int passed = 0;
  for (;;) {
    os_request r;
    if (os_receive(port, &r, buffer, sizeof buffer, OS_FOREVER) < 0) continue;
    if (r.code == OS_CODE_DISCONNECT) { ++clients_gone; continue; }
    uint32_t ret[4] = {r.arg[0], r.arg[1], r.arg[2], r.arg[3]};
    switch (r.code) {
      case ECHO_COPY:
        for (uint32_t done = 0; done < r.in_size; ) {
          const int part = done ? os_fetch(r.token, done, buffer, sizeof buffer) : r.in_size < sizeof buffer ? (int)r.in_size : (int)sizeof buffer;
          if (part <= 0) break;
          os_store(r.token, done, buffer, part);
          done += part;
        }
        os_reply(r.token, 7, ret, nullptr, 0);
        break;
      case ECHO_WHO: ret[0] = r.kind; os_reply(r.token, OS_OK, ret, r.from, strlen(r.from)); break;
      case ECHO_CRASH: *reinterpret_cast<volatile int*>(0x50000000) = 1; break;
      case ECHO_SLOW: os_sleep_ms(r.arg[0]); os_reply(r.token, OS_OK, ret, nullptr, 0); break;
      case ECHO_SILENT: break;  // не отвечаем никогда
      case ECHO_POST:
        if (r.passed > 0) passed = r.passed;
        for (uint32_t i = 0; i < r.arg[0]; ++i) { const uint32_t arg[4] = {i, 1, 2, 3}; ret[0] = os_post(passed, 100 + i, arg); }
        os_reply(r.token, r.passed, ret, nullptr, 0);
        break;
      case ECHO_COUNT: ret[0] = clients_gone; os_reply(r.token, OS_OK, ret, nullptr, 0); break;
      case ECHO_RIGHT: ret[0] = os_right(r.token, "spawn"); ret[1] = os_right(r.token, "spaw"); os_reply(r.token, OS_OK, ret, nullptr, 0); break;
      case ECHO_LAUNCH: { const int number = launch(r.token, r.in_size); ret[0] = number; os_reply(r.token, number < 0 ? number : static_cast<int>(OS_OK), ret, nullptr, 0); break; }
      case ECHO_ADOPT: { const int status = adopt(ret); os_reply(r.token, status, ret, nullptr, 0); break; }
      case ECHO_HANG: for (;;) __asm__ volatile(""); break;  // зависнуть
      default: os_reply(r.token, OS_E_NO_OPERATION, nullptr, nullptr, 0);
    }
  }
}
