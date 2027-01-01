// Приложения с дисков на плате. Диски — в памяти (ramdisk): /ram16 назвался медленным, и приложения с него система копирует на /ram32.
// Запускает эту программу check. Ответ — сколько правил нарушено.
#include <cstdio>
#include <cstdlib>
#include <initializer_list>
#include "files.h"
#include "os.h"
#include "programs.h"

extern "C" const char guest_begin[], guest_end[];

static int files, programs, good, bad;
static void check(bool ok, const char* what, long got = 0) {
  ++(ok ? good : bad);
  if (ok) os_print(OS_LOG_INFO, "ok      приложения: %s", what);
  else os_print(OS_LOG_ERROR, "ОШИБКА  приложения: %s: %ld", what, got);
}

static int ask(int link, uint32_t code, os_call& c, uint32_t a0 = 0, uint32_t a1 = 0, const void* in = nullptr, uint32_t in_size = 0, void* out = nullptr, uint32_t out_size = 0) {
  c = {};
  c.code = code;
  c.arg[0] = a0; c.arg[1] = a1;
  c.in = in; c.in_size = in_size;
  c.out = out; c.out_size = out_size;
  c.timeout_ms = 30000;
  return os_do_call(link, &c);
}
static int on(uint32_t code, const char* path, uint32_t a0 = 0, uint32_t a1 = 0) { os_call c; return ask(files, code, c, a0, a1, path, strlen(path)); }

static bool put(const char* path, const void* data, uint32_t size) {
  os_call c;
  if (ask(files, FILES_OPEN, c, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY, 0, path, strlen(path)) < 0) return false;
  const uint32_t number = c.ret[0];
  bool ok = true;
  for (uint32_t at = 0; ok && at < size; at += 32768) {
    const uint32_t part = size - at < 32768 ? size - at : 32768;
    ok = ask(files, FILES_WRITE, c, number, at, static_cast<const char*>(data) + at, part) >= 0;
  }
  return ask(files, FILES_CLOSE, c, number) >= 0 && ok;
}

// Удалить папку со всем, что внутри
static void wipe(const char* path) {
  static char list[2048];
  char inner[256];
  os_call c;
  for (int turn = 0; turn < 100 && ask(files, FILES_LIST, c, 0, 0, path, strlen(path), list, sizeof list) >= 0 && c.out_done; ++turn) {
    const files_entry& one = *reinterpret_cast<const files_entry*>(list);
    snprintf(inner, sizeof inner, "%s/%s", path, one.name);
    if ((one.type & FILES_KIND) == FILES_IS_FOLDER) wipe(inner);
    else on(FILES_REMOVE, inner);
  }
  on(FILES_REMOVE, path);
}

struct Start { int status; uint32_t number, us; char word[33]; };
static Start start(const char* path, const char* arguments = "") {
  Start s = {};
  char order[300];
  const uint32_t size = snprintf(order, sizeof order, "%s", path) + 1;
  strcpy(order + size, arguments);
  os_call c;
  const uint64_t t = os_clock_us();
  s.status = ask(programs, PROGRAMS_START, c, 0, 0, order, size + strlen(arguments), s.word, sizeof s.word - 1);
  s.us = static_cast<uint32_t>(os_clock_us() - t);
  s.number = c.ret[0];
  return s;
}
static int finish(const Start& s, int reason = OS_EXIT_NORMAL) {     // код завершения; 9999 — кончилась не так, как ждали
  os_call c;
  if (s.status < 0) return s.status;
  const int status = ask(programs, PROGRAMS_WAIT, c, s.number);
  return status < 0 ? status : static_cast<int>(c.ret[0]) != reason ? 9999 : static_cast<int>(c.ret[1]);
}
static int run(const char* path, const char* arguments = "") { return finish(start(path, arguments)); }

static char image[96 * 1024], big[300 * 1024];
static uint32_t size;

// Заменить в описании программы строку about другим текстом той же длины: так появляется программа с нужными правами
static bool write_program(const char* path, const char* text) {
  memcpy(image, guest_begin, size);
  char* about = nullptr;
  for (uint32_t at = 0; !about && at + 6 < size; ++at) if (!memcmp(image + at, "about ", 6)) about = image + at;
  if (!about) return false;
  char* const end = strchr(about, '\n');
  const size_t length = strlen(text);
  if (about + length + 2 > end) return false;
  memcpy(about, text, length);
  about[length] = '\n';
  memset(about + length + 1, '#', end - about - length - 1);         // остаток строки — примечание
  return put(path, image, size);
}

static bool make(const char* bundle) {
  char path[128];
  bool ok = on(FILES_FOLDER, bundle) >= 0;
  snprintf(path, sizeof path, "%s/program.elf", bundle);
  ok &= put(path, guest_begin, size);
  snprintf(path, sizeof path, "%s/res", bundle);
  ok &= on(FILES_FOLDER, path) >= 0;
  strcat(path, "/text.txt");
  return put(path, "Свой\n", 9) && ok;
}

static uint32_t seed = 1;
static uint32_t dice() { seed ^= seed << 13; seed ^= seed >> 17; return seed ^= seed << 5; }

static void check_launch() {
  check(make("/ram32/Guest.app") && put("/ram32/secret.txt", "secret", 6), "приложение положено на диск");
  Start s = start("/ram32/Guest.app");
  const uint32_t first = s.us;
  int code = finish(s);
  check(code == 1, "запущено, прочло своё, записало свои данные, а чужого не увидело", code);
  code = finish(s = start("/ram32/Guest.app"));
  os_print(OS_LOG_INFO, "        запуск с диска: %lu мкс, второй — %lu мкс, программа — %lu байтов", first, s.us, size);
  check(code == 2, "данные приложения дождались второго запуска", code);
  char target[] = "/ram16/play\0/ram32/Guest.app";
  os_call c;
  const int linked = ask(files, FILES_LINK, c, 0, 0, target, sizeof target - 1);
  code = run("/ram16/play");
  check(linked >= 0 && code == 3, "и запускается по ссылке с другого диска", linked < 0 ? linked : code);
  on(FILES_REMOVE, "/ram16/play");
  code = run("/ram32/Guest.app", "read /ram32/secret.txt");
  check(code == OS_E_DENIED, "без права чужой файл не прочесть", code);

  s = start("/ram32/Guest.app", "stay");
  os_sleep_ms(200);
  static programs_running one;
  const int listed = ask(programs, PROGRAMS_LIST, c, 0, 0, nullptr, 0, &one, sizeof one);
  check(listed >= 0 && one.number == s.number && !strcmp(one.name, "guest") && !strcmp(one.app, "/ram32/Guest.app") && one.version == 0x10203, "работающее видно в списке", listed);
  const int stopped = ask(programs, PROGRAMS_STOP, c, s.number);
  check(stopped >= 0 && finish(s, OS_EXIT_KILLED) != 9999 && ask(programs, PROGRAMS_LIST, c, 0, 0, nullptr, 0, &one, sizeof one) == OS_E_NOT_FOUND, "и его можно снять", stopped);
  code = finish(start("/ram32/Guest.app", "crash"), OS_EXIT_FAULT);
  check(code != 9999 && code >= 0, "о падении приложения служба рассказывает", code);
}

static void check_rights() {
  constexpr const char* program = "/ram32/Guest.app/program.elf";
  check(write_program(program, "right files\nright net"), "приложение просит права");
  Start s = start("/ram32/Guest.app", "read /ram32/secret.txt");
  check(s.status == OS_E_DENIED && s.number == PROGRAMS_ASKS, "без согласия оно не запускается", s.status);
  static programs_about about;
  os_call c;
  int status = ask(programs, PROGRAMS_LOOK, c, 0, 0, "/ram32/Guest.app", 16, &about, sizeof about);
  check(status >= 0 && about.answer == PROGRAMS_ASKS && !strcmp(about.rights, "files net") && about.memory == 512, "видно, о чём оно просит", status);
  char order[48];
  memcpy(order, about.mark, 32);
  memcpy(order + 32, "/ram32/Guest.app", 16);
  status = ask(programs, PROGRAMS_ALLOW, c, 0, 0, order, sizeof order);
  int code = run("/ram32/Guest.app", "read /ram32/secret.txt");
  check(status >= 0 && code == 1006, "согласие дано, и чужой файл читается", status < 0 ? status : code);
  write_program(program, "right files\nright net\nright files.write");
  s = start("/ram32/Guest.app");
  check(s.status == OS_E_DENIED && s.number == PROGRAMS_ASKS, "программу подменили — согласие не действует", s.status);
  status = ask(programs, PROGRAMS_FORGET, c, 0, 0, about.mark, 32);
  check(status >= 0, "согласие забыто", status);
  write_program(program, "right files\nright system.write");
  s = start("/ram32/Guest.app");
  check(s.status == OS_E_DENIED && s.number == PROGRAMS_NEVER && !strcmp(s.word, "system.write"), "права, опасные для ОС, не даются никогда", s.status);
  write_program(program, "needs radio.fm 3.1");
  s = start("/ram32/Guest.app");
  check(s.status == OS_E_ABSENT && !strcmp(s.word, "radio.fm 3.1"), "сказано, какого интерфейса в ОС нет", s.status);
  // Номер договора с ядром сборка пишет первой строкой описания: «abi 7», за ней «name …». Поверх — «abi 99999».
  memcpy(image, guest_begin, size);
  for (uint32_t at = 0; at + 12 < size; ++at) if (!memcmp(image + at, "abi ", 4) && !memcmp(image + at + 5, "\nname", 5)) { memcpy(image + at, "abi 99999\n", 10); break; }
  put(program, image, size);
  s = start("/ram32/Guest.app");
  check(s.status == OS_E_NEWER, "приложение для более новой ОС узнано", s.status);
}

// Испорченные файлы: приложение либо не запускается, либо вредит только себе
static void check_broken() {
  constexpr const char* program = "/ram32/Guest.app/program.elf";
  put(program, guest_begin, size / 2);
  int status = start("/ram32/Guest.app").status;
  check(status == OS_E_BAD_MODULE, "обрезанный файл не запускается", status);
  int refused = 0, strange = 0, ended = 0, stopped = 0;
  for (int turn = 0; turn < 60; ++turn) {
    memcpy(image, guest_begin, size);
    // Заголовок ELF и таблицы разделов — там ядру верить нечему; остальное — сами команды
    for (int i = 0, count = 1 + dice() % 4; i < count; ++i) {
      const uint32_t at = turn % 3 == 0 ? dice() % 256 : turn % 3 == 1 ? size - 1 - dice() % 1024 : dice() % size;
      image[at] = static_cast<char>(dice());
    }
    if (!put(program, image, size)) { ++strange; break; }
    const Start s = start("/ram32/Guest.app");
    if (s.status == OS_E_DENIED || s.status == OS_E_BAD_MODULE || s.status == OS_E_NEWER || s.status == OS_E_ABSENT || s.status == OS_E_NO_MEMORY || s.status == OS_E_EXISTS) { ++refused; continue; }
    if (s.status < 0) { ++strange; os_print(OS_LOG_ERROR, "        странный отказ %d", s.status); continue; }
    os_call c = {};
    c.code = PROGRAMS_WAIT;
    c.arg[0] = s.number;
    c.timeout_ms = 100;
    if (os_do_call(programs, &c) >= 0) { ++ended; continue; }
    ++stopped;
    if (ask(programs, PROGRAMS_STOP, c, s.number) < 0) ++strange;
  }
  os_print(OS_LOG_INFO, "        испорченных программ: не принято %d, кончились сами %d, сняты %d", refused, ended, stopped);
  check(!strange && refused >= 3 && ended >= 3, "испорченные программы никому не мешают", strange);
}

// Системный кэш: приложение на медленном диске в 300 КБ
static void check_cache() {
  bool ok = make("/ram16/Big.app");
  for (uint32_t i = 0; i < sizeof big; i += 4) *reinterpret_cast<uint32_t*>(big + i) = i * 0x9E3779B1u;
  ok &= put("/ram16/Big.app/res/big.bin", big, sizeof big);
  // Копию служба сверяет по времени файлов, а часы платы могли ещё не узнать время
  for (const char* path : {"/ram16/Big.app/program.elf", "/ram16/Big.app/res/text.txt", "/ram16/Big.app/res/big.bin"}) ok &= on(FILES_SET, path, FILES_SET_TIME, 1766491200) >= 0;
  check(ok, "большое приложение лежит на медленном диске");
  Start s = start("/ram16/Big.app", "stay");
  os_call c;
  static programs_running one;
  int listed = ask(programs, PROGRAMS_LIST, c, 0, 0, nullptr, 0, &one, sizeof one);
  check(s.status >= 0 && listed >= 0 && !one.cached, "первый запуск — с самого диска", s.status);
  ask(programs, PROGRAMS_STOP, c, s.number);
  const uint64_t t = os_clock_us();
  bool cached = false;
  while (!cached && os_clock_us() - t < 20'000'000) {
    os_sleep_ms(200);
    s = start("/ram16/Big.app", "stay");
    listed = ask(programs, PROGRAMS_LIST, c, 0, 0, nullptr, 0, &one, sizeof one);
    cached = s.status >= 0 && listed >= 0 && one.cached;
    ask(programs, PROGRAMS_STOP, c, s.number);
  }
  os_print(OS_LOG_INFO, "        копия готова через %lu мс, запуск из неё — %lu мкс", static_cast<unsigned long>((os_clock_us() - t) / 1000), s.us);
  check(cached, "система сама сделала копию на быстром диске и запускает оттуда", listed);
  const int before = run("/ram16/Big.app");
  put("/ram16/Big.app/res/text.txt", "Чужой", 10);
  on(FILES_SET, "/ram16/Big.app/res/text.txt", FILES_SET_TIME, 1766491300);
  const int after = run("/ram16/Big.app");
  check(before > 0 && after == -101, "приложение изменилось — прежняя копия не годится", before * 1000 + after);
}

int main() {
  files = os_open("files");
  programs = os_open("programs");
  size = guest_end - guest_begin;
  os_random(&seed, sizeof seed);
  seed |= 1;
  if (files < 0 || programs < 0 || size > sizeof image) return 100;
  int status = OS_E_NOT_FOUND;
  for (int i = 0; i < 100 && (status = on(FILES_CHECK, "/ram32")) < 0; ++i) os_sleep_ms(50);
  check(status >= 0, "диск на месте", status);
  check_launch();
  check_rights();
  check_broken();
  check_cache();
  os_sleep_ms(500);                               // копировщик, может быть, ещё работает
  for (const char* path : {"/ram32/Guest.app", "/ram32/data", "/ram32/SYSTEM31", "/ram16/Big.app", "/ram16/data"}) wipe(path);
  on(FILES_REMOVE, "/ram32/secret.txt");
  os_print(OS_LOG_INFO, "        приложения: верно %d, ошибок %d", good, bad);
  return bad;
}
