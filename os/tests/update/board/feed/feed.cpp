// Проверка обновления из файла: кладёт на диск ОС то, что прислал ПК. ПК соединяется с портом 5003 и шлёт строку «путь размер»,
// за ней байты; размер 0 — удалить файл. Ответ — «ok» или ошибка. Другой конец — tests/update/board.py.
#include <cstdio>
#include <cstdlib>
#include "files.h"
#include "net.h"
#include "os.h"

static int net, files;
static uint8_t data[65536];

static int ask(int service, uint32_t code, uint32_t a, uint32_t b, const void* in, uint32_t in_size, void* out, uint32_t out_size, uint32_t ret[4]) {
  os_call c = {};
  c.code = code;
  c.arg[0] = a; c.arg[1] = b;
  c.in = in; c.in_size = in_size;
  c.out = out; c.out_size = out_size;
  c.timeout_ms = OS_FOREVER;
  const int status = os_do_call(service, &c);
  memcpy(ret, c.ret, sizeof c.ret);
  return status;
}

static int store(uint32_t socket, const char* path, uint32_t size) {
  uint32_t ret[4];
  if (!size) return ask(files, FILES_REMOVE, 0, 0, path, strlen(path), nullptr, 0, ret);
  int status = ask(files, FILES_OPEN, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY, 0, path, strlen(path), nullptr, 0, ret);
  if (status != OS_OK) return status;
  const uint32_t file = ret[0];
  for (uint32_t at = 0; at < size && status == OS_OK; ) {
    uint32_t have = 0;
    const uint32_t part = size - at < sizeof data ? size - at : sizeof data;
    while (have < part && ask(net, NET_RECEIVE, socket, 20000, nullptr, 0, data + have, part - have, ret) == OS_OK && ret[0]) have += ret[0];
    status = have < part ? static_cast<int>(OS_E_TIMEOUT) : ask(files, FILES_WRITE, file, at, data, part, nullptr, 0, ret);
    at += part;
  }
  const int closed = ask(files, FILES_CLOSE, file, 0, nullptr, 0, nullptr, 0, ret);
  return status == OS_OK ? closed : status;
}

int main() {
  uint32_t ret[4];
  net = os_open("net");
  files = os_open("files");
  ask(net, NET_OPEN, NET_TCP, 0, nullptr, 0, nullptr, 0, ret);
  const uint32_t door = ret[0];
  ask(net, NET_BIND, door, 5003, nullptr, 0, nullptr, 0, ret);
  ask(net, NET_LISTEN, door, 1, nullptr, 0, nullptr, 0, ret);
  for (;;) {
    if (ask(net, NET_ACCEPT, door, OS_FOREVER, nullptr, 0, nullptr, 0, ret) != OS_OK) return 1;
    const uint32_t socket = ret[0];
    char line[200];
    size_t size = 0;
    while (size + 1 < sizeof line && ask(net, NET_RECEIVE, socket, 5000, nullptr, 0, line + size, 1, ret) == OS_OK && ret[0] && line[size] != '\n') ++size;
    line[size] = 0;
    char* const space = strchr(line, ' ');
    char text[32] = "bad order\n";
    if (space) {
      *space = 0;
      const int status = store(socket, line, strtoul(space + 1, nullptr, 10));
      if (status == OS_OK) strcpy(text, "ok\n");
      else snprintf(text, sizeof text, "error %d\n", status);
    }
    ask(net, NET_SEND, socket, 5000, text, strlen(text), nullptr, 0, ret);
    ask(net, NET_CLOSE, socket, 0, nullptr, 0, nullptr, 0, ret);
  }
}
