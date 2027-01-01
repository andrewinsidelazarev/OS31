// Звуковые карты Evo: какие стоят, и сценарий портов — короткая программа для OS.SPG, которой это узнают.
//
// Искать карты и писать в порты сценарием можно, только пока музыка не играет: запись по прерыванию вклинилась бы
// между номером регистра и значением.
#pragma once
#include "orders.hpp"

namespace evo {

// Порты карт.
constexpr uint16_t port_ay_reg = 0xFFFD, port_ay_data = 0xBFFD;     // чтение FFFD — регистр AY или состояние YM2203
constexpr uint16_t port_saa_reg = 0x01FF, port_saa_data = 0x00FF;
constexpr uint16_t port_opl_reg[2] = {0xC4, 0xC6}, port_opl_data[2] = {0xC5, 0xC7};  // чтение C4 — состояние OPL4
constexpr uint16_t port_wave_reg = 0x7E, port_wave_data = 0x7F;
constexpr uint16_t port_gs_command = 0xBB, port_gs_data = 0xB3;

// Запись в FFFD числа F0…FF выбирает микросхему TurboSound.
constexpr uint8_t select_ay[2] = {0xFF, 0xFE};
constexpr uint8_t select_fm[2] = {0xF9, 0xF8};                      // то же и включить FM и чтение состояния
constexpr uint8_t select_saa = 0xF6;                                // ZX-MultiSound: включить SAA1099

constexpr uint8_t fm_busy = 0x80, opl_busy = 0x01;                  // «занята» в состоянии YM2203 и OPL4
constexpr uint8_t gs_command_busy = 0x01, gs_data_busy = 0x80;      // порт BB: команда, байт ещё не взяты; при чтении 80 — «есть ответ»

// Шаги складываются подряд и уходят одним приказом PORTS.
class Script {
 public:
  Script& out(uint16_t port, uint8_t value);
  Script& in(uint16_t port);
  Script& wait(uint16_t port, uint8_t mask, uint8_t want);          // не дольше 0,25 с, дальше EVO_E_WAIT
  Script& pause(uint16_t tens);                                     // десятки микросекунд
  // Вывести данные; перед каждым байтом ждать (ready И mask) = want.
  Script& block(uint16_t port, uint16_t ready, uint8_t mask, uint8_t want, const uint8_t* data, size_t size);
  // Регистр микросхемы: сначала дождаться, пока она свободна.
  Script& fm(uint8_t reg, uint8_t value);
  Script& opl(uint8_t bank, uint8_t reg, uint8_t value);
  Script& wave(uint8_t reg, uint8_t value);

  size_t size() const { return size_; }
  size_t block_room() const { return sizeof steps_ - size_ - 9; }   // сколько данных войдёт в block
  void clear() { size_ = 0; overflow_ = false; }
  // Исполнить и начать новый. answer — прочитанное шагами in, по порядку.
  uint8_t run(Orders& orders, uint8_t* answer = nullptr, size_t capacity = 0, size_t* got = nullptr);

 private:
  Script& add(const uint8_t* step, size_t size);
  uint8_t steps_[1023];
  size_t size_ = 0;
  bool overflow_ = false;
};

struct Cards {
  uint8_t blind;            // этих карт не видно, но они могут стоять: прочитать из них нечего
  uint8_t cards;            // EVO_CARD_...: какую музыку сыграют. SAA1099 здесь не бывает: из неё ничего нельзя прочитать
  uint8_t ay_count;
  uint8_t gs_pages;         // General Sound: страниц памяти по 32 КБ
  uint8_t old;              // эти карты стоят, но OS.SPG, которая сейчас работает в Evo, говорить с ними ещё не умеет
};
// Узнать, какие карты стоят. General Sound после включения Evo просыпается не сразу: первые секунды её ждут.
uint8_t find_cards(Orders& orders, Cards& found);

}  // namespace evo
