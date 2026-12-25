// Враждебная программа. Каждый её вид — один способ остановить ОС: занять всю память, все потоки, все места в службе, оба ядра
// процессора или засыпать ядро случайными вызовами. ОС обязана всё это пережить: tests/modules/check/enemies.cpp.
//
// Параметр — вид и через пробел время жизни в миллисекундах: потом программа кончается сама.
#include <cstdio>
#include <cstdlib>
#include "../echo.h"
#include "enemy.hpp"

static uint64_t end_time;
bool alive() { return os_clock_us() < end_time; }
void rest() { while (alive()) os_sleep_ms(20); }

static os_thread threads[32];
static int start(void (*function)(void*), int count, size_t stack = 4096) {  // сколько потоков получилось
  int started = 0;
  while (started < count && os_thread_start(&threads[started], function, reinterpret_cast<void*>(started), stack, 10) >= 0) ++started;
  return started;
}

// ---- Процессор ----

static void burn(void*) { static volatile float x = 1; while (alive()) for (int i = 0; i < 1000; ++i) x = x * 1.0f; }
static void burn_and_doze(void*) {                 // считать почти всё время, но изредка засыпать: «я не занимаю процессор»
  while (alive()) {
    for (const uint64_t t = os_clock_us() + 40000; os_clock_us() < t;) {}
    os_sleep_ms(1);
  }
}
static void burn_in_kernel(void*) { while (alive()) os_wake_word(&threads[0].alive, 0); }  // то же, но внутри ядра и с его замком

// ---- Места в ядре и в службе ----

static void sleep_long(void*) { rest(); }
static void hold_call(void*) {                     // вызов, на который служба не ответит никогда
  os_call c = {};
  c.code = ECHO_SILENT;
  c.timeout_ms = OS_FOREVER;
  os_do_call(os_open("echo"), &c);
}
static void come_and_go(void*) {                   // потоки, страницы и порты — туда и обратно без остановки
  while (alive()) {
    void* const a = os_map(4096 * 5);
    if (a) { static_cast<volatile char*>(a)[4096 * 3] = 1; os_unmap(a, 4096 * 5); }
    os_close(os_port());
    os_close(os_open("echo"));
  }
}

// ---- Случайные вызовы ядра ----

static char yard[3 * 4096] __attribute__((aligned(4096)));  // сюда ядро и службы могут писать что угодно
static void* mapped[8];
static int interfaces[12];

struct Dice {
  uint32_t seed;
  uint32_t next() { seed ^= seed << 13; seed ^= seed >> 17; return seed ^= seed << 5; }
  uint32_t below(uint32_t n) { return next() % n; }
  uint32_t address() {
    switch (below(8)) {
      case 0: return reinterpret_cast<uint32_t>(yard) + sizeof yard - below(8);                 // самый край
      case 1: return reinterpret_cast<uint32_t>(mapped[below(8)]) + below(2) * below(4096);     // может быть уже отдано
      case 2: { static const uint32_t odd[] = {0, 1, 0x10000000, 0x2F010000, 0x40000000, 0x50000000, 0x7FFFFFFC, 0x80000000, 0xFFFFF000, 0xFFFFFFFF}; return odd[below(10)]; }
      case 3: return next();
      default: return reinterpret_cast<uint32_t>(yard) + below(sizeof yard);
    }
  }
  uint32_t size() {
    static const uint32_t odd[] = {0, 1, 3, 4, 63, 64, 100, 4095, 4096, 4097, 8191, 12288, 65536, 0x100000, 0x7FFFFFFF, 0xFFFFF000, 0xFFFFF001, 0xFFFFFFFF};
    return below(3) ? odd[below(sizeof odd / 4)] : below(200);
  }
  uint32_t handle() { return below(16) ? below(3) ? 1 + below(66) : interfaces[below(12)] : next(); }
  uint32_t value() { return below(2) ? below(6) : below(2) ? size() : next(); }
};

static void come_and_leave(void*) { os_system(OS_SYS_THREAD_EXIT, 0, 0, 0, 0, 0); }
static void monkey(void* number) {
  Dice d = {static_cast<uint32_t>(os_clock_us()) * 2654435761u + reinterpret_cast<uint32_t>(number) * 7919 + 1};
  while (alive()) {
    const uint32_t what = d.below(40);
    long a0 = 0, a1 = 0, a2 = 0, a3 = 0, a4 = 0;
    if (what < 12) {                               // вызвать службу наугад
      static os_call calls[32];
      os_call& c = calls[reinterpret_cast<uint32_t>(number) % 32];
      c.code = d.below(3) ? d.below(24) : d.below(2) ? 0xFFFFFFFF - d.below(3) : d.next();
      for (uint32_t& arg : c.arg) arg = d.value();
      c.in = reinterpret_cast<void*>(d.address()); c.in_size = d.size();
      c.out = reinterpret_cast<void*>(d.address()); c.out_size = d.size();
      c.pass = d.below(4) ? 0 : d.handle();
      c.timeout_ms = d.below(20);
      if (c.in_size > 0x100000 && d.below(4)) c.in_size = 100;
      os_do_call(d.handle(), d.below(20) ? &c : reinterpret_cast<os_call*>(d.address()));
      continue;
    }
    switch (what) {
      case 12: if (!d.below(2000)) os_system(OS_SYS_LOG, d.below(6), d.address(), d.size(), 0, 0); continue;  // редко: иначе в журнале не найти остального
      case 13: os_system(OS_SYS_SLEEP, d.below(4), 0, 0, 0, 0); continue;
      case 14: case 15: { void* const m = os_map(d.below(8) ? d.below(5 * 4096) : d.size()); void*& place = mapped[d.below(8)]; if (place && d.below(2)) os_unmap(place, 4096 * d.below(6)); place = m; continue; }
      case 16: a0 = d.address(); a1 = d.size(); break;
      case 17: a0 = d.below(300) ? reinterpret_cast<long>(come_and_leave) : d.address(); a1 = d.value(); a2 = d.size(); a3 = d.below(12); a4 = d.address(); break;  // чужой адрес — редко: на нём программа и кончится
      case 18: a0 = d.address() & ~3; a1 = d.value(); a2 = d.below(5); break;
      case 19: a0 = d.address(); a1 = d.value(); break;
      case 20: { static const char* const names[] = {"echo", "files", "settings", "net", "wifi", "update", "tls", "input", "clock", "audio", "нет такого", ""};
                 const uint32_t n = d.below(12); const int h = os_open(names[n]); if (h > 0) { os_close(interfaces[n]); interfaces[n] = h; } continue; }
      case 21: case 22: a0 = d.handle(); break;
      case 23: a0 = d.address(); a1 = d.size(); break;
      case 24: case 25: break;
      case 26: case 27: a0 = d.below(2) * d.handle(); a1 = d.address(); a2 = d.address(); a3 = d.size(); a4 = d.below(5); break;
      case 28: a0 = d.next(); a1 = d.size(); a2 = d.address(); a3 = d.size(); break;
      case 29: a0 = d.next(); a1 = d.size(); a2 = d.address(); a3 = d.size(); break;
      case 30: a0 = d.next(); a1 = d.value(); a2 = d.address(); a3 = d.address(); a4 = d.size(); break;
      case 31: a0 = d.handle(); a1 = d.value(); a2 = d.address(); break;
      case 32: a0 = d.next(); a1 = d.address(); a2 = d.size(); break;
      case 33: a0 = d.address(); a1 = d.size(); a2 = d.address(); a3 = d.size(); break;
      case 34: a0 = d.handle(); a1 = d.address(); a2 = d.below(5); break;
      case 35: a0 = d.handle(); break;
      case 36: a0 = d.address(); a1 = d.size(); break;
      case 37: a0 = d.value(); a1 = d.address(); break;
      case 38: a0 = d.address(); break;
      default: os_system(OS_SYS_COUNT + d.next() % 1000, d.next(), d.next(), d.next(), d.next(), d.next()); continue;
    }
    // Номера вызовов подряд — от OS_SYS_UNMAP (5) для случая 16 и дальше; какие аргументы какому вызову, решено выше.
    static const uint8_t numbers[] = {OS_SYS_UNMAP, OS_SYS_THREAD, OS_SYS_WAIT_WORD, OS_SYS_WAKE_WORD, 0, OS_SYS_CLOSE, OS_SYS_CLOSE, OS_SYS_SERVE, OS_SYS_PORT, OS_SYS_PORT,
                                      OS_SYS_RECEIVE, OS_SYS_RECEIVE, OS_SYS_FETCH, OS_SYS_STORE, OS_SYS_REPLY, OS_SYS_POST, OS_SYS_RIGHT, OS_SYS_SPAWN, OS_SYS_WAIT,
                                      OS_SYS_KILL, OS_SYS_ARGUMENTS, OS_SYS_MODULE, OS_SYS_MEMORY};
    os_system(numbers[what - 16], a0, a1, a2, a3, a4);
  }
}

int main() {
  char what[32] = {};
  os_arguments(what, sizeof what - 1);
  uint32_t ms = 3000;
  if (char* const space = strchr(what, ' ')) { *space = 0; ms = strtoul(space + 1, nullptr, 10); }
  end_time = os_clock_us() + ms * 1000ull;
  const auto is = [&](const char* name) { return !strcmp(what, name); };
  if (is("driver")) return os_open("block.system");
  if (is("rights")) {
    os_call c = {};
    c.code = ECHO_RIGHT;
    c.timeout_ms = 1000;
    const int status = os_do_call(os_open("echo"), &c);
    return status < 0 ? status : c.ret[0];
  }
  if (is("burn")) { start(burn, 3); burn(nullptr); return 0; }
  if (is("doze")) { start(burn_and_doze, 3); burn_and_doze(nullptr); return 0; }
  if (is("kernel")) { start(burn_in_kernel, 3); burn_in_kernel(nullptr); return 0; }
  if (is("threads")) {
    start(sleep_long, 31);
    while (os_port() > 0) {}
    rest();
    return 0;
  }
  if (is("few")) {                                 // обычная программа: два потока, поработать и уйти
    const int started = start(sleep_long, 2);
    for (int i = 0; i < started; ++i) os_join(&threads[i], 5000);
    return started;
  }
  if (is("eat")) {
    for (size_t part = 1 << 20; part >= 4096; part /= 2) while (os_map(part)) {}
    rest();
    return 0;
  }
  if (is("clog")) { start(hold_call, 31); rest(); return 0; }
  if (is("ports")) {                               // отдать службе столько портов, сколько получится
    const int echo = os_open("echo");
    int given = 0;
    for (int i = 0; i < 60; ++i) {
      os_call c = {};
      c.code = ECHO_POST;
      c.timeout_ms = 1000;
      c.pass = os_port();
      if (os_do_call(echo, &c) > 0) ++given;
    }
    return given;
  }
  if (is("storm")) {
    while (alive()) {
      const int count = start(come_and_go, 6);
      for (int i = 0; i < count; ++i) os_kill(0);
      os_sleep_ms(30);
      if (count < 6) break;
      const uint64_t later = end_time;
      end_time = 0;                                // эти потоки — кончайтесь, начнём новых
      for (int i = 0; i < count; ++i) os_join(&threads[i], 5000);
      end_time = later;
    }
    return 0;
  }
  if (is("flood")) { for (int i = 0; alive(); ++i) os_print(OS_LOG_INFO, "enemy says %d", i); return 0; }
  if (is("connect") || is("fill") || is("churn") || is("tls")) return attack_network(what);
  if (is("hold") || is("read") || is("drop") || is("guest")) return attack_tables(what);
  if (is("monkey")) {
    static const char* const names[] = {"echo", "files", "settings", "net", "wifi", "update", "tls", "input", "clock", "audio"};   // диска ОС здесь нет нарочно: писать туда наугад нельзя
    for (int i = 0; i < 10; ++i) interfaces[i] = os_open(names[i]);
    start(monkey, 6, 8192);
    monkey(reinterpret_cast<void*>(31));
    os_exit(0);
  }
  return -100;
}
