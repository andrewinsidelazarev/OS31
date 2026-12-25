// Проверка ядра на самой плате. Каждая строка журнала — одно правило: OK или ОШИБКА.
#include <atomic>
#include <cstdio>
#include <cstdlib>
#include <initializer_list>
#include "../echo.h"
#include "check.hpp"
#include "files.h"
#include "os.h"
#include "settings.h"

extern "C" const char victim_begin[], victim_end[], rusty_begin[], rusty_end[];
static int good, bad;
int echo, echo_rust;

constexpr int RUST_RULES = 42;  // сколько правил в tests/modules/rusty

void check(bool ok, const char* what, long got) {
  ++(ok ? good : bad);
  if (ok) os_print(OS_LOG_INFO, "OK      %s", what);
  else os_print(OS_LOG_ERROR, "ОШИБКА  %s (получено %ld)", what, got);
}

int call(int handle, uint32_t code, os_call& c, uint32_t a0, const void* in, uint32_t in_size, void* out, uint32_t out_size, uint32_t ms, int pass) {
  c = {};
  c.code = code; c.arg[0] = a0; c.in = in; c.in_size = in_size; c.out = out; c.out_size = out_size; c.timeout_ms = ms; c.pass = pass;
  return os_do_call(handle, &c);
}

// ---- Правила памяти: жертва нарушает их по одному ----

static struct os_exit run(const char* begin, const char* end, const char* what, uint32_t ms, bool kill) {
  struct os_exit exit = {};
  const int child = os_spawn(begin, end - begin, what, strlen(what), "spawn files.write");
  if (child < 0) { exit.reason = 99; exit.code = child; return exit; }
  if (kill) { os_sleep_ms(30); os_kill(child); }
  const int waited = os_wait(child, &exit, ms);
  if (waited < 0) { exit.reason = 98; exit.code = waited; }
  os_close(child);
  return exit;
}

static struct os_exit run_victim(const char* what, uint32_t ms = 5000, bool kill = false) { return run(victim_begin, victim_end, what, ms, kill); }

static void check_memory_rules() {
  struct { const char* what; int cause; uint32_t address; const char* rule; } const list[] = {
    {"read kernel", 13, 0x2F010000, "программа не читает внутреннюю память ядра"},
    {"read psram", 13, 0x51000000, "программа не читает чужую PSRAM"},
    {"read flash", 13, 0x40000000, "программа не читает flash"},
    {"write register", 15, 0x20390000, "программа не трогает регистры чипа"},
    {"write constant", 15, 0, "постоянные данные нельзя изменить"},
    {"write code", 15, 0x10000000, "код программы нельзя изменить"},
    {"run data", 12, 0, "данные нельзя исполнить"},
    {"null", 13, 0, "нулевой адрес — ошибка"},
    {"stack", 15, 0, "стек не выходит за свой край"},
    {"privileged", 2, 0, "программа не меняет режим процессора"},
    {"mret", 2, 0, "программа не выходит в режим ядра"},
    {"unknown", 2, 0, "неизвестная команда — ошибка"},
    {"abort", 2, 0, "abort() снимает программу"},
  };
  for (const auto& rule : list) {
    const struct os_exit e = run_victim(rule.what);
    check(e.reason == OS_EXIT_FAULT && e.code == rule.cause && (!rule.address || e.address == rule.address), rule.rule, e.reason * 1000 + e.code);
  }
  struct os_exit e = run_victim("code");
  check(e.reason == OS_EXIT_NORMAL && e.code == 42, "код завершения доходит", e.code);
  e = run_victim("memory");
  check(e.reason == OS_EXIT_NORMAL && e.code > 20 && e.code < 64, "памяти не больше, чем в описании", e.code);
  e = run_victim("denied");
  check(e.code == OS_E_DENIED, "интерфейс не из описания не открыть", e.code);
  e = run_victim("spawn");
  check(e.code == OS_E_DENIED, "без права spawn программу не запустить", e.code);
  e = run_victim("spin", 2000, true);
  check(e.reason == OS_EXIT_KILLED, "зациклившуюся программу можно снять", e.reason);
  e = run_victim("sleep", 2000, true);
  check(e.reason == OS_EXIT_KILLED, "спящую программу можно снять", e.reason);
  e = run_victim("hold", 2000, true);
  check(e.reason == OS_EXIT_KILLED, "программу можно снять посреди вызова службы", e.reason);
}

// ---- Неверные адреса в вызовах ядра ----

static void check_bad_calls() {
  os_call c;
  check(os_system(200, 0, 0, 0, 0, 0) == OS_E_BAD_CALL, "неизвестный вызов ядра");
  check(os_system(OS_SYS_LOG, 3, 0x2F010000, 20, 0, 0) == OS_E_BAD_ADDRESS, "ядро не печатает свою память по просьбе программы");
  check(os_system(OS_SYS_CALL, echo, 0x50000000, 0, 0, 0) == OS_E_BAD_ADDRESS, "описание вызова по чужому адресу");
  char text[16];
  check(call(echo, ECHO_COPY, c, 0, reinterpret_cast<void*>(0x2F010000), 16, text, 16) == OS_E_BAD_ADDRESS, "данные вызова по адресу ядра", 0);
  const int written = call(echo, ECHO_COPY, c, 0, "0123456789abcdef", 16, const_cast<char*>(victim_begin), 16);
  check(written == OS_E_BAD_ADDRESS, "ответ в память только для чтения", written);
  check(os_do_call(63, &c) == OS_E_BAD_HANDLE && os_close(0) == OS_E_BAD_HANDLE && os_close(1000) == OS_E_BAD_HANDLE, "неверная ручка");
  check(os_unmap(reinterpret_cast<void*>(0x10000000), 4096) == OS_E_BAD_VALUE, "код программы не вернуть ядру как память");
  check(os_open("nothing") == OS_E_ABSENT, "интерфейса нет ни у кого");
  check(os_spawn("это не программа", 20, nullptr, 0, nullptr) == OS_E_BAD_MODULE, "не модуль не запускается");
  static char broken[64 * 1024];
  // Модуль с командой amo: собирать программы надо без них, и ядро за этим следит
  bool changed = false;
  if (victim_end - victim_begin <= static_cast<long>(sizeof broken)) {
    memcpy(broken, victim_begin, victim_end - victim_begin);
    for (uint32_t at = 0; !changed && at + 4 <= sizeof broken; at += 2) {
      uint32_t word;
      memcpy(&word, broken + at, 4);
      if (word != 0xFFFFFFFF) continue;  // «неизвестная команда» из жертвы: на её место — amoadd.w
      word = 0x00B5252F;
      memcpy(broken + at, &word, 4);
      changed = true;
    }
  }
  check(changed && os_spawn(broken, victim_end - victim_begin, "code", 4, nullptr) == OS_E_BAD_MODULE, "модуль с командой amoadd не запускается", changed);
  // И с lr.w у самого конца страницы: место для неё жертва держит в 32 байтах от конца (можно) и в 28 (уже нельзя)
  const uint32_t marks[] = {0xEEEE00FF, 0xEEEE01FF};
  for (int nearer = 0; nearer < 2; ++nearer) {
    bool placed = false;
    memcpy(broken, victim_begin, victim_end - victim_begin);
    for (uint32_t at = 0; !placed && at + 4 <= static_cast<uint32_t>(victim_end - victim_begin); at += 2) {
      if (memcmp(broken + at, &marks[nearer], 4)) continue;
      const uint32_t word = 0x100525AF;  // lr.w a1, (a0)
      memcpy(broken + at, &word, 4);
      placed = true;
    }
    if (nearer) check(placed && os_spawn(broken, victim_end - victim_begin, "code", 4, nullptr) == OS_E_BAD_MODULE, "модуль с lr.w у конца страницы не запускается", placed);
    else check(placed && run(broken, broken + (victim_end - victim_begin), "code", 5000, false).code == 42, "а чуть дальше от конца — запускается", placed);
  }
  const uint32_t size = victim_end - victim_begin;
  int refused = 0, tried = 0;
  if (size <= sizeof broken) {
    for (uint32_t at = 24; at < 180; at += 4) {  // испортить по одному числу заголовка и посмотреть, что ядро уцелеет
      memcpy(broken, victim_begin, size);
      *reinterpret_cast<uint32_t*>(broken + at) ^= 0x80004001;
      const int child = os_spawn(broken, size, "code", 4, nullptr);
      ++tried;
      if (child < 0) ++refused;
      else { os_kill(child); os_wait(child, nullptr, 2000); os_close(child); }
    }
  }
  check(tried == 39 && refused > 15, "испорченный файл ядру не вредит", refused);
}

// ---- Обмен ----

static void check_exchange(int echo) {
  os_call c;
  static char out[100000], in[100000];
  for (size_t i = 0; i < sizeof in; ++i) in[i] = i * 7 + (i >> 8);
  int status = call(echo, ECHO_COPY, c, 11, in, sizeof in, out, sizeof out);
  check(status == 7 && c.out_done == sizeof in && c.ret[0] == 11 && !memcmp(in, out, sizeof in), "100 КБ туда и обратно без искажений", status);
  status = call(echo, ECHO_COPY, c, 0, in + 1, 5001, out + 3, 5001);
  check(status == 7 && !memcmp(in + 1, out + 3, 5001), "данные с невыровненных адресов", status);
  status = call(echo, ECHO_COPY, c, 0, in, 3000, out, 100);
  check(status == 7 && c.out_done == 100, "ответ не выходит за буфер клиента", c.out_done);
  memset(out, 0, 32);
  status = call(echo, ECHO_WHO, c, 0, nullptr, 0, out, 32);
  check(!strcmp(out, "check") && c.ret[0] == OS_KIND_PROGRAM, "служба знает, кто её вызвал", c.ret[0]);
  call(echo, ECHO_RIGHT, c);
  check(c.ret[0] == 1 && c.ret[1] == 0, "служба видит права клиента", c.ret[0] * 10 + c.ret[1]);
  status = call(echo, 99, c);
  check(status == OS_E_NO_OPERATION, "неизвестная операция", status);
  uint64_t t = os_clock_us();
  status = call(echo, ECHO_SLOW, c, 300, nullptr, 0, nullptr, 0, 50);
  t = os_clock_us() - t;
  check(status == OS_E_TIMEOUT && t < 80000, "время ожидания соблюдается", t);
  status = call(echo, ECHO_COPY, c, 1, "x", 1, out, 1);
  check(status == 7 && out[0] == 'x', "после чужого опоздания служба отвечает дальше", status);
  // События в свой порт
  const int port = os_port();
  status = call(echo, ECHO_POST, c, 3, nullptr, 0, nullptr, 0, 5000, port);
  os_request r;
  int right_order = 0;
  for (int i = 0; i < 3; ++i) if (os_receive(port, &r, nullptr, 0, 1000) == OS_OK && r.code == 100u + i && r.arg[0] == (uint32_t)i && !r.token) ++right_order;
  check(right_order == 3 && os_receive(port, &r, nullptr, 0, 0) == OS_E_TIMEOUT, "события приходят по порядку", right_order);
  call(echo, ECHO_POST, c, 40);
  check(static_cast<int>(c.ret[0]) == OS_E_FULL, "очередь событий не растёт без конца", c.ret[0]);
  os_close(port);
  call(echo, ECHO_POST, c, 1);
  check(static_cast<int>(c.ret[0]) == OS_E_STOPPED, "закрытый порт отвечает «остановлен»", c.ret[0]);
}

// ---- Падение и перезапуск ----

static void check_crash(int echo) {
  os_call c;
  char out[8] = {};
  int status = call(echo, ECHO_CRASH, c);
  check(status == OS_E_RESTARTED, "служба упала — вызов вернулся с «перезапущена»", status);
  status = call(echo, ECHO_COPY, c, 1, "жив", 6, out, 6);
  check(status == 7 && !memcmp(out, "жив", 6), "следующий вызов выполнила уже новая служба", status);
  const int port = os_port();
  call(echo, ECHO_POST, c, 1, nullptr, 0, nullptr, 0, 5000, port);
  call(echo, ECHO_CRASH, c);
  os_request r;
  const bool event = os_receive(port, &r, nullptr, 0, 1000) == OS_OK, gone = os_receive(port, &r, nullptr, 0, 1000) == OS_OK && r.code == OS_CODE_DISCONNECT;
  check(event && gone, "подписчик узнаёт, что служба о нём забыла", r.code);
  os_close(port);
  call(echo, ECHO_COPY, c, 1, "жив", 6, out, 6);
  const uint64_t t = os_clock_us();
  call(echo, ECHO_CRASH, c);
  call(echo, ECHO_COPY, c, 1, "жив", 6, out, 6);
  os_print(OS_LOG_INFO, "        падение, перезапуск и ответ: %lu мс", static_cast<unsigned long>((os_clock_us() - t) / 1000));
}
static void check_restart() {
  os_call c;
  int status;
  const int fragile = os_open("fragile");
  status = fragile < 0 ? fragile : call(fragile, 1, c, 0, nullptr, 0, nullptr, 0, 10000);
  check(status == OS_E_STOPPED, "служба, падающая всегда, останавливается", status);
  const struct { const char* name; const char* rule; } list[] = {
    {"orphan", "модуль без нужного интерфейса не запускается"}, {"old", "модуль, которому нужна новая версия, не запускается"},
    {"ring1", "модули, ждущие друг друга, не запускаются"}};
  for (const auto& item : list) {
    const int handle = os_open(item.name);
    status = handle < 0 ? handle : call(handle, 1, c, 0, nullptr, 0, nullptr, 0, 3000);
    check(status == OS_E_STOPPED, item.rule, status);
  }
}

// ---- Потоки, FPU, замки ----

static volatile int fpu_errors;
static void count_fpu(void* argument) {
  const float start = 1.0f + reinterpret_cast<long>(argument);
  const uint64_t end = os_clock_us() + 400000;
  while (os_clock_us() < end) {
    float value = start;
    for (int i = 0; i < 20000; ++i) value = value * 1.5f / 1.5f + start - start;
    if (value < start * 0.999f || value > start * 1.001f) fpu_errors = fpu_errors + 1;
  }
}
static os_mutex lock;
static long shared;
static void add(void*) { for (int i = 0; i < 20000; ++i) { os_lock(&lock); ++shared; os_unlock(&lock); } }
// Атомарные операции двух ядер процессора: все размеры, все действия
static volatile uint32_t by_add, by_pair, by_swap, swap_lock;
static void add_atomic(void*) { for (int i = 0; i < 300000; ++i) __atomic_fetch_add(&by_add, 1, __ATOMIC_SEQ_CST); }
static void add_pair(void*) {
  for (int i = 0; i < 300000; ++i) {
    uint32_t old = by_pair;
    while (!__atomic_compare_exchange_n(&by_pair, &old, old + 1, false, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) {}
  }
}
static void add_swap(void*) {
  for (int i = 0; i < 100000; ++i) {
    while (__atomic_exchange_n(&swap_lock, 1, __ATOMIC_ACQUIRE)) {}
    by_swap = by_swap + 1;
    __atomic_store_n(&swap_lock, 0, __ATOMIC_RELEASE);
  }
}
static struct { std::atomic<uint8_t> a; std::atomic<uint8_t> b; std::atomic<uint16_t> half; std::atomic<uint32_t> bits; std::atomic<uint64_t> wide; } mixed;
static volatile int bit_errors;
static void mix(void* argument) {
  const uint32_t mine = 1u << reinterpret_cast<long>(argument);
  for (int i = 0; i < 50000; ++i) {
    mixed.a.fetch_add(1); mixed.b.fetch_sub(1); mixed.half.fetch_add(3); mixed.wide.fetch_add(0x100000001ull);
    if (mixed.bits.fetch_or(mine) & mine) bit_errors = bit_errors + 1;
    if (!(mixed.bits.fetch_and(~mine) & mine)) bit_errors = bit_errors + 1;
  }
}
static thread_local int own;
static volatile int own_errors;
static void use_own(void* argument) {
  own = reinterpret_cast<long>(argument);
  for (int i = 0; i < 20; ++i) { os_sleep_ms(1); if (own != reinterpret_cast<long>(argument)) own_errors = own_errors + 1; }
}
static void many(void (*function)(void*), int count) {
  os_thread threads[8];
  for (long i = 0; i < count; ++i) if (os_thread_start(&threads[i], function, reinterpret_cast<void*>(i), 8192, 5) < 0) { check(false, "поток не создан", i); threads[i].alive = 0; }
  for (int i = 0; i < count; ++i) os_join(&threads[i], OS_FOREVER);
}

static void check_threads() {
  many(count_fpu, 6);
  check(!fpu_errors, "шесть потоков считают на FPU и не портят числа друг другу", fpu_errors);
  many(add_atomic, 6);
  check(by_add == 1800000, "атомарное сложение из шести потоков", by_add);
  many(add_pair, 6);
  check(by_pair == 1800000, "сравнение с обменом из шести потоков", by_pair);
  many(add_swap, 2);
  check(by_swap == 200000, "атомарный обмен как замок", by_swap);
  many(mix, 6);
  check(mixed.a == uint8_t(300000) && mixed.b == uint8_t(-300000) && mixed.half == uint16_t(900000), "атомарные байты и полуслова рядом", mixed.half);
  check(mixed.wide == 300000 * 0x100000001ull, "атомарные 64 бита", static_cast<uint32_t>(mixed.wide));
  check(!bit_errors && !mixed.bits, "атомарные and и or", bit_errors);
  many(add, 4);
  check(shared == 80000, "замок между потоками", shared);
  many(use_own, 8);
  check(!own_errors, "у каждого потока свои thread_local", own_errors);
}

// ---- Сроки ----
//
// Ядро считает время тиками по 1 мс, а просят заснуть когда угодно — и в начале тика, и в самом его конце.
// Поэтому пробуем с разным сдвигом внутри тика: короче просимого сон не должен быть никогда.

static void check_deadlines() {
  int shorter = 0, longer = 0;
  uint32_t word = 0;
  for (int shift = 0; shift < 50; ++shift) {
    for (const uint64_t end = os_clock_us() + shift * 20; os_clock_us() < end; ) {}
    uint64_t t = os_clock_us();
    if (shift & 1) os_sleep_ms(2);
    else os_wait_word(&word, 0, 2);
    t = os_clock_us() - t;
    shorter += t < 2000;
    longer += t > 4000;
  }
  check(!shorter, "сон и ожидание не короче просимого", shorter);
  check(longer < 5, "сон и ожидание не намного длиннее", longer);  // изредка чип занят другим — это не ошибка
}

// ---- memcpy, memmove, memset, memcmp ----
//
// Все сочетания адресов и коротких размеров сверяются с самым простым способом — по одному байту. Кусок лежит у
// самого края отданной памяти: за ним страниц нет, и лишний прочитанный байт кончился бы сбоем.

static uint8_t *edge, *spare;  // конец двух кусков памяти
static uint32_t noise = 1;
static uint8_t random_byte() { noise = noise * 1103515245 + 12345; return noise >> 16; }
static bool same(const volatile uint8_t* a, const volatile uint8_t* b, size_t size) {
  while (size--) if (*a++ != *b++) return false;
  return true;
}

static int wrong_copies(size_t area, size_t size, size_t to, size_t from) {  // копия внутри одного куска, в том числе с перекрытием
  static uint8_t before[4096];
  uint8_t* const start = edge - area;
  for (size_t i = 0; i < area; ++i) before[i] = start[i] = random_byte();
  const bool apart = to + size <= from || from + size <= to;
  void* const result = apart ? memcpy(start + to, start + from, size) : memmove(start + to, start + from, size);
  int wrong = result != start + to;
  for (size_t i = 0; i < area; ++i) wrong += start[i] != (i - to < size ? before[i - to + from] : before[i]);
  return wrong;
}

static void check_memory_functions() {
  const size_t whole = 4 * 4096;
  edge = static_cast<uint8_t*>(os_map(whole)) + whole;
  spare = static_cast<uint8_t*>(os_map(whole)) + whole;
  int wrong = 0, tried = 0;
  for (size_t size = 0; size <= 75; ++size)
    for (size_t to = 0; to < 4; ++to)
      for (size_t from = 0; from < 4; ++from, tried += 2) {
        wrong += wrong_copies(160, size, to, 160 - size - from);  // источник у края
        wrong += wrong_copies(160, size, 160 - size - to, from);  // приёмник у края
      }
  check(!wrong, "memcpy: все размеры до 75 и все выравнивания", wrong);
  wrong = 0;
  for (size_t size = 0; size <= 75; ++size)
    for (size_t to = 0; to < 44; ++to, ++tried) wrong += wrong_copies(120, size, to, 20);  // приёмник до, внутри и после источника
  for (int i = 0; i < 400; ++i, ++tried) {
    const size_t size = random_byte() * 8 + random_byte() % 8, room = 4096 - size;
    wrong += wrong_copies(4096, size, (random_byte() << 8 | random_byte()) % room, (random_byte() << 8 | random_byte()) % room);
  }
  check(!wrong, "memmove: любое перекрытие и длинные куски", wrong);
  wrong = 0;
  for (size_t size = 0; size <= 75; ++size)
    for (size_t gap = 0; gap < 8; ++gap, ++tried) {
      uint8_t* const area = edge - 96;
      for (int i = 0; i < 96; ++i) area[i] = 0x55;
      wrong += memset(edge - gap - size, 0x1AB, size) != edge - gap - size;  // из числа берётся только младший байт
      for (size_t i = 0; i < 96; ++i) wrong += area[i] != (i >= 96 - gap - size && i < 96 - gap ? 0xAB : 0x55);
    }
  check(!wrong, "memset: все размеры до 75 и все выравнивания", wrong);
  wrong = 0;
  for (size_t size = 0; size <= 40; ++size)
    for (size_t gap = 0; gap < 4; ++gap) {
      uint8_t *const a = edge - size, *const b = spare - size - gap;
      for (size_t i = 0; i < size; ++i) a[i] = b[i] = random_byte();
      wrong += memcmp(a, b, size) != 0;
      for (size_t i = 0; i < size; ++i, tried += 2) {  // отличие в байте i; байты после него ничего не решают
        const uint8_t kept = b[i], next = i + 1 < size ? b[i + 1] : 0;
        b[i] = kept ^ 0x80;
        if (i + 1 < size) b[i + 1] = ~next;
        const int found = memcmp(a, b, size), back = memcmp(b, a, size);
        wrong += (kept & 0x80 ? found <= 0 || back >= 0 : found >= 0 || back <= 0);
        b[i] = kept;
        if (i + 1 < size) b[i + 1] = next;
      }
    }
  check(!wrong && same(edge - 40, spare - 43, 40), "memcmp: отличие в любом байте, знак верный", wrong);
  os_print(OS_LOG_INFO, "        проверено сочетаний: %d", tried);
  os_unmap(edge - whole, whole);
  os_unmap(spare - whole, whole);
}

// ---- Утечки ----

static void check_leaks() {
  os_memory_info before, after;
  run_victim("code");
  os_sleep_ms(50);
  os_memory(&before);
  for (int i = 0; i < 60; ++i) run_victim(i % 3 == 0 ? "null" : i % 3 == 1 ? "code" : "hold", 2000, i % 3 == 2);
  for (int i = 0; i < 200; ++i) os_unmap(os_map(65536), 65536);
  os_sleep_ms(50);
  os_memory(&after);
  // Службы в это время тоже берут и отдают по нескольку страниц (sdk/heap.c). Терял бы запуск хоть одну, набралось бы шестьдесят.
  const long pages = static_cast<long>(before.pages_free) - after.pages_free;
  check(pages < 30 && pages > -30, "60 запусков не теряют страниц", pages);
  const long kernel = static_cast<long>(before.kernel_free + before.kernel_internal_free) - (after.kernel_free + after.kernel_internal_free);
  check(kernel < 512, "60 запусков не теряют памяти ядра", kernel);
}

static int set(int settings, const char* key, const char* value, uint32_t flags = 0) {
  char pair[256];
  const int size = snprintf(pair, sizeof pair, "%s", key) + 1;
  strcpy(pair + size, value);
  os_call c;
  return call(settings, SETTINGS_SET, c, flags, pair, size + strlen(value));
}

// ---- Нагрузка: шесть программ сразу вызывают одну службу, их снимают на полуслове, служба падает ----

static void check_load(int settings) {
  os_memory_info before, after;
  os_sleep_ms(50);
  os_memory(&before);
  int children[6], killed = 0, calls = 0, wrong = 0;
  // Чётные программы вызывают службу на C++, нечётные — на Rust
  const auto launch = [](int number) { return number % 2 ? os_spawn(victim_begin, victim_end - victim_begin, "hammer rust", 11, nullptr) : os_spawn(victim_begin, victim_end - victim_begin, "hammer", 6, nullptr); };
  for (int i = 0; i < 6; ++i) children[i] = launch(i);
  const uint64_t begin = os_clock_us();
  for (int step = 0; step < 60; ++step) {
    os_sleep_ms(33);
    int& child = children[step % 6];
    if (step < 48) {  // последние шесть доработают до конца
      os_kill(child);
      struct os_exit e;
      if (os_wait(child, &e, 3000) != OS_OK || (e.reason != OS_EXIT_KILLED && e.reason != OS_EXIT_NORMAL)) ++wrong;
      os_close(child);
      child = launch(step % 6);
      if (child < 0) ++wrong;
      ++killed;
    }
    if (step == 20 || step == 40) { os_call c; call(step == 20 ? echo : echo_rust, ECHO_CRASH, c); }
    char value[16];
    snprintf(value, sizeof value, "%d", step);
    if (set(settings, "check.load", value) != OS_OK) ++wrong;
  }
  for (int child : children) {
    struct os_exit e;
    if (os_wait(child, &e, 10000) != OS_OK || e.reason != OS_EXIT_NORMAL || e.code <= 0) { ++wrong; os_print(OS_LOG_ERROR, "программа кончилась иначе: %lu, %ld", e.reason, e.code); }
    else calls += e.code;
    os_close(child);
  }
  os_print(OS_LOG_INFO, "        нагрузка %lu мс: снято программ %d, у доработавших вызовов %d", static_cast<unsigned long>((os_clock_us() - begin) / 1000), killed, calls);
  check(!wrong, "под нагрузкой все ответы верны и всё снимается", wrong);
  os_sleep_ms(100);
  os_memory(&after);
  // Служба echo перезапускалась и могла взять памяти чуть больше прежнего
  check(before.pages_free - after.pages_free + 20u <= 40, "нагрузка не теряет страниц", static_cast<long>(before.pages_free) - after.pages_free);
  const long kernel = static_cast<long>(before.kernel_free + before.kernel_internal_free) - (after.kernel_free + after.kernel_internal_free);
  check(kernel < 1024, "нагрузка не теряет памяти ядра", kernel);
}

// ---- Файлы и настройки ----

static int file(int files, uint32_t code, os_call& c, uint32_t a0, uint32_t a1 = 0, const char* path = nullptr, void* out = nullptr, uint32_t out_size = 0, uint32_t in_size = 0) {
  c = {};
  c.code = code; c.arg[0] = a0; c.arg[1] = a1; c.in = path; c.in_size = in_size ? in_size : path ? strlen(path) : 0; c.out = out; c.out_size = out_size; c.timeout_ms = 20000;
  return os_do_call(files, &c);
}

static void check_files(int files) {
  os_call c;
  files_volume volume = {};
  int status = file(files, FILES_VOLUME, c, 0, 0, nullptr, &volume, sizeof volume);
  check(status == OS_OK && !strcmp(volume.name, "sys") && volume.system == FILES_LITTLEFS && volume.kbytes == 0xFF0000 / 1024, "диск /sys есть", volume.kbytes);
  status = file(files, FILES_SPACE, c, 0, 0, "/sys");
  check(status == OS_OK && c.ret[0] == volume.kbytes && c.ret[1] && c.ret[1] < c.ret[0], "место на /sys известно", status);
  os_print(OS_LOG_INFO, "        /sys: %lu КБ, свободно %lu КБ", c.ret[0], c.ret[1]);
  status = file(files, FILES_OPEN, c, FILES_FOR_WRITE | FILES_CREATE, 0, "/sys/check.txt");
  check(status == OS_E_DENIED, "программа не пишет на диск ОС", status);
  status = file(files, FILES_REMOVE, c, 0, 0, "/sys/settings.txt");
  check(status == OS_E_DENIED, "программа не удаляет файлы ОС", status);
  status = file(files, FILES_OPEN, c, FILES_FOR_READ, 0, "/sys/нет такого");
  check(status == OS_E_NOT_FOUND, "нет файла — «не найдено»", status);
  status = file(files, FILES_STAT, c, 0, 0, "/etc");
  check(status == OS_E_NOT_FOUND, "нет диска — «не найдено»", status);
}

// ---- FAT16 и FAT32 на дисках в памяти (модуль ramdisk) ----

static uint32_t passed_ms(uint64_t since) { return static_cast<uint32_t>((os_clock_us() - since) / 1000) + 1; }

// Диск для одного потока: свой файл на каждом томе, в нём куски в случайных местах, а рядом — копия в памяти.
struct Writer { int files; uint32_t number; volatile int wrong; };
static void write_randomly(void* argument) {
  Writer& w = *static_cast<Writer*>(argument);
  constexpr uint32_t limit = 200000;
  char path[2][48];
  uint32_t numbers[2] = {}, size = 0, seed = w.number * 7919 + 1;
  uint8_t* const copy = static_cast<uint8_t*>(calloc(1, limit));
  uint8_t* const part = static_cast<uint8_t*>(malloc(20000));
  os_call c;
  for (int v = 0; v < 2; ++v) {
    snprintf(path[v], sizeof path[v], "/ram%d/Поток %lu.bin", v ? 32 : 16, w.number);
    if (file(w.files, FILES_OPEN, c, FILES_FOR_READ | FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY, 0, path[v]) < 0) ++w.wrong;
    numbers[v] = c.ret[0];
  }
  for (int step = 0; step < 150 && copy && part; ++step) {
    const auto next = [&] { return seed = seed * 1103515245 + 12345, seed >> 8; };
    const uint32_t at = next() % limit, count = 1 + next() % (limit - at < 20000 ? limit - at : 20000);
    const bool write = next() % 3;
    if (write) {
      for (uint32_t i = 0; i < count; ++i) copy[at + i] = static_cast<uint8_t>(seed + i * 31);
      if (at + count > size) size = at + count;
    }
    for (int v = 0; v < 2; ++v) {
      if (write) {
        if (file(w.files, FILES_WRITE, c, numbers[v], at, reinterpret_cast<const char*>(copy + at), nullptr, 0, count) < 0 || c.ret[0] != count) ++w.wrong;
        continue;
      }
      const uint32_t wanted = at >= size ? 0 : size - at < count ? size - at : count;
      if (file(w.files, FILES_READ, c, numbers[v], at, nullptr, part, count) < 0 || c.out_done != wanted || memcmp(part, copy + at, wanted)) ++w.wrong;
    }
  }
  for (int v = 0; v < 2; ++v) {
    if (file(w.files, FILES_CLOSE, c, numbers[v]) < 0) ++w.wrong;
    if (file(w.files, FILES_STAT, c, 0, 0, path[v]) < 0 || c.ret[1] != size) ++w.wrong;
    if (file(w.files, FILES_REMOVE, c, 0, 0, path[v]) < 0) ++w.wrong;
  }
  if (!copy || !part) ++w.wrong;
  free(copy); free(part);
}

// Папка на 400 файлов: служба держит её в своём кэше, и он не должен отстать от диска ни при записи, ни при удалении.
static void check_folder(int files) {
  os_call c;
  char path[64];
  const char* const folder = "/ram32/Много файлов";
  constexpr unsigned count = 400;
  int status = file(files, FILES_FOLDER, c, 0, 0, folder);
  const uint64_t t = os_clock_us();
  for (unsigned i = 0; i < count && status == OS_OK; ++i) {
    snprintf(path, sizeof path, "%s/файл номер %u.txt", folder, i);
    status = file(files, FILES_OPEN, c, FILES_FOR_WRITE | FILES_NEW, 0, path);
    if (status == OS_OK) status = file(files, FILES_CLOSE, c, c.ret[0]);
  }
  const uint32_t made = static_cast<uint32_t>(os_clock_us() - t) / count;
  check(status == OS_OK, "400 файлов в одной папке созданы", status);
  const uint64_t s = os_clock_us();
  status = file(files, FILES_STAT, c, 0, 0, path);
  os_print(OS_LOG_INFO, "        папка на 400 файлов: создать — %lu мкс, найти последний — %lu мкс", made, static_cast<unsigned long>(os_clock_us() - s));
  unsigned wrong = status != OS_OK;
  for (unsigned i = 0; i < count; ++i) {
    snprintf(path, sizeof path, "%s/файл номер %u.txt", folder, i * 7 % count);
    wrong += file(files, FILES_REMOVE, c, 0, 0, path) != OS_OK;
    wrong += file(files, FILES_STAT, c, 0, 0, path) != OS_E_NOT_FOUND;
  }
  check(!wrong, "…найдены и удалены по одному", wrong);
  status = file(files, FILES_REMOVE, c, 0, 0, folder);
  check(status == OS_OK, "папка после них пуста", status);
}

static void check_disks(int files) {
  os_call c;
  constexpr uint32_t part = 65536, parts = 32;
  uint32_t* const data = static_cast<uint32_t*>(malloc(part)), * const back = static_cast<uint32_t*>(malloc(part));
  uint32_t space[2] = {};
  for (int v = 0; v < 2; ++v) {
    const char* const root = v ? "/ram32" : "/ram16", * const kind = v ? "FAT32" : "FAT16";
    char path[64], other[128];
    int status = OS_E_NOT_FOUND;
    for (int i = 0; i < 100 && status == OS_E_NOT_FOUND; ++i) { status = file(files, FILES_CHECK, c, 0, 0, root); if (status < 0) os_sleep_ms(50); }
    check(status == OS_OK, v ? "том FAT32 подключён" : "том FAT16 подключён", status);
    file(files, FILES_SPACE, c, 0, 0, root);
    space[v] = c.ret[1];
    // Том пуст: 8143 кластера по 1 КБ и 16099 по 512 байт. Готового числа на нём нет, у FAT32 счёт занимает две порции.
    check(space[v] == (v ? 8049u : 8143u), v ? "FAT32: свободное место сосчитано" : "FAT16: свободное место сосчитано", static_cast<long>(space[v]));

    snprintf(path, sizeof path, "%s/Большой файл.bin", root);
    status = file(files, FILES_OPEN, c, FILES_FOR_READ | FILES_FOR_WRITE | FILES_NEW, 0, path);
    const uint32_t number = c.ret[0];
    int wrong = status < 0;
    uint64_t t = os_clock_us();
    for (uint32_t p = 0; p < parts; ++p) {
      for (uint32_t i = 0; i < part / 4; ++i) data[i] = p * 0x9E3779B1u + i;
      if (file(files, FILES_WRITE, c, number, p * part, reinterpret_cast<const char*>(data), nullptr, 0, part) < 0) ++wrong;
    }
    if (file(files, FILES_SYNC, c, number) < 0) ++wrong;
    const uint32_t written = passed_ms(t);
    t = os_clock_us();
    for (uint32_t p = 0; p < parts; ++p) if (file(files, FILES_READ, c, number, p * part, nullptr, back, part) < 0) ++wrong;
    const uint32_t read = passed_ms(t);
    for (uint32_t p = 0; p < parts; ++p) {
      if (file(files, FILES_READ, c, number, p * part, nullptr, back, part) < 0 || c.out_done != part) ++wrong;
      for (uint32_t i = 0; i < part / 4; ++i) if (back[i] != p * 0x9E3779B1u + i) { ++wrong; break; }
    }
    check(!wrong, "2 МБ записаны и прочитаны без ошибок", wrong);
    t = os_clock_us();
    for (uint32_t i = 0; i < 500; ++i) file(files, FILES_READ, c, number, i * 7919 % (part * parts), nullptr, back, 512);
    const uint32_t small = static_cast<uint32_t>((os_clock_us() - t) / 500);
    file(files, FILES_CLOSE, c, number);
    t = os_clock_us();
    for (int i = 0; i < 100; ++i) { file(files, FILES_OPEN, c, FILES_FOR_READ, 0, path); file(files, FILES_CLOSE, c, c.ret[0]); }
    os_print(OS_LOG_INFO, "        %s: запись %lu КБ/с, чтение %lu КБ/с, 512 байтов — %lu мкс, открыть и закрыть — %lu мкс", kind,
             part * parts / 1024 * 1000 / written, part * parts / 1024 * 1000 / read, small, static_cast<unsigned long>((os_clock_us() - t) / 100));

    // Много мелких файлов: создать, перечислить, переименовать, удалить
    snprintf(path, sizeof path, "%s/папка", root);
    wrong = file(files, FILES_FOLDER, c, 0, 0, path) < 0;
    t = os_clock_us();
    for (int i = 0; i < 60; ++i) {
      snprintf(path, sizeof path, "%s/папка/Длинное имя %d.txt", root, i);
      if (file(files, FILES_OPEN, c, FILES_FOR_WRITE | FILES_NEW, 0, path) < 0) { ++wrong; continue; }
      const uint32_t small_file = c.ret[0];
      if (file(files, FILES_WRITE, c, small_file, 0, path, nullptr, 0, strlen(path)) < 0) ++wrong;
      if (file(files, FILES_CLOSE, c, small_file) < 0) ++wrong;
    }
    os_print(OS_LOG_INFO, "        %s: создать и записать маленький файл — %lu мкс", kind, static_cast<unsigned long>((os_clock_us() - t) / 60));
    snprintf(path, sizeof path, "%s/папка", root);
    int found = 0;
    uint32_t from = 0;
    do {
      if (file(files, FILES_LIST, c, from, 0, path, back, part) < 0) { ++wrong; break; }
      from = c.ret[0];
      for (uint32_t at = 0; at < c.out_done; ++found) {
        const files_entry& e = *reinterpret_cast<files_entry*>(reinterpret_cast<char*>(back) + at);
        if ((e.type & FILES_KIND) != FILES_IS_FILE || strncmp(e.name, "Длинное имя ", 22) || e.bytes[0] < 30) ++wrong;
        at += e.size;
      }
    } while (from);
    for (int i = 0; i < 60; ++i) {
      const int size = snprintf(other, sizeof other, "%s/папка/Длинное имя %d.txt", root, i) + 1;
      const int more = snprintf(other + size, sizeof other - size, "%s/%d.txt", root, i);
      if (file(files, FILES_RENAME, c, 0, 0, other, nullptr, 0, size + more) < 0) ++wrong;
      if (file(files, FILES_REMOVE, c, 0, 0, other + size) < 0) ++wrong;
    }
    if (file(files, FILES_REMOVE, c, 0, 0, path) < 0) ++wrong;
    check(!wrong && found == 60, "60 файлов созданы, перечислены, переименованы и удалены", wrong ? wrong : found);
    snprintf(path, sizeof path, "%s/Большой файл.bin", root);
    file(files, FILES_REMOVE, c, 0, 0, path);
  }
  static os_thread threads[4];
  check_folder(files);
  static Writer writers[4];
  const uint64_t t = os_clock_us();
  for (uint32_t i = 0; i < 4; ++i) {
    writers[i] = {files, i, 0};
    if (os_thread_start(&threads[i], write_randomly, &writers[i], 8192, 5) < 0) { ++writers[i].wrong; threads[i].alive = 0; }
  }
  int wrong = 0;
  for (uint32_t i = 0; i < 4; ++i) { os_join(&threads[i], OS_FOREVER); wrong += writers[i].wrong; }
  check(!wrong, "четыре потока пишут и читают на двух томах сразу", wrong);
  os_print(OS_LOG_INFO, "        четыре потока: %lu мс", static_cast<unsigned long>(passed_ms(t)));
  for (int v = 0; v < 2; ++v) {
    file(files, FILES_SPACE, c, 0, 0, v ? "/ram32" : "/ram16");
    check(c.ret[1] == space[v], "место на томе вернулось всё", static_cast<long>(c.ret[1]) - static_cast<long>(space[v]));
  }
  free(data); free(back);
}

static int get(int settings, const char* key, char* value) {
  os_call c;
  memset(value, 0, 256);
  return call(settings, SETTINGS_GET, c, 0, key, strlen(key), value, 255);
}

// Пока одна программа пишет на диск, другие не должны замирать: иначе заикался бы звук.
static volatile bool writing;
static uint32_t longest_pause;
static void watch_pauses(void*) {
  uint64_t last = os_clock_us();
  while (writing) {
    const uint64_t now = os_clock_us();
    if (now - last > longest_pause) longest_pause = now - last;
    last = now;
  }
}
static void check_pauses(int settings) {
  char value[200];
  os_thread watcher;
  writing = true;
  os_thread_start(&watcher, watch_pauses, nullptr, 8192, 8);
  const uint64_t t = os_clock_us();
  for (int i = 0; i < 40; ++i) {
    memset(value, 'a' + i % 26, sizeof value - 1);
    value[sizeof value - 1] = 0;
    if (set(settings, "check.long", value) != OS_OK) check(false, "запись не удалась", i);
  }
  const uint32_t took = os_clock_us() - t;
  writing = false;
  os_join(&watcher, OS_FOREVER);
  os_print(OS_LOG_INFO, "        40 записей настройки: %lu мс, самая долгая пауза соседа: %lu мкс", took / 1000ul, (unsigned long)longest_pause);
  check(longest_pause < 1000, "запись на диск не останавливает другие потоки", longest_pause);
}

static void check_settings(int settings, int files) {
  char value[256];
  int status = get(settings, "check.starts", value);
  const int starts = status == OS_OK ? atoi(value) : 0;
  os_print(OS_LOG_INFO, "        проверка запускалась раньше: %d раз", starts);
  char next[16];
  snprintf(next, sizeof next, "%d", starts + 1);
  uint64_t t = os_clock_us();
  status = set(settings, "check.starts", next);
  t = os_clock_us() - t;
  check(status == OS_OK && get(settings, "check.starts", value) == OS_OK && !strcmp(value, next), "настройка записана и прочитана", status);
  os_print(OS_LOG_INFO, "        запись настройки: %lu мс", static_cast<unsigned long>(t / 1000));
  status = set(settings, "check.text", "две\nстроки \\ и = знаки");
  check(status == OS_OK && get(settings, "check.text", value) == OS_OK && !strcmp(value, "две\nстроки \\ и = знаки"), "любой текст в значении", status);
  status = set(settings, "network.wifi.name", "чужое");
  check(status == OS_E_DENIED, "чужую настройку не изменить", status);
  status = set(settings, "Check Bad", "1");
  check(status == OS_E_BAD_VALUE, "неверный ключ не принимается", status);
  status = set(settings, "check.password", "тайна", SETTINGS_SECRET);
  check(status == OS_OK && get(settings, "check.password", value) == OS_OK && !strcmp(value, "тайна"), "свою тайную настройку хозяин читает", status);
  os_call c;
  const int port = os_port();
  status = call(settings, SETTINGS_WATCH, c, 0, "check.", 6, nullptr, 0, 5000, port);
  set(settings, "check.watched", next);
  os_request r;
  const int told = os_receive(port, &r, nullptr, 0, 1000);
  check(status == OS_OK && told == OS_OK && r.code == SETTINGS_CHANGED, "о перемене настройки приходит событие", told);
  // В файле настроек лежат пароли: видеть его можно, читать — нет
  status = file(files, FILES_STAT, c, 0, 0, "/sys/settings.txt");
  check(status == OS_OK && c.ret[1], "настройки лежат в /sys/settings.txt", status);
  status = file(files, FILES_OPEN, c, FILES_FOR_READ, 0, "/sys/settings.txt");
  check(status == OS_E_DENIED, "файл настроек программе не прочитать", status);
}

// ---- Программа и служба на Rust ----

static void check_rust() {
  const auto run_rusty = [](const char* what) { return run(rusty_begin, rusty_end, what, 20000, false); };
  struct os_exit e = run_rusty("tests");  // свои правила программа проверяет сама; код завершения: ошибки * 1000 + верные
  check(e.reason == OS_EXIT_NORMAL && e.code % 1000 == RUST_RULES, "программа на Rust проверила все свои правила", e.reason * 100000 + e.code);
  if (e.reason == OS_EXIT_NORMAL) { good += e.code % 1000; bad += e.code / 1000; }
  e = run_rusty("hello");
  check(e.reason == OS_EXIT_NORMAL && e.code == 5, "параметры и код завершения", e.code);
  e = run_rusty("error");
  check(e.reason == OS_EXIT_NORMAL && e.code == OS_E_NOT_FOUND, "ошибка из главной функции — код завершения", e.code);
  const struct { const char* what; const char* rule; } faults[] = {
    {"panic", "паника снимает программу"}, {"index", "выход за край массива — паника"}, {"overflow", "переполнение числа — паника"}};
  for (const auto& item : faults) {
    e = run_rusty(item.what);
    check(e.reason == OS_EXIT_FAULT && e.code == 2, item.rule, e.reason * 1000 + e.code);
  }
  e = run_rusty("stack");
  check(e.reason == OS_EXIT_FAULT && e.code == 15, "стек Rust не выходит за свой край", e.reason * 1000 + e.code);
  os_call c;
  const int steps = call(echo_rust, ECHO_DISK, c, 0, nullptr, 0, nullptr, 0, 20000);
  check(steps == 9, "служба на Rust пишет файлы на /sys", steps);
}

// ---- Память ядра под нагрузкой ----

// Драйвер membus читает PSRAM в режиме ядра, а рядом программа крутится в коротком цикле и не даёт ему подойти к общему кэшу. Прежде
// через 205 мкс такого ожидания чип отвечал ошибкой и вся ОС падала. Долго ждать приходится не при всяком физическом адресе переменной,
// которую трогает цикл, поэтому перед каждой новой программой удерживаем ещё 1–3 страницы: ей достанутся другие.
static void check_cache_wait() {
  constexpr int tries_limit = 100;
  static struct { void* memory; uint32_t bytes; } held[tries_limit];
  const int membus = os_open("membus");
  uint32_t wrong = 0, longest = 0, read = 0;
  int tries = 0, status = OS_OK;
  while (status == OS_OK && longest <= 205 && tries < tries_limit) {
    uint8_t dice;
    os_random(&dice, 1);
    held[tries].bytes = 4096 * (1 + dice % 3);
    held[tries].memory = os_map(held[tries].bytes);
    const char* const what = tries & 2 ? "poll" : "spin";
    const int child = os_spawn(victim_begin, victim_end - victim_begin, what, strlen(what), nullptr);
    os_sleep_ms(5);
    os_call c = {};
    c.code = 1;
    c.arg[0] = 60;
    c.arg[1] = tries++ & 1;  // ядра процессора по очереди
    c.timeout_ms = 5000;
    status = os_do_call(membus, &c);
    os_kill(child);
    os_wait(child, nullptr, 1000);
    os_close(child);
    wrong += c.ret[0];
    if (c.ret[1] > longest) longest = c.ret[1];
    read += c.ret[2];
  }
  for (const auto& piece : held) if (piece.memory) os_unmap(piece.memory, piece.bytes);
  os_print(OS_LOG_INFO, "        общий кэш: программ %d, прочитано %lu КБ, дольше всего ядро ждало %lu мкс", tries, read, longest);
  check(status == OS_OK && !wrong, "программа в коротком цикле не роняет ядро", status);
  check(longest > 205, "ядро дождалось общего кэша", longest);
  os_close(membus);
}

// ---- Скорость ----

static void measure() {
  os_call c;
  uint64_t t = os_clock_us();
  for (int i = 0; i < 10000; ++i) os_system(200, 0, 0, 0, 0, 0);
  os_print(OS_LOG_INFO, "        пустой вызов ядра: %lu нс", static_cast<unsigned long>((os_clock_us() - t) / 10));
  t = os_clock_us();
  for (int i = 0; i < 10000; ++i) os_wake_word(&swap_lock, 1);
  os_print(OS_LOG_INFO, "        вызов ядра с замком: %lu нс", static_cast<unsigned long>((os_clock_us() - t) / 10));
  t = os_clock_us();
  for (int i = 0; i < 10000; ++i) os_clock_us();
  os_print(OS_LOG_INFO, "        узнать время: %lu нс", static_cast<unsigned long>((os_clock_us() - t) / 10));
  for (const int service : {echo, echo_rust}) {
    t = os_clock_us();
    for (int i = 0; i < 2000; ++i) call(service, ECHO_COPY, c);
    os_print(OS_LOG_INFO, "        вызов службы на %s туда и обратно: %lu нс", service == echo ? "C++" : "Rust", static_cast<unsigned long>((os_clock_us() - t) / 2));
  }
  static char block[65536], back[65536];
  t = os_clock_us();
  for (int i = 0; i < 50; ++i) call(echo, ECHO_COPY, c, 0, block, sizeof block, back, sizeof back);
  t = os_clock_us() - t;
  os_print(OS_LOG_INFO, "        данные через службу (туда и обратно): %lu МБ/с", static_cast<unsigned long>(50ull * 2 * sizeof block / t));
  const struct { uint32_t size, times; } copies[] = {{80, 20000}, {8192, 4000}, {65536, 100}};
  for (const auto& item : copies) {
    t = os_clock_us();
    for (uint32_t i = 0; i < item.times; ++i) { memcpy(back, block, item.size); __asm__ volatile("" : : "r"(back) : "memory"); }
    t = os_clock_us() - t;
    os_print(OS_LOG_INFO, "        memcpy в программе по %lu байт: %lu МБ/с", item.size, static_cast<unsigned long>(uint64_t(item.size) * item.times / t));
  }
  t = os_clock_us();
  for (int i = 0; i < 20; ++i) run_victim("code");
  os_print(OS_LOG_INFO, "        запуск и конец программы: %lu мкс", static_cast<unsigned long>((os_clock_us() - t) / 20));
}

static void check_random() {
  static uint8_t bytes[4096];
  int status = os_random(bytes, sizeof bytes), ones = 0;
  for (const uint8_t b : bytes) ones += __builtin_popcount(b);
  check(status >= 0 && ones > 15800 && ones < 16968, "случайные числа похожи на случайные", ones);  // 16384 ± 6,5 отклонения
  uint8_t again[32];
  os_random(again, sizeof again);
  check(memcmp(again, bytes, sizeof again) != 0, "и не повторяются");
  check(os_random(reinterpret_cast<void*>(0x2F010000), 4) == OS_E_BAD_ADDRESS, "в чужую память они не пишутся");
}

int main() {
  echo = os_open("echo");
  echo_rust = os_open("echo.rust");
  const int files = os_open("files"), settings = os_open("settings");
  check(echo > 0 && echo_rust > 0 && files > 0 && settings > 0, "службы открыты", echo);
  os_memory_info memory;
  os_memory(&memory);
  os_print(OS_LOG_INFO, "        у ядра свободно %lu КБ, из них внутренних %lu КБ", memory.kernel_free / 1024, memory.kernel_internal_free / 1024);
  check_exchange(echo);
  os_print(OS_LOG_INFO, "        дальше то же со службой на Rust");
  check_exchange(echo_rust);
  check_bad_calls();
  check_memory_rules();
  check_random();
  check_threads();
  check_deadlines();
  check_memory_functions();
  check_files(files);
  check_disks(files);
  check_settings(settings, files);
  check_pauses(settings);
  check_crash(echo);
  check_crash(echo_rust);
  check_restart();
  check_rust();
  check_cache_wait();
  check_sound();
  check_enemies();
  check_leaks();
  check_load(settings);
  measure();
  os_module_info m;
  uint32_t least = 1024;
  for (int i = 0; os_module(i, &m) == OS_OK; ++i) {
    os_print(OS_LOG_INFO, "        %-9s вид %lu, состояние %lu, запусков %lu, страниц %lu, потоков %lu, стек ядра цел на %lu", m.name, m.kind, m.state, m.starts, m.pages, m.threads, m.stack_left);
    if (m.stack_left && m.stack_left < least) least = m.stack_left;
  }
  check(least >= 1024, "у каждого потока есть запас стека ядра", least);
  os_print(OS_LOG_INFO, "=== DONE: верно %d, ошибок %d", good, bad);
  return bad;
}
