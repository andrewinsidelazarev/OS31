#include "calendar.hpp"
#include "clock.h"
#include "env.hpp"
#include "os.h"

namespace files {
namespace {

constexpr uint32_t unknown = 1u << 21 | 1u << 16;       // 1 января 1980 года — самая ранняя дата FAT
constexpr uint32_t fresh = 10000;                       // мс: столько верим прошлому ответу clock
constexpr uint32_t day = 86400;

env::Mutex lock;
int handle = -1;
bool asked;
uint32_t asked_at, seconds, source;                     // что ответила clock и когда
int32_t zone;                                           // секунды

// Дни от 1 января 1970 года. Год начинается с марта: тогда лишний день февраля — последний в году.
uint32_t days_of(uint32_t year, uint32_t month, uint32_t date) {
  if (month < 3) { month += 12; --year; }
  return year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 - 457) / 5 + date - 719469;
}

// Под замком. Не чаще раза в 10 секунд: файлов в папке бывают тысячи. Службу ждём не дольше секунды.
void ask() {
  if (asked && env::millis() - asked_at < fresh) return;
  os_call call = {};
  call.code = CLOCK_GET;
  call.timeout_ms = 1000;
  const bool answered = handle > 0 && os_do_call(handle, &call) == OS_OK;
  asked = true;
  asked_at = env::millis();
  seconds = answered ? call.ret[0] : 0;
  source = answered ? call.ret[3] : 0;
  if (answered) zone = static_cast<int32_t>(call.ret[2]) * 60;
}

// Местные секунды с 1970 года → запись FAT. Она идёт до 2107 года: больше, чем помещается в секунды.
uint32_t record_of(uint32_t local) {
  uint32_t days = local / day, year = 1970 + days / 366, month = 12;
  while (days_of(year + 1, 1, 1) <= days) ++year;
  while (days_of(year, month, 1) > days) --month;
  const uint32_t time = local % day;
  if (year < 1980) return unknown;
  return (year - 1980) << 25 | month << 21 | (days - days_of(year, month, 1) + 1) << 16 | time / 3600 << 11 | time / 60 % 60 << 5 | time % 60 / 2;
}

}  // namespace

void calendar_open() { handle = os_open("clock"); }

uint32_t calendar_now() {
  env::Guard guard(lock);
  ask();
  return source ? record_of(seconds + (env::millis() - asked_at) / 1000 + static_cast<uint32_t>(zone)) : unknown;
}

uint32_t calendar_local(uint32_t utc) {
  env::Guard guard(lock);
  ask();
  return record_of(utc + static_cast<uint32_t>(zone));
}

uint32_t calendar_utc(uint16_t date, uint16_t time) {
  const uint32_t year = 1980 + (date >> 9), month = date >> 5 & 15, d = date & 31;
  if (!month || month > 12 || !d || (static_cast<uint32_t>(date) << 16 | time) <= unknown) return 0;
  env::Guard guard(lock);
  ask();
  return days_of(year, month, d) * day + (time >> 11) * 3600u + (time >> 5 & 63) * 60u + (time & 31) * 2u - static_cast<uint32_t>(zone);
}

}  // namespace files
