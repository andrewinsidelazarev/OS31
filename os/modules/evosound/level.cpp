#include "level.hpp"
#include <math.h>
#include <initializer_list>

namespace evo {
namespace {
constexpr uint8_t silence = 127;
bool is_fm(uint8_t chip) { return chip == SOUND_FM0 || chip == SOUND_FM1; }
bool is_opl(uint8_t chip) { return chip == SOUND_OPL0 || chip == SOUND_OPL1; }
}  // namespace

float Level::gain(uint32_t percent) {
  const float part = static_cast<float>(percent) / 100;
  return part * part * part;
}

bool Level::set(uint32_t percent) {
  if (percent == percent_) return false;
  percent_ = percent;
  gain_ = gain(percent);
  // 0,9173 — это −0,75 дБ. Считать начинаем с половины шага: так выходит ближайшее.
  down_ = 0;
  for (float at = 0.9577f; at > gain_ && down_ < silence; at *= 0.9173f) ++down_;
  return true;
}

// Синтезатор возводит число громкости в квадрат, поэтому здесь — корень.
uint8_t Level::midi() const { return static_cast<uint8_t>(127 * sqrtf(gain_) + 0.5f); }

// Слышимые операторы: разряд n — регистр 40+n.
uint32_t Level::audible(const Chips& chips, uint8_t chip) {
  uint32_t found = 0;
  if (is_fm(chip)) {
    // Операторы стоят в регистрах в порядке 1, 3, 2, 4. По схеме (регистры B0–B2) слышны: четвёртый; он и второй; все, кроме первого; все.
    constexpr uint8_t schemes[8] = {8, 8, 8, 8, 12, 14, 14, 15};
    for (int channel = 0; channel < 3; ++channel) {
      const uint8_t scheme = schemes[chips.banks[chip].value[0xB0 + channel] & 7];
      for (int i = 0; i < 4; ++i) if (scheme >> i & 1) found |= 1u << (i * 4 + channel);
    }
  }
  if (is_opl(chip)) {
    const Bank& bank = chips.banks[chip];
    const Bank& control = chips.banks[SOUND_OPL1];
    const int bank_number = chip - SOUND_OPL0;
    const bool drums = !bank_number && bank.value[0xBD] & 0x20;
    const uint8_t fours = control.value[5] & 1 ? control.value[4] >> (bank_number * 3) & 7 : 0;  // каналы из четырёх операторов
    for (int i = 0; i < 22; ++i) {
      if ((i & 7) >= 6) continue;                                   // у оператора 18 мест с дырами
      const int channel = i / 8 * 3 + (i & 7) % 3;
      const bool second = (i & 7) >= 3;
      bool heard = second || bank.value[0xC0 + channel] & 1;        // два рядом (разряд 0) или первый внутри второго
      if (drums && channel >= 7) heard = true;                      // четыре ударных — по оператору на каждый
      if (channel < 6 && fours >> channel % 3 & 1) {
        // Операторы: 1 и 2 — у младшего канала пары, 3 и 4 — у старшего; схема — из двух разрядов.
        constexpr uint8_t schemes[4] = {8, 9, 10, 13};
        const int low = channel % 3, scheme = (bank.value[0xC0 + low] & 1) | (bank.value[0xC3 + low] & 1) << 1;
        heard = schemes[scheme] >> ((channel >= 3 ? 2 : 0) + second) & 1;
      }
      if (heard) found |= 1u << i;
    }
  }
  return found;
}

uint8_t Level::value(const Chips& chips, uint8_t chip, uint8_t reg) const {
  const uint8_t value = chips.banks[chip].value[reg];
  if (!down_) return value;
  const uint8_t coarse = (down_ + 2) / 4;                           // шагами по 3 дБ
  if (chip <= SOUND_FM1 && reg >= 8 && reg <= 10) {
    if (value & 0x10) return down_ == silence ? 0 : value;          // громкость ведёт огибающая
    return (value & 15) > coarse ? (value & 15) - coarse : 0;
  }
  if (chip == SOUND_SAA && reg < 6) {
    const auto quiet = [this](int part) { return static_cast<uint8_t>(static_cast<float>(part) * gain_ + 0.5f); };
    return static_cast<uint8_t>(quiet(value >> 4) << 4 | quiet(value & 15));
  }
  if (chip == SOUND_WAVE && waves_ && (reg == 0xF8 || reg == 0xF9)) {
    // По три разряда на сторону, шаг 3 дБ, 7 — тишина.
    const auto quiet = [&](int part) { return part == 7 || down_ == silence ? 7 : part + coarse < 7 ? part + coarse : 6; };
    return static_cast<uint8_t>(quiet(value >> 3 & 7) << 3 | quiet(value & 7));
  }
  const bool fm = is_fm(chip);
  if ((fm || (is_opl(chip) && !waves_)) && reg >= 0x40 && reg < (fm ? 0x50 : 0x56) && audible(chips, chip) >> (reg - 0x40) & 1) {
    const uint8_t limit = fm ? 0x7F : 0x3F;                         // это ослабление: больше — тише
    const int quiet = (value & limit) + down_;
    return static_cast<uint8_t>((value & ~limit) | (quiet < limit ? quiet : limit));
  }
  return value;
}

void Level::operators(const Chips& chips, uint8_t chip, uint32_t which, Records& to) const {
  for (int i = 0; i < 22; ++i)
    if (which >> i & 1 && chips.banks[chip].has(static_cast<uint8_t>(0x40 + i))) to.write(chip, static_cast<uint8_t>(0x40 + i), this->value(chips, chip, static_cast<uint8_t>(0x40 + i)));
}

void Level::write(Chips& chips, uint8_t chip, uint8_t reg, uint8_t value, Records& to) const {
  if (chip > SOUND_WAVE) return;
  const bool opl = is_opl(chip);
  const bool scheme = down_ && (is_fm(chip) ? reg >= 0xB0 && reg <= 0xB2
                                            : opl && !waves_ && ((reg >= 0xC0 && reg <= 0xC8) || reg == 0xBD || (chip == SOUND_OPL1 && (reg == 4 || reg == 5))));
  const uint8_t first = opl ? static_cast<uint8_t>(SOUND_OPL0) : chip, last = opl ? static_cast<uint8_t>(SOUND_OPL1) : chip;
  const uint32_t before[2] = {scheme ? audible(chips, first) : 0, scheme ? audible(chips, last) : 0};
  chips.put(chip, reg, value);
  to.write(chip, reg, this->value(chips, chip, reg));
  if (!scheme) return;
  for (uint8_t one = first; one <= last; ++one) operators(chips, one, before[one - first] ^ audible(chips, one), to);
}

void Level::again(const Chips& chips, Records& to) const {
  const auto put = [&](uint8_t chip, uint8_t reg) { if (chips.banks[chip].has(reg)) to.write(chip, reg, this->value(chips, chip, reg)); };
  for (uint8_t chip = SOUND_AY0; chip <= SOUND_FM1; ++chip) {
    for (uint8_t reg = 8; reg <= 10; ++reg) put(chip, reg);
    if (is_fm(chip)) operators(chips, chip, audible(chips, chip), to);
  }
  for (uint8_t reg = 0; reg < 6; ++reg) put(SOUND_SAA, reg);
  if (waves_) for (const uint8_t reg : {0xF8, 0xF9}) put(SOUND_WAVE, reg);
  else for (const uint8_t chip : {SOUND_OPL0, SOUND_OPL1}) operators(chips, chip, audible(chips, chip), to);
}

}  // namespace evo
