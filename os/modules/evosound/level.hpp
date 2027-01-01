// Громкость песни на звуковых картах.
//
// Регулятора громкости на всю микросхему нет почти ни у одной. Сделать тише — значит уменьшить числа, которые песня пишет в регистры
// громкости. Песня об этом не знает и пишет полные; Level на пути к Evo подменяет их. Что песня записала раньше, лежит в копии регистров
// (Chips): громкость сменили — по ней пишется заново всё, что уже стоит в микросхемах (again).
//
// FM. У YM2203 и OPL своя громкость у каждого оператора, но слышны не все: остальные меняют тембр слышимых, и трогать их нельзя. Кто
// слышен, решает схема соединения канала; песня её сменила — громкости этого канала пишутся заново.
//
// AY. Голос, громкость которого ведёт огибающая, играет во всю силу: ослабить её у микросхемы нечем. Выключить можно.
//
// OPL4. У неё регулятор есть: смеситель FM и волн.
//
// Синтезатор MIDI. Тоже есть — общая громкость, особым сообщением: его посылает Music, а число для него — midi().
#pragma once
#include "records.hpp"

namespace evo {

class Level {
 public:
  void open(bool waves) { waves_ = waves; }  // новая песня; waves — у карты есть смеситель OPL4. Громкость остаётся прежней
  static float gain(uint32_t percent);       // 0–100 → во сколько раз тише
  bool set(uint32_t percent);                // 0–100, та же кривая, что у службы звука. true — сменилась: позвать again
  // Песня пишет в регистр: запомнить в chips и отдать записью; число громкости в ней — нынешнее.
  void write(Chips& chips, uint8_t chip, uint8_t reg, uint8_t value, Records& to) const;
  void again(const Chips& chips, Records& to) const;
  uint8_t midi() const;                      // общая громкость синтезатора MIDI, 0–127
  // Что должно стоять в этом регистре при нынешней громкости.
  uint8_t value(const Chips& chips, uint8_t chip, uint8_t reg) const;

 private:
  static uint32_t audible(const Chips& chips, uint8_t chip);
  void operators(const Chips& chips, uint8_t chip, uint32_t which, Records& to) const;
  bool waves_ = false;
  uint32_t percent_ = 100;
  uint8_t down_ = 0;                 // насколько тише, шагами по 0,75 дБ
  float gain_ = 1;                   // то же множителем
};

}  // namespace evo
