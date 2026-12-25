#include "cards.hpp"
#include <string.h>
#include <initializer_list>
#include "env.hpp"

namespace evo {
namespace {
constexpr uint32_t gs_wake = 10000;  // мс: General Sound проверяет память и готова не сразу
uint8_t low(uint16_t v) { return static_cast<uint8_t>(v); }
uint8_t high(uint16_t v) { return static_cast<uint8_t>(v >> 8); }
}  // namespace

Script& Script::add(const uint8_t* step, size_t size) {
  if (overflow_ || size > sizeof steps_ - size_) { overflow_ = true; return *this; }
  memcpy(steps_ + size_, step, size);
  size_ += size;
  return *this;
}
Script& Script::out(uint16_t port, uint8_t value) { const uint8_t s[] = {1, low(port), high(port), value}; return add(s, sizeof s); }
Script& Script::in(uint16_t port) { const uint8_t s[] = {2, low(port), high(port)}; return add(s, sizeof s); }
Script& Script::wait(uint16_t port, uint8_t mask, uint8_t want) { const uint8_t s[] = {3, low(port), high(port), mask, want}; return add(s, sizeof s); }
Script& Script::pause(uint16_t tens) { const uint8_t s[] = {4, low(tens), high(tens)}; return add(s, sizeof s); }
Script& Script::block(uint16_t port, uint16_t ready, uint8_t mask, uint8_t want, const uint8_t* data, size_t size) {
  const uint8_t s[] = {5, low(port), high(port), low(ready), high(ready), mask, want, low(static_cast<uint16_t>(size)), high(static_cast<uint16_t>(size))};
  return add(s, sizeof s).add(data, size);
}
Script& Script::fm(uint8_t reg, uint8_t value) {
  return wait(port_ay_reg, fm_busy, 0).out(port_ay_reg, reg).wait(port_ay_reg, fm_busy, 0).out(port_ay_data, value);
}
Script& Script::opl(uint8_t bank, uint8_t reg, uint8_t value) {
  return wait(port_opl_reg[0], opl_busy, 0).out(port_opl_reg[bank], reg).wait(port_opl_reg[0], opl_busy, 0).out(port_opl_data[bank], value);
}
Script& Script::wave(uint8_t reg, uint8_t value) {
  return wait(port_opl_reg[0], opl_busy, 0).out(port_wave_reg, reg).wait(port_opl_reg[0], opl_busy, 0).out(port_wave_data, value);
}
uint8_t Script::run(Orders& orders, uint8_t* answer, size_t capacity, size_t* got) {
  const uint8_t result = overflow_ ? static_cast<uint8_t>(EVO_E_PARAM) : orders.ports(steps_, size_, answer, capacity, got);
  clear();
  return result;
}

namespace {

// AY: записать в регистр 0 двух микросхем разное и прочитать. Стоит одна AY (не TurboSound) — выбор микросхемы она не
// понимает, и обе записи попали в неё.
uint8_t find_ay(Orders& orders, Script& script, Cards& found) {
  uint8_t value = 0;
  size_t got = 0;
  script.out(port_ay_reg, select_ay[1]).out(port_ay_reg, 0).out(port_ay_data, 0x0A);
  script.out(port_ay_reg, select_ay[0]).out(port_ay_reg, 0).out(port_ay_data, 0x05);
  script.out(port_ay_reg, select_ay[1]).out(port_ay_reg, 0).in(port_ay_reg).out(port_ay_data, 0);
  script.out(port_ay_reg, select_ay[0]).out(port_ay_reg, 0).out(port_ay_data, 0);
  const uint8_t result = script.run(orders, &value, sizeof value, &got);
  if (result != EVO_OK || got != sizeof value) return result;
  found.ay_count = value == 0x0A ? 2 : value == 0x05 ? 1 : 0;
  if (found.ay_count) found.cards |= EVO_CARD_AY;
  return EVO_OK;
}

// YM2203: запустить её таймер A на самый короткий срок — в состоянии должен подняться разряд 0. Ждать «не занята»
// нельзя: без карты порт читается как FF, то есть «занята» всегда. Вместо этого — паузы.
//
// Первое чтение — после записи 03 в регистр 25: у YM2203 флаги сброшены, младшие разряды — нули. А AY в ПЛИС, которая
// не проверяет старшие разряды номера регистра, вернёт само записанное число — 03.
uint8_t find_fm(Orders& orders, Script& script, Cards& found) {
  uint8_t state[6] = {};
  size_t got = 0;
  const auto fm = [&script](uint8_t reg, uint8_t value) { script.out(port_ay_reg, reg).pause(2).out(port_ay_data, value).pause(3); };
  for (int chip = 1; chip >= 0; --chip) {
    script.out(port_ay_reg, select_fm[chip]);
    fm(0x27, 0x30);  // таймеры стоят, флаги сброшены
    fm(0x24, 0xFF);  // таймер A: 1023 — один шаг
    fm(0x25, 0x03);
    script.in(port_ay_reg);
    fm(0x27, 0x15);  // пустить таймер A и поднять его флаг
    script.pause(50).in(port_ay_reg);
    fm(0x27, 0x30);
    script.in(port_ay_reg);
  }
  script.out(port_ay_reg, select_ay[0]);  // FM выключить
  const uint8_t result = script.run(orders, state, sizeof state, &got);
  if (result != EVO_OK || got != sizeof state) return result;
  bool present = true;
  for (const uint8_t* s = state; s < state + sizeof state; s += 3) present = present && !(s[0] & 3) && s[1] & 1 && !(s[2] & 3);
  if (present) found.cards |= EVO_CARD_FM;
  return EVO_OK;
}

// OPL4: таймер 1 микросхемы, как ищут всякую OPL, и номер устройства в её волновой части.
uint8_t find_opl4(Orders& orders, Script& script, Cards& found) {
  uint8_t state[3] = {};
  size_t got = 0;
  const auto opl = [&script](int bank, uint8_t reg, uint8_t value) { script.out(port_opl_reg[bank], reg).pause(1).out(port_opl_data[bank], value).pause(1); };
  opl(0, 0x04, 0x60);  // таймеры стоят
  opl(0, 0x04, 0x80);  // флаги сброшены
  script.in(port_opl_reg[0]);
  opl(0, 0x02, 0xFF);  // таймер 1: один шаг, 81 мкс
  opl(0, 0x04, 0x21);  // пустить
  script.pause(50).in(port_opl_reg[0]);
  opl(0, 0x04, 0x60);
  opl(0, 0x04, 0x80);
  opl(1, 0x05, 0x03);  // включить режим OPL4: иначе волновая часть не отвечает
  script.out(port_wave_reg, 0x02).pause(1).in(port_wave_data);
  opl(1, 0x05, 0x00);
  const uint8_t result = script.run(orders, state, sizeof state, &got);
  if (result != EVO_OK || got != sizeof state) return result;
  if (!(state[0] & 0xE0) && (state[1] & 0xE0) == 0xC0 && (state[2] & 0xE0) == 0x20) found.cards |= EVO_CARD_OPL4;
  return EVO_OK;
}

// General Sound: спросить, сколько у неё страниц памяти. Команду она возьмёт, когда проснётся, — посылать снова не надо.
uint8_t find_gs(Orders& orders, Script& script, Cards& found) {
  uint8_t result = script.out(port_gs_command, 0x23).run(orders);
  if (result != EVO_OK) return result;
  do result = script.wait(port_gs_command, gs_command_busy, 0).run(orders);
  while (result == EVO_E_WAIT && orders.state().age < gs_wake);
  uint8_t pages = 0;
  size_t got = 0;
  if (result == EVO_OK) result = script.wait(port_gs_command, gs_data_busy, gs_data_busy).in(port_gs_data).run(orders, &pages, 1, &got);
  if (result == EVO_E_WAIT) return EVO_OK;  // карты нет: порт читается как FF
  if (result == EVO_OK && got == 1 && pages && pages != 0xFF) {
    found.cards |= EVO_CARD_GS;
    found.gs_pages = pages;
  }
  return result;
}

}  // namespace

uint8_t find_cards(Orders& orders, Cards& found) {
  static Script script;
  found = {};
  uint8_t result = find_ay(orders, script, found);
  if (result == EVO_OK) result = find_fm(orders, script, found);
  if (result == EVO_OK) result = find_opl4(orders, script, found);
  if (result == EVO_OK) result = find_gs(orders, script, found);
  if (result != EVO_OK) {
    env::print(env::Warning, "sound cards: %s", result_text(result));
    return result;
  }
  env::print(env::Info, "sound cards:%s%s%s%s", found.ay_count == 2 ? " TurboSound" : found.ay_count ? " AY" : "", found.cards & EVO_CARD_FM ? " FM" : "",
             found.cards & EVO_CARD_OPL4 ? " MoonSound" : "", found.cards & EVO_CARD_GS ? " GeneralSound" : "");
  return EVO_OK;
}

}  // namespace evo
