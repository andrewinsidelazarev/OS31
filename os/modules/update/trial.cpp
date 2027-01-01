// Перед переключением служба записывает в настройку update.trial, какую версию ждёт и что работало у прежней. Новая
// версия запускается, эта же служба — уже новая — читает запись и сравнивает. Итог лежит в update.last.
//
// Обе настройки — обычный текст: их пишет одна версия ОС, а читает другая.
//   update.trial: версия сборка сеть(0|1) модули,которые,работали
//   update.last:  kept|returned|stopped версия сборка почему
//
// Новая версия годится, если четверть минуты подряд всё хорошо: работает всё, что работало у прежней и есть в новой, никто из них не падает, и
// сеть есть, если была. Без сети её было бы нечем обновить, кроме кабеля. Модуль, которого у прежней не было, вернуть её не
// заставит: хуже ведь не стало. Модуль, которого больше нет, убрал сам выпуск — об этом остаётся строка в журнале.
//
// Записи может не быть, или она о другой сборке: сравнивать не с чем. Тогда смотрим на всех: никто не должен отказать или падать раз за разом.
// А не прочлись сами настройки — ждём их, сколько длится проба; не дождались — новая версия не годится, без настроек ОС не работает.
#include "trial.hpp"
#include <cstdio>
#include <cstdlib>
#include "settings.h"

namespace {

constexpr char expect_key[] = "update.trial", last_key[] = "update.last";
constexpr uint32_t calm = 15000, limit = 120000;  // мс. Сторож ядра ждёт дольше: SLOTS_TRIAL_MS

struct Expected { char version[OS_VERSION_SIZE]; uint32_t build; bool network; char worked[SETTINGS_VALUE_SIZE]; } expected;
bool compared, unread;                            // есть с чем сравнивать; настройки ещё не прочлись
slots_info me;

bool read_expected() {
  char text[SETTINGS_VALUE_SIZE];
  const int status = read_setting(expect_key, text, sizeof text);
  unread = status != OS_OK && status != OS_E_NOT_FOUND;
  if (status != OS_OK) return false;
  char* rest = text;
  const char* const version = cut(rest);
  const char* const build = cut(rest);
  const char* const network = cut(rest);
  snprintf(expected.version, sizeof expected.version, "%s", version);
  expected.build = strtoul(build, nullptr, 16);
  expected.network = *network == '1';
  snprintf(expected.worked, sizeof expected.worked, ",%s", rest);
  return true;
}
bool worked(const char* name) {
  if (!compared) return true;
  char word[OS_NAME_SIZE + 2];
  snprintf(word, sizeof word, ",%s,", name);
  return strstr(expected.worked, word);
}

void write_last(const char* word, const char* version, uint32_t build, const char* why) {
  char text[200];
  snprintf(text, sizeof text, "%s %s %08X %s", word, version, static_cast<unsigned>(build), why);
  put_setting(last_key, text);
  trial_forget();
}

// Что сейчас не так; пусто — всё хорошо. broken — и уже не исправится.
bool find_trouble(char* to, size_t room, bool& broken) {
  static uint32_t starts[128];
  static char restless[OS_NAME_SIZE];
  broken = false;
  *to = 0;
  bool fell = false;
  os_module_info m;
  for (uint32_t i = 0; i < 128 && os_module(i, &m) == OS_OK; ++i) {
    const bool again = m.starts > 1 && m.starts != starts[i];
    starts[i] = m.starts;
    if (!worked(m.name)) continue;
    if (again) { fell = true; memcpy(restless, m.name, sizeof restless); }
    if (m.state == OS_MODULE_FAILED) { snprintf(to, room, "module %s does not work", m.name); broken = true; return true; }
    if (m.state == OS_MODULE_WAITING && compared) snprintf(to, room, "module %s does not start", m.name);
  }
  if (fell) snprintf(to, room, "module %s keeps restarting", restless);
  if (!*to && expected.network && !online()) snprintf(to, room, "the network does not come up");
  return *to;
}

}  // namespace

int trial_expect(const char* version, uint32_t build) {
  char text[SETTINGS_VALUE_SIZE];
  int size = snprintf(text, sizeof text, "%s %08X %d ", version, static_cast<unsigned>(build), online());
  os_module_info m;
  for (uint32_t i = 0; os_module(i, &m) == OS_OK; ++i) {
    if (m.state != OS_MODULE_RUNNING) continue;
    if (size + sizeof m.name + 1 >= sizeof text) { os_print(OS_LOG_WARNING, "too many modules for the note: %s will not be compared", m.name); continue; }
    size += snprintf(text + size, sizeof text - size, "%s,", m.name);
  }
  return put_setting(expect_key, text);
}
void trial_forget() { put_setting(expect_key, nullptr); }

namespace {
// Что работало у прежней версии. Запись о другой сборке — всё равно что никакой.
void compare() {
  compared = read_expected() && expected.build == me.build;
  if (!compared) expected = {};
  if (!compared && !unread) os_print(OS_LOG_WARNING, "there is no note about the previous version: only failures count in this trial");
}
// Чего прежняя версия умела, а в новой нет вовсе.
void name_the_gone() {
  char* rest = expected.worked + (expected.worked[0] == ',');
  while (compared && *rest) {
    const char* const name = cut(rest, ',');
    os_module_info m;
    bool here = false;
    for (uint32_t i = 0; !here && os_module(i, &m) == OS_OK; ++i) here = !strcmp(m.name, name);
    if (!here && *name) os_print(OS_LOG_WARNING, "module %s worked before and is not in this version", name);
  }
}
}  // namespace

bool trial_begin() {
  expected = {};
  if (ask(slots, SLOTS_INFO, {0}, nullptr, 0, &me, sizeof me) != OS_OK) return false;
  if (me.state == SLOTS_TRIAL) return true;
  if (!read_expected()) return false;
  slots_info other = {};
  ask(slots, SLOTS_INFO, {1}, nullptr, 0, &other, sizeof other);
  if (other.state != SLOTS_REFUSED || other.build != expected.build) {
    if (expected.build == me.build) write_last("kept", me.version, me.build, "");  // годной её уже признали, а записать это не успели
    else write_last("stopped", expected.version, expected.build, "the board restarted before the new version was ready");
  } else {
    const char* const why = me.reset == SLOTS_RESET_CRASH ? "it crashed" : me.reset == SLOTS_RESET_HANG ? "it hung" : "the board was restarted during the trial";
    write_last("returned", expected.version, expected.build, why);
    os_print(OS_LOG_WARNING, "version %s did not pass the trial, %s is back: %s", expected.version, me.version, why);
  }
  return false;
}

void trial_run() {
  os_print(OS_LOG_INFO, "version %s, build %08X is on trial", me.version, static_cast<unsigned>(me.build));
  const uint32_t start = now_ms();
  uint32_t good_since = start;
  char why[80] = "", text[80];
  for (compare(); unread && now_ms() - start <= limit; compare()) os_sleep_ms(250);
  for (;;) {
    bool broken;
    const uint32_t now = now_ms();
    if (find_trouble(text, sizeof text, broken)) { memcpy(why, text, sizeof why); good_since = now; }
    if (unread) { snprintf(why, sizeof why, "the settings cannot be read"); break; }
    if (broken || now - start > limit) break;
    if (now - good_since >= calm) {
      if (ask(slots, SLOTS_KEEP, {}) != OS_OK) { snprintf(why, sizeof why, "the flash memory failed"); break; }
      name_the_gone();
      write_last("kept", me.version, me.build, "");
      os_print(OS_LOG_INFO, "version %s works and stays", me.version);
      finish({});
      return;
    }
    os_sleep_ms(250);
  }
  os_print(OS_LOG_ERROR, "version %s did not pass the trial, going back: %s", me.version, why);
  write_last("returned", me.version, me.build, why);
  save_disks();                                   // аварийный откат нужен и при отказе files
  restart();
}

void trial_last(update_state& to) {
  char text[200];
  to.last = UPDATE_NEVER;
  if (!get_setting(last_key, text, sizeof text)) return;
  char* rest = text;
  const char* const word = cut(rest);
  const char* const version = cut(rest);
  const char* const build = cut(rest);
  to.last = !strcmp(word, "kept") ? UPDATE_KEPT : !strcmp(word, "returned") ? UPDATE_RETURNED : UPDATE_STOPPED;
  snprintf(to.last_version, sizeof to.last_version, "%s", version);
  to.last_build = strtoul(build, nullptr, 16);
  snprintf(to.last_text, sizeof to.last_text, "%s", rest);
}
