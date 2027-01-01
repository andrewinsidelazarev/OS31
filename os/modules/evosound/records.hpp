// Музыка на языке OS.SPG: записи (PROTOCOL.md, «Музыка»), очередь из них и копия регистров.
#pragma once
#include "cards.hpp"
#include "evo_sound.h"

namespace evo {

enum : uint8_t { RecordWait = 0, RecordAy = 1, RecordFm = 2, RecordPort = 3, RecordSaa = 4, RecordOpl0 = 5, RecordOpl1 = 6, RecordWave = 7, RecordMidi = 8, RecordEnd = 0xFF };

// Записи, готовые к отправке; одинаковые подряд собираются в одну.
class Records {
 public:
  void clear();
  void write(uint8_t chip, uint8_t reg, uint8_t value);  // chip — SOUND_AY0…SOUND_WAVE
  void midi(const uint8_t* bytes, size_t size);          // синтезатору MIDI
  void wait(uint8_t ticks);
  void end();
  void unselect() { select_ = -1; }                      // какая микросхема выбрана, больше не известно
  size_t size() const { return last_ - first_; }
  // Не больше limit байтов, целыми записями. take — убрать их из очереди.
  const uint8_t* data() const { return data_ + first_; }
  size_t whole(size_t limit) const;
  void take(size_t bytes);

  static size_t length(const uint8_t* record);
  static constexpr size_t capacity = 4096;               // кусок приказа, сброс всех микросхем и все их громкости

 private:
  void add(const uint8_t* bytes, size_t size);
  void select(uint8_t value);
  void pair(uint8_t kind, uint8_t reg, uint8_t value);
  static constexpr size_t none = ~size_t(0);
  uint8_t data_[capacity];
  size_t first_ = 0, last_ = 0;
  size_t open_ = none;                                   // где начинается запись, которую можно дополнить
  int select_ = -1;                                      // последнее, что писали в FFFD для выбора микросхемы
};

// Регистры одной микросхемы или банка: что в них записано и записано ли вообще.
struct Bank {
  uint8_t value[256], written[32];
  void put(uint8_t reg, uint8_t v) { value[reg] = v; written[reg >> 3] |= static_cast<uint8_t>(1 << (reg & 7)); }
  bool has(uint8_t reg) const { return written[reg >> 3] >> (reg & 7) & 1; }
};

// Что песня записала во все микросхемы.
struct Chips {
  Bank banks[SOUND_WAVE + 1];
  uint8_t keys[2][4];                                    // YM2203, регистр 28: ноты каждого канала
  uint8_t last;                                          // с какой микросхемой работала
  void put(uint8_t chip, uint8_t reg, uint8_t value);
};

}  // namespace evo
