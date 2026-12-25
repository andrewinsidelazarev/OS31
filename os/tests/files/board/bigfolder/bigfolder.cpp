// Замер на плате: сколько стоит работа с большой папкой. Диски — в памяти (tests/modules/ramdisk), поэтому видно время самой службы files.
//
//   tools/build.ps1 -Extra <папка с копиями bigfolder и ramdisk> -Flash -Run 120 -Stop 'BIGFOLDER DONE'
//
// Программа создаёт файл за файлом, а на вехах спрашивает про последний, читает список и удаляет один файл. Не уложилась в 25 секунд на
// диск — останавливается там, куда дошла.
#include <cstdio>
#include <initializer_list>
#include "files.h"
#include "os.h"

static int files;
static int ask(uint32_t code, os_call& c, uint32_t a, uint32_t b, const char* path) {
  c = {};
  c.code = code;
  c.arg[0] = a; c.arg[1] = b;
  c.in = path; c.in_size = path ? strlen(path) : 0;
  c.timeout_ms = 60000;
  return os_do_call(files, &c);
}
static int make(const char* path) {
  os_call c;
  const int status = ask(FILES_OPEN, c, FILES_FOR_WRITE | FILES_CREATE, 0, path);
  return status < 0 ? status : ask(FILES_CLOSE, c, c.ret[0], 0, nullptr);
}
static uint32_t since(uint64_t t) { return static_cast<uint32_t>(os_clock_us() - t); }

static uint32_t list(const char* folder) {       // сколько в папке имён
  static uint8_t page[16384];
  uint32_t at = 0, count = 0;
  do {
    os_call c = {};
    c.code = FILES_LIST;
    c.arg[0] = at;
    c.in = folder; c.in_size = strlen(folder);
    c.out = page; c.out_size = sizeof page;
    c.timeout_ms = 60000;
    if (os_do_call(files, &c) < 0) return 0;
    for (uint32_t k = 0; k < c.out_done; k += reinterpret_cast<const files_entry*>(page + k)->size) ++count;
    at = c.ret[0];
  } while (at);
  return count;
}

int main() {
  files = os_open("files");
  static const uint32_t marks[] = {100, 500, 1000, 2000, 3000};
  for (const char* volume : {"/ram16", "/ram32"}) {
    char folder[40], path[80];
    os_call c;
    for (int i = 0; i < 100 && ask(FILES_CHECK, c, 0, 0, volume) < 0; ++i) os_sleep_ms(50);
    snprintf(folder, sizeof folder, "%s/many", volume);
    int status = ask(FILES_FOLDER, c, 0, 0, folder);
    const uint64_t start = os_clock_us();
    uint32_t made = 0;
    for (const uint32_t mark : marks) {
      const uint32_t before = made;
      const uint64_t t = os_clock_us();
      for (; made < mark && status >= 0 && since(start) < 25000000; ++made) {
        snprintf(path, sizeof path, "%s/file number %u.txt", folder, static_cast<unsigned>(made));
        status = make(path);
      }
      if (made == before) break;
      const uint32_t create = since(t) / (made - before);
      uint32_t took[4];
      uint64_t at = os_clock_us();
      status = ask(FILES_STAT, c, 0, 0, path); took[0] = since(at);
      at = os_clock_us(); ask(FILES_STAT, c, 0, 0, path); took[1] = since(at);
      at = os_clock_us(); const uint32_t seen = list(folder); took[2] = since(at);
      at = os_clock_us(); ask(FILES_REMOVE, c, 0, 0, path); took[3] = since(at);
      status = make(path);
      os_print(OS_LOG_INFO, "%s, %u files: create %u us, stat %u, again %u, list %u (%u names), remove %u, status %d", volume, static_cast<unsigned>(made), static_cast<unsigned>(create),
               static_cast<unsigned>(took[0]), static_cast<unsigned>(took[1]), static_cast<unsigned>(took[2]), static_cast<unsigned>(seen), static_cast<unsigned>(took[3]), status);
    }
  }
  os_print(OS_LOG_INFO, "BIGFOLDER DONE");
  return 0;
}
