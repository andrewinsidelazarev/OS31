// Одна программа не должна отнять у остальных открытые файлы, подписки на события и сам диск. Враждебные программы (enemy/tables.cpp)
// берут всё, что дают службы files, clock и wifi, и заваливают диск чтениями, а обычной программе в это время нужно то же самое.
#include <initializer_list>
#include "../echo.h"
#include "check.hpp"
#include "files.h"

static int file(int files, uint32_t code, os_call& c, uint32_t a0, const void* in = nullptr, uint32_t in_size = 0) { return call(files, code, c, a0, in, in_size, nullptr, 0, 20000); }

void check_tables(int (*launch)(const char*, const char*), struct os_exit (*finish)(int, uint32_t, bool)) {
  static const char rights[] = "files", path[] = "/ram16/общий.bin";
  static uint8_t part[64 * 1024];
  const int files = os_open("files");
  os_call c;
  file(files, FILES_OPEN, c, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY, path, sizeof path - 1);
  const uint32_t number = c.ret[0];
  int status = OS_OK;
  for (uint32_t i = 0; i < 16 && status == OS_OK; ++i) {
    c = {};
    c.code = FILES_WRITE; c.arg[0] = number; c.arg[1] = i * sizeof part; c.in = part; c.in_size = sizeof part; c.timeout_ms = 20000;
    status = os_do_call(files, &c);
  }
  file(files, FILES_CLOSE, c, number);
  check(status == OS_OK, "файл для всех готов", status);

  struct os_exit e = finish(launch("hold 10", rights), 8000, false);
  check(e.code == 481212, "одной программе — не больше 48 открытых файлов и 12 подписок на события каждой службы", e.code);
  const int quiet = finish(launch("guest", rights), 20000, false).code;

  static const char* const kinds[] = {"hold 6000", "hold 6000", "hold 6000", "read 6000", "read 6000", "drop 6000"};
  int children[6], taken[6];
  for (int i = 0; i < 6; ++i) { children[i] = launch(kinds[i], rights); os_sleep_ms(200); }
  os_sleep_ms(300);
  e = finish(launch("guest", rights), 20000, false);
  check(e.reason == OS_EXIT_NORMAL && e.code > 0 && e.code < 300000, "программы заняли файлы, подписки и диск, а остальным всё это доступно", e.reason ? e.reason * 1000 : e.code);
  const int steps = call(echo_rust, ECHO_DISK, c, 0, nullptr, 0, nullptr, 0, 20000);
  check(steps == 9, "и служба пишет свои файлы", steps);
  for (int i = 0; i < 6; ++i) taken[i] = finish(children[i], 12000, false).code;
  os_print(OS_LOG_INFO, "        открыть, прочитать и закрыть файл: до %d мкс, под нападением — до %d; врагам досталось %d, %d, %d", quiet, e.code, taken[0], taken[1], taken[2]);
  check(taken[3] == 15 && taken[4] == 15 && taken[5] == 15, "читали все", taken[3] * 10000 + taken[4] * 100 + taken[5]);
  e = finish(launch("hold 10", rights), 8000, false);
  check(e.code == 481212, "после них места снова свободны", e.code);
  status = file(files, FILES_REMOVE, c, 0, path, sizeof path - 1);
  check(status == OS_OK, "и файл никем не занят", status);
  os_module_info info;
  for (uint32_t i = 0; os_module(i, &info) == OS_OK; ++i) {
    for (const char* name : {"files", "clock", "wifi"}) if (!strcmp(info.name, name)) check(info.starts == 1, "служба не упала", info.starts);
  }
  os_close(files);
}
