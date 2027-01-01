#include "records.hpp"
#include <string.h>

namespace evo {
namespace {
constexpr uint8_t pairs_limit = 120;  // запись — это одно прерывание: длинной ей быть незачем
}  // namespace

// ---- Очередь записей ----

size_t Records::length(const uint8_t* record) {
  switch (record[0]) {
    case RecordWait: return 2;
    case RecordPort: return 4;
    case RecordEnd: return 1;
    case RecordMidi: return 2u + record[1];
  }
  return 2 + record[1] * 2u;
}

void Records::clear() {
  first_ = last_ = 0;
  open_ = none;
  select_ = -1;
}
void Records::add(const uint8_t* bytes, size_t size) {
  if (size > capacity - last_) return;  // не бывает: новых не готовят, пока эти не ушли
  memcpy(data_ + last_, bytes, size);
  last_ += size;
}

void Records::select(uint8_t value) {
  if (select_ == value) return;
  select_ = value;
  open_ = none;
  const uint8_t record[] = {RecordPort, port_ay_reg & 0xFF, port_ay_reg >> 8, value};
  add(record, sizeof record);
}
void Records::pair(uint8_t kind, uint8_t reg, uint8_t value) {
  if (open_ == none || data_[open_] != kind || data_[open_ + 1] == pairs_limit) {
    open_ = last_;
    const uint8_t head[] = {kind, 0};
    add(head, sizeof head);
  }
  const uint8_t body[] = {reg, value};
  add(body, sizeof body);
  ++data_[open_ + 1];
}
void Records::write(uint8_t chip, uint8_t reg, uint8_t value) {
  switch (chip) {
    case SOUND_AY0: case SOUND_AY1: select(select_ay[chip - SOUND_AY0]); pair(RecordAy, reg, value); break;
    case SOUND_FM0: case SOUND_FM1: select(select_fm[chip - SOUND_FM0]); pair(RecordFm, reg, value); break;
    case SOUND_SAA: select(select_saa); pair(RecordSaa, reg, value); break;
    case SOUND_OPL0: pair(RecordOpl0, reg, value); break;
    case SOUND_OPL1: pair(RecordOpl1, reg, value); break;
    case SOUND_WAVE: pair(RecordWave, reg, value); break;
  }
}
// Провод синтезатора — вывод второй микросхемы AY, поэтому выбрать надо её.
void Records::midi(const uint8_t* bytes, size_t size) {
  select(select_ay[1]);
  if (open_ == none || data_[open_] != RecordMidi || data_[open_ + 1] + size > pairs_limit) {
    open_ = last_;
    const uint8_t head[] = {RecordMidi, 0};
    add(head, sizeof head);
  }
  add(bytes, size);
  data_[open_ + 1] = static_cast<uint8_t>(data_[open_ + 1] + size);
}
void Records::wait(uint8_t ticks) {
  open_ = none;
  const uint8_t record[] = {RecordWait, ticks};
  add(record, sizeof record);
}
void Records::end() {
  open_ = none;
  const uint8_t record = RecordEnd;
  add(&record, 1);
}

size_t Records::whole(size_t limit) const {
  size_t bytes = 0;
  while (first_ + bytes < last_) {
    const size_t next = bytes + length(data_ + first_ + bytes);
    if (next > limit) break;
    bytes = next;
  }
  return bytes;
}
void Records::take(size_t bytes) {
  first_ += bytes;
  open_ = none;  // последняя запись могла уйти: дополнять её уже нельзя
  memmove(data_, data_ + first_, last_ - first_);
  last_ -= first_;
  first_ = 0;
}

// ---- Копия регистров ----

void Chips::put(uint8_t chip, uint8_t reg, uint8_t value) {
  if (chip > SOUND_WAVE) return;
  banks[chip].put(reg, value);
  last = chip;
  if ((chip == SOUND_FM0 || chip == SOUND_FM1) && reg == 0x28) keys[chip - SOUND_FM0][value & 3] = value;  // номер канала — в самом значении
}

}  // namespace evo
