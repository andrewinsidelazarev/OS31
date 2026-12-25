// Программа не должна остановить ОС, что бы она ни делала. Здесь это проверяют враждебные программы enemy и soup: они занимают
// всё, до чего дотянутся, и засыпают ядро случайными вызовами и командами. Пока они работают, служба обязана отвечать, а поток
// с обычным приоритетом — просыпаться вовремя. После них вся память должна вернуться.
#include <cstdio>
#include <cstdlib>
#include "../echo.h"
#include "check.hpp"
#include "files.h"
#include "settings.h"

extern "C" const char victim_begin[], victim_end[], enemy_begin[], enemy_end[], soup_begin[], soup_end[], appcheck_begin[], appcheck_end[];

static uint32_t seed = 1;
static uint32_t dice() { seed ^= seed << 13; seed ^= seed >> 17; return seed ^= seed << 5; }

static int launch(const char* what, const char* rights) { return os_spawn(enemy_begin, enemy_end - enemy_begin, what, strlen(what), rights); }
static int launch(const char* what) { return launch(what, nullptr); }
static struct os_exit finish(int child, uint32_t ms, bool kill = false) {
  struct os_exit e = {99, child, 0, 0};
  if (child < 0) return e;
  if (kill) os_kill(child);
  const int waited = os_wait(child, &e, ms);
  if (waited < 0) { e.reason = 98; e.code = waited; os_kill(child); os_wait(child, nullptr, 3000); }
  os_close(child);
  return e;
}

// ---- Пульс ОС: как поздно просыпается поток и как долго отвечает служба ----

struct Pulse { uint32_t late, slow, failed; };    // микросекунды, самые плохие случаи; сколько вызовов не удалось
static Pulse pulse(uint32_t ms) {
  Pulse worst = {};
  os_call c;
  for (const uint64_t end = os_clock_us() + ms * 1000ull; os_clock_us() < end;) {
    uint64_t t = os_clock_us();
    os_sleep_ms(5);
    const uint32_t late = os_clock_us() - t - 5000;
    t = os_clock_us();
    if (call(echo, ECHO_COPY, c, 0, nullptr, 0, nullptr, 0, 2000) != 7) ++worst.failed;
    const uint32_t slow = os_clock_us() - t;
    if (late > worst.late) worst.late = late;
    if (slow > worst.slow) worst.slow = slow;
  }
  return worst;
}

// Запустить count одинаковых врагов и слушать пульс, пока они живы
static void attack(const char* what, int count, uint32_t ms, uint32_t limit, const char* rule) {
  char order[32];
  int children[8];
  snprintf(order, sizeof order, "%s %lu", what, ms);
  for (int i = 0; i < count; ++i) children[i] = launch(order);
  const Pulse p = pulse(ms);
  int wrong = 0;
  for (int i = 0; i < count; ++i) wrong += finish(children[i], 5000).reason >= 98;
  os_print(OS_LOG_INFO, "        %s: сон опоздал на %lu мкс, служба отвечала до %lu мкс, отказов %lu", what, p.late, p.slow, p.failed);
  check(!p.failed && !wrong && p.late < limit && p.slow < limit, rule, wrong ? -wrong : p.late > p.slow ? p.late : p.slow);
}

// ---- Вся память и все места ----

static long kernel_memory(const os_memory_info& m) { return m.kernel_free; }

static void check_greed() {
  static int children[64];
  os_memory_info before, during, after;
  os_memory(&before);
  int count = 0, last = 0;
  while (count < 8 && (last = launch("threads 60000")) > 0) { children[count++] = last; os_sleep_ms(60); }
  os_memory(&during);
  const struct os_exit modest = finish(launch("few 100"), 3000);
  const Pulse p = pulse(200);
  os_print(OS_LOG_INFO, "        жадных программ %d, отказ %d; ядру осталось %lu КБ, из них внутренних %lu КБ", count, last, during.kernel_free / 1024, during.kernel_internal_free / 1024);
  check(!p.failed && during.kernel_internal_free >= 32 * 1024, "жадные к потокам программы не съедают память ядра", during.kernel_internal_free);
  check(count == 8 && modest.reason == OS_EXIT_NORMAL && modest.code == 2, "и рядом с восемью такими запускается обычная, с двумя потоками", count * 10000 + modest.reason * 100 + modest.code);
  for (int i = 0; i < count; ++i) finish(children[i], 5000, true);
  count = 0;
  while (count < 8 && (children[count] = launch("eat 60000")) > 0) { ++count; os_sleep_ms(200); }
  os_memory(&during);
  os_print(OS_LOG_INFO, "        прожорливых программ %d, свободно страниц %lu", count, during.pages_free);
  os_call c;
  call(echo, ECHO_CRASH, c);                      // службе для нового запуска нужны страницы
  const int status = call(echo, ECHO_COPY, c);
  check(status == 7, "программы заняли всю память, а служба перезапустилась", status);
  for (int i = 0; i < count; ++i) finish(children[i], 5000, true);
  os_sleep_ms(200);
  os_memory(&after);
  check(before.pages_free - after.pages_free + 20u <= 40, "после жадных программ страницы вернулись", static_cast<long>(before.pages_free) - after.pages_free);
  check(kernel_memory(before) - kernel_memory(after) < 2048, "и память ядра тоже", kernel_memory(before) - kernel_memory(after));
}

static void check_clog() {
  int children[4];
  for (int& child : children) child = launch("clog 1500");
  os_sleep_ms(300);
  const Pulse p = pulse(700);
  for (const int child : children) finish(child, 5000);
  check(!p.failed && p.slow < 20000, "безответные вызовы одной программы не закрывают службу для других", p.failed ? -static_cast<long>(p.failed) : p.slow);
  const struct os_exit e = finish(launch("ports"), 10000);
  const int port = os_port();
  os_call c;
  const int passed = call(echo, ECHO_POST, c, 1, nullptr, 0, nullptr, 0, 1000, port);
  os_request r;
  const int told = os_receive(port, &r, nullptr, 0, 1000);
  os_close(port);
  check(e.code == 32 && passed > 0 && told == OS_OK, "программа отдала службе десятки портов, и чужому порту место осталось", e.code * 1000 + passed);
  call(echo, ECHO_CRASH, c);                      // чужие порты служба echo сама не закрывает
  call(echo, ECHO_COPY, c);
}

// ---- Любые команды и любые адреса ----

static void check_soup(uint32_t ms) {
  static char image[32 * 1024];
  const uint32_t size = soup_end - soup_begin;
  uint32_t *registers = nullptr, *code = nullptr;
  if (size > sizeof image) { check(false, "суп не помещается", size); return; }
  memcpy(image, soup_begin, size);
  for (uint32_t at = 0; at + 8 < size; at += 4) {
    if (!memcmp(image + at, "SOUPREGS", 8)) registers = reinterpret_cast<uint32_t*>(image + at + 8);
    if (!memcmp(image + at, "SOUPCODE", 8)) code = reinterpret_cast<uint32_t*>(image + at + 8);
  }
  if (!registers || !code) { check(false, "в супе нет меток"); return; }
  int runs = 0, refused = 0, strange = 0, faults = 0, killed = 0;
  Pulse worst = {};
  for (const uint64_t end = os_clock_us() + ms * 1000ull; os_clock_us() < end; ++runs) {
    static const uint32_t places[] = {0x10000000, 0x20000000, 0x2F000000, 0x40000000, 0x50000000, 0x7FFFF000, 0};
    for (int i = 0; i < 32; ++i) registers[i] = dice() % 3 ? places[dice() % 7] + dice() % 0x20000 : dice();
    for (int i = 0; i < 64; ++i) {
      uint32_t word = dice();
      switch (dice() % 6) {
        case 0: word = word & ~0x7Fu | 0x73; break;                       // системные: регистры чипа, wfi, mret, sfence…
        case 1: word = word & ~0x7Fu | (dice() % 2 ? 0x0B : dice() % 2 ? 0x2B : dice() % 2 ? 0x5B : 0x7B); break;  // свои команды Espressif
        case 2: word = word & ~0x7Fu | (dice() % 2 ? 0x03 : 0x23); break;  // чтение и запись
        case 3: word = word & ~0x7Fu | (dice() % 2 ? 0x53 : dice() % 2 ? 0x07 : 0x0F); break;  // FPU, fence и работа с кэшем
      }
      code[i] = word;
    }
    if (runs % 4 == 3) {                             // прыжок за конец PSRAM: так одна программа перезапускала всю ОС (kernel/main/psram.cpp)
      for (int i = 0; i < 32; ++i) registers[i] = 0x52000000 + dice() % 0x0E000000 & ~1u;
      for (int i = 0; i < 64; ++i) code[i] = 0x13;   // ничего не делать
      code[dice() % 60] = 0x67 | (dice() % 2 ? 1 << 7 : 0) | (1 + dice() % 30) << 15;
    }
    const int child = os_spawn(image, size, nullptr, 0, nullptr);
    if (child < 0) { ++refused; continue; }
    struct os_exit e;
    if (os_wait(child, &e, 20) == OS_E_TIMEOUT) { os_kill(child); if (os_wait(child, &e, 3000) != OS_OK) ++strange; ++killed; }
    else faults += e.reason == OS_EXIT_FAULT;
    os_close(child);
    if (runs % 50 == 0) { const Pulse p = pulse(1); if (p.failed) worst.failed += p.failed; if (p.slow > worst.slow) worst.slow = p.slow; }
  }
  os_print(OS_LOG_INFO, "        случайные команды: программ %d, не принято %d, упало %d, снято %d; служба отвечала до %lu мкс", runs, refused, faults, killed, worst.slow);
  check(!strange && !worst.failed && faults > 100, "случайные команды процессора вредят только самой программе", strange);
}

// ---- Случайные вызовы ядра и служб ----

static void check_monkeys(uint32_t ms) {
  int children[5];
  char order[32];
  snprintf(order, sizeof order, "monkey %lu", ms + 5000);
  for (int& child : children) child = launch(order);
  uint32_t failed = 0, strange = 0, killed = 0, count = 0, refused = 0;
  for (const uint64_t end = os_clock_us() + ms * 1000ull; os_clock_us() < end;) {
    failed += pulse(dice() % 400).failed;
    int& child = children[dice() % 5];
    if (child < 0) ++refused;                      // остальные заняли всю память, что отведена программам
    else {
      const struct os_exit e = finish(child, 5000, true);
      ++count;
      strange += e.reason >= 98;
      killed += e.reason == OS_EXIT_KILLED;
    }
    child = launch(order);
  }
  for (const int child : children) if (child >= 0) strange += finish(child, 8000, true).reason >= 98;
  os_print(OS_LOG_INFO, "        случайные вызовы: программ %lu, из них снято %lu, не запущено %lu; отказов службы %lu", count, killed, refused, failed);
  check(!strange && !failed, "случайные вызовы ядра и служб никому не мешают", strange * 1000 + failed);
}

// ---- Службы ----

static uint32_t starts_of(const char* name) {
  os_module_info m;
  for (int i = 0; os_module(i, &m) == OS_OK; ++i) if (!strcmp(m.name, name)) return m.starts;
  return 0;
}

static void check_hung_service() {
  os_call c;
  const uint64_t start = os_clock_us();
  const int status = call(echo, ECHO_HANG, c, 0, nullptr, 0, nullptr, 0, 20000);
  const uint32_t ms = (os_clock_us() - start) / 1000;
  const int after = call(echo, ECHO_COPY, c, 0, nullptr, 0, nullptr, 0, 3000);
  check(status == OS_E_RESTARTED && after == 7 && ms < 13000, "зациклившуюся службу ядро перезапускает само", status == OS_E_RESTARTED ? ms : status);
}

static void check_second_chance() {
  // Служба fragile падает при каждом запуске. После шести подряд ядро ждёт полминуты и пробует снова.
  const uint32_t before = starts_of("fragile");
  for (int i = 0; i < 450 && starts_of("fragile") <= (before > 6 ? 6 : before); ++i) os_sleep_ms(100);
  check(starts_of("fragile") > 6, "службу, которая всё время падала, ядро пробует запустить снова", starts_of("fragile"));
}

static void check_false_name() {
  static char image[64 * 1024];
  const uint32_t size = victim_end - victim_begin;
  bool changed = false;
  if (size <= sizeof image) {
    memcpy(image, victim_begin, size);
    for (uint32_t at = 0; !changed && at + 11 <= size; ++at) if ((changed = !memcmp(image + at, "name victim", 11))) memcpy(image + at + 5, "update", 6);
  }
  const int status = os_spawn(image, size, "code", 4, nullptr);
  check(changed && status == OS_E_EXISTS, "программа не назовётся именем службы ОС", status);
  // Дать программе можно только то, что есть у самого
  check(os_spawn(victim_begin, size, "code", 4, "system.update") == OS_E_DENIED, "право, которого нет у самого, другой программе не дать");
}

// Программа службы переживает её сбой: поднявшись, служба узнаёт о ней у ядра и берёт обратно. Так держится служба programs.
static void check_adoption() {
  os_call c;
  int status = call(echo, ECHO_LAUNCH, c, 0, victim_begin, victim_end - victim_begin);
  const uint32_t number = c.ret[0];
  call(echo, ECHO_CRASH, c);
  const int after = call(echo, ECHO_ADOPT, c, 0, nullptr, 0, nullptr, 0, 10000);
  check(status == OS_OK && after == OS_OK && c.ret[0] == number && c.ret[1] == 1 && c.ret[2] == 1, "упавшая служба находит запущенную ею программу", status < 0 ? status : after < 0 ? after : c.ret[0] * 100 + c.ret[1] * 10 + c.ret[2]);
}

static uint32_t pages_of(const char* name) {
  os_module_info m;
  for (int i = 0; os_module(i, &m) == OS_OK; ++i) if (!strcmp(m.name, name)) return m.pages;
  return 0;
}
static void check_applications() {
  const uint32_t before = pages_of("programs");
  const int child = os_spawn(appcheck_begin, appcheck_end - appcheck_begin, nullptr, 0, "programs programs.allow files files.write");
  const struct os_exit e = finish(child, 60000);
  check(child > 0 && e.reason == OS_EXIT_NORMAL && e.code == 0, "приложения с дисков: все правила соблюдены", child < 0 ? child : e.reason * 1000 + e.code);
  const long more = static_cast<long>(pages_of("programs")) - static_cast<long>(before);
  check(more < 24, "и память служба programs не копит", more);
}

void check_enemies() {
  os_random(&seed, sizeof seed);
  seed |= 1;
  os_print(OS_LOG_INFO, "        враждебные программы, начальное число %lu", seed);
  os_call c;
  const int crypto = os_open("cryptocheck");
  const int answered = call(crypto, 1, c, 0, nullptr, 0, nullptr, 0, 10000);
  check(answered == OS_OK && c.ret[0] == 0, "блоки шифрования отвечают верно", answered < 0 ? answered : c.ret[0]);
  os_close(crypto);
  check_applications();                             // раньше других: папки дисков служба files держит в памяти ещё полминуты
  struct os_exit e = finish(launch("driver"), 3000);
  check(e.code == OS_E_DENIED, "драйвер программе не открыть, даже если он есть в её описании", e.code);
  e = finish(launch("rights"), 3000);
  check(e.reason == OS_EXIT_NORMAL && e.code == 0, "право, которого не дал запустивший, не действует", e.code);
  // Три программы с наибольшим приоритетом разом: каждой ядро терпит 40 мс, и оба ядра процессора заняты.
  constexpr uint32_t limit = 100000;
  attack("burn", 3, 1500, limit, "занятый процессор не останавливает остальных");
  attack("doze", 3, 1500, limit, "и если программа изредка засыпает — тоже");
  attack("kernel", 3, 1500, limit, "и если она всё время зовёт ядро");
  attack("storm", 3, 1500, limit, "потоки и страницы туда и обратно без остановки");
  attack("flood", 2, 1000, 100000, "поток строк в журнал не останавливает ОС");
  check_greed();
  check_clog();
  check_tables(launch, finish);
  check_network(launch, finish);
  check_soup(8000);
  check_monkeys(8000);
  check_false_name();
  check_adoption();
  check_hung_service();
  check_second_chance();
}
