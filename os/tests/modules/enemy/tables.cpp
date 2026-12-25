// Враждебная программа с правом читать файлы: открыть все, какие дадут, занять все подписки на события и завалить один диск чтениями.
// Вид «drop» зовёт и бросает вызовы.
// Здесь же вид «guest» — обычная программа, которой в это время нужно то же самое.
#include "clock.h"
#include "enemy.hpp"
#include "files.h"
#include "wifi.h"

static const char path[] = "/ram16/общий.bin";

static int ask(int service, uint32_t code, uint32_t a, const void* in, uint32_t in_size, void* out, uint32_t out_size, uint32_t* ret = nullptr, int pass = 0, uint32_t ms = 20000) {
  os_call c = {};
  c.code = code;
  c.arg[0] = a;
  c.in = in; c.in_size = in_size;
  c.out = out; c.out_size = out_size;
  c.pass = pass;
  c.timeout_ms = ms;
  const int status = os_do_call(service, &c);
  if (ret) *ret = c.ret[0];
  return status;
}

static int watch_all(const char* name, uint32_t code) {  // сколько подписок дали; порт сразу закрыт — служба держит его одна
  const int service = os_open(name);
  int count = 0;
  for (int status = OS_OK; status == OS_OK && count < 99; count += status == OS_OK) {
    const int port = os_port();
    status = ask(service, code, 0, nullptr, 0, nullptr, 0, nullptr, port);
    os_close(port);
  }
  return count;
}

static int take_everything() {
  int opened = 0;
  for (int refused = 0; refused < 3; ) {            // каждые восемь файлов — через новую связь со службой: вдруг она считает по связям
    const int files = os_open("files");
    for (int i = 0; i < 8; ++i) {
      if (ask(files, FILES_OPEN, FILES_FOR_READ, path, sizeof path - 1, nullptr, 0) != OS_OK) { ++refused; break; }
      ++opened;
    }
  }
  const int clocks = watch_all("clock", CLOCK_WATCH), radios = watch_all("wifi", WIFI_WATCH);
  rest();
  return opened * 10000 + clocks * 100 + radios;
}

static int files;
static uint32_t number;
static void read_forever(void*) {                 // большие куски без передышки
  static uint8_t room[256 * 1024];                // содержимое не нужно, поэтому место у всех потоков одно
  while (alive() && ask(files, FILES_READ, number, nullptr, 0, room, sizeof room) == OS_OK) {}
}
static void read_and_drop(void*) {                // звать и бросать, не дождавшись: ядро такие вызовы уже не считает
  static uint8_t room[256 * 1024];
  while (alive()) if (ask(files, FILES_READ, number, nullptr, 0, room, sizeof room, nullptr, 0, 1) == OS_E_FULL) os_sleep_ms(1);
}
static int read_all(void (*reader)(void*)) {
  static os_thread threads[15];
  files = os_open("files");
  if (const int status = ask(files, FILES_OPEN, FILES_FOR_READ, path, sizeof path - 1, nullptr, 0, &number); status != OS_OK) return status;
  int started = 0;
  while (started < 15 && os_thread_start(&threads[started], reader, nullptr, 4096, 10) >= 0) ++started;
  reader(nullptr);
  for (int i = 0; i < started; ++i) os_join(&threads[i], 5000);
  return started;
}

// Обычная программа: двадцать раз открыть файл, прочитать немного и закрыть, а потом подписаться на события. Код завершения — самый
// долгий раз в микросекундах или ошибка.
static int guest() {
  files = os_open("files");
  uint32_t worst = 0;
  uint8_t some[512];
  for (int i = 0; i < 20; ++i) {
    const uint64_t start = os_clock_us();
    int status = ask(files, FILES_OPEN, FILES_FOR_READ, path, sizeof path - 1, nullptr, 0, &number);
    if (status == OS_OK) status = ask(files, FILES_READ, number, nullptr, 0, some, sizeof some);
    if (status == OS_OK) status = ask(files, FILES_CLOSE, number, nullptr, 0, nullptr, 0);
    if (status != OS_OK) return status;
    if (const uint32_t us = os_clock_us() - start; us > worst) worst = us;
    os_sleep_ms(5);
  }
  const int port = os_port();
  if (const int status = ask(os_open("clock"), CLOCK_WATCH, 0, nullptr, 0, nullptr, 0, nullptr, port); status != OS_OK) return status - 100;
  if (const int status = ask(os_open("wifi"), WIFI_WATCH, 0, nullptr, 0, nullptr, 0, nullptr, port); status != OS_OK) return status - 200;
  return worst;
}

int attack_tables(const char* what) { return !strcmp(what, "hold") ? take_everything() : !strcmp(what, "read") ? read_all(read_forever) : !strcmp(what, "drop") ? read_all(read_and_drop) : guest(); }
