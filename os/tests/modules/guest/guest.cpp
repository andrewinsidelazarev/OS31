// Приложение для проверки. Что делать, говорит первый параметр запуска; ответ — код завершения: сколько раз его запускали,
// а меньше нуля — что именно не вышло.
#include <cstdlib>
#include "files.h"
#include "os.h"

static int files;

static int ask(uint32_t code, uint32_t a0, uint32_t a1, const void* in, uint32_t in_size, void* out, uint32_t out_size, os_call& c) {
  c = {};
  c.code = code;
  c.arg[0] = a0; c.arg[1] = a1;
  c.in = in; c.in_size = in_size;
  c.out = out; c.out_size = out_size;
  c.timeout_ms = 30000;
  return os_do_call(files, &c);
}
static int open(const char* path, uint32_t how, os_call& c) { return ask(FILES_OPEN, how, 0, path, strlen(path), nullptr, 0, c); }

// Прочитать файл в room; ответ — сколько байтов или ошибка
static int read(const char* path, char* room, uint32_t size) {
  os_call c;
  int status = open(path, FILES_FOR_READ, c);
  if (status < 0) return status;
  const uint32_t number = c.ret[0];
  status = ask(FILES_READ, number, 0, nullptr, 0, room, size, c);
  const int got = static_cast<int>(c.out_done);
  ask(FILES_CLOSE, number, 0, nullptr, 0, nullptr, 0, c);
  return status < 0 ? status : got;
}

int main() {
  static char what[64], room[64];
  os_arguments(what, sizeof what - 1);
  os_call c;
  files = os_open("files");
  if (files < 0) return -100;
  if (!strcmp(what, "sleep")) os_sleep_ms(OS_FOREVER);
  if (!strcmp(what, "crash")) *reinterpret_cast<volatile int*>(0x50000000) = 1;
  if (!strncmp(what, "read ", 5)) {                                 // чужой файл: без права — отказ
    const int got = read(what + 5, room, sizeof room);
    return got < 0 ? got : 1000 + got;
  }
  // Своё: читать /app можно, писать туда нельзя, а в /data можно и писать.
  if (read("/app/res/text.txt", room, sizeof room) != 9 || memcmp(room, "Свой\n", 9)) return -101;
  if (open("/app/res/new.txt", FILES_FOR_WRITE | FILES_CREATE, c) >= 0) return -102;
  if (open("/app/../secret.txt", FILES_FOR_READ, c) >= 0) return -103;
  const int got = read("/data/count", room, 1);
  if (got < 0 && got != OS_E_NOT_FOUND) return -104;
  const char count = static_cast<char>(got == 1 ? room[0] + 1 : 1);
  const int status = open("/data/count", FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY, c);
  if (status < 0) return status;
  const uint32_t number = c.ret[0];
  if (ask(FILES_WRITE, number, 0, &count, 1, nullptr, 0, c) < 0 || ask(FILES_CLOSE, number, 0, nullptr, 0, nullptr, 0, c) < 0) return -105;
  if (!strcmp(what, "stay")) os_sleep_ms(OS_FOREVER);
  return count;
}
