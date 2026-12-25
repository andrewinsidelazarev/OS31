#include "music.hpp"
#include <string.h>
#include <initializer_list>
#include "env.hpp"

namespace evo {
namespace {

// Записи OS.SPG.
enum : uint8_t { RecordWait = 0, RecordAy = 1, RecordFm = 2, RecordPort = 3, RecordSaa = 4, RecordOpl0 = 5, RecordOpl1 = 6, RecordWave = 7, RecordEnd = 0xFF };
constexpr uint8_t pairs_limit = 120;  // запись — это одно прерывание: длинной ей быть незачем
constexpr uint8_t stream_cards = EVO_CARD_AY | EVO_CARD_FM | EVO_CARD_SAA | EVO_CARD_OPL4;

}  // namespace

// ---- Очередь записей ----

size_t Records::length(const uint8_t* record) {
  switch (record[0]) {
    case RecordWait: return 2;
    case RecordPort: return 4;
    case RecordEnd: return 1;
  }
  return 2 + record[1] * 2u;
}

void Records::clear() {
  first_ = last_ = 0;
  open_ = none;
  select_ = -1;
}
void Records::add(const uint8_t* bytes, size_t size) {
  if (size > capacity - last_) return;  // не бывает: берут записи, только пока очередь короче accept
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
void Records::wait(uint32_t ticks) {
  open_ = none;
  while (ticks) {
    const uint32_t part = ticks < 255 ? ticks : 255;
    const uint8_t record[] = {RecordWait, static_cast<uint8_t>(part)};
    add(record, sizeof record);
    ticks -= part;
  }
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
  if (first_ < accept / 2 && first_ != last_) return;
  memmove(data_, data_ + first_, last_ - first_);
  last_ -= first_;
  first_ = 0;
}

// ---- Копия регистров ----

void Registers::apply(const uint8_t* record) {
  const uint8_t kind = record[0];
  if (kind == RecordPort) {
    if (get16(record + 1) == port_ay_reg) select_ = record[3];
    return;
  }
  if (kind < RecordAy || kind > RecordWave) return;
  const int chip = select_ & 1 ? 0 : 1;  // FF, F9 — первая микросхема; FE, F8 — вторая
  Bank& bank = kind <= RecordFm ? banks_[chip] : banks_[kind - RecordSaa + 2];
  for (uint8_t i = 0; i < record[1]; ++i) {
    const uint8_t reg = record[2 + i * 2], value = record[3 + i * 2];
    bank.put(reg, value);
    if (kind == RecordFm && reg == 0x28) keys_[chip][value & 3] = value;  // номер канала — в самом значении
  }
}

void Registers::restore(Script& script, uint8_t cards) const {
  if (cards & (EVO_CARD_AY | EVO_CARD_FM)) {
    const bool fm = cards & EVO_CARD_FM;
    for (int chip = 1; chip >= 0; --chip) {
      script.out(port_ay_reg, fm ? select_fm[chip] : select_ay[chip]);
      for (uint8_t reg = 8; reg <= 10; ++reg) {
        if (!banks_[chip].has(reg)) continue;
        if (fm) script.fm(reg, banks_[chip].value[reg]);
        else script.out(port_ay_reg, reg).out(port_ay_data, banks_[chip].value[reg]);
      }
      for (int channel = 0; fm && channel < 3; ++channel) if (keys_[chip][channel] >> 4) script.fm(0x28, keys_[chip][channel]);
    }
  }
  if (cards & EVO_CARD_SAA) {
    script.out(port_ay_reg, select_saa);
    for (const uint8_t reg : {0, 1, 2, 3, 4, 5, 0x1C}) if (banks_[2].has(reg)) script.out(port_saa_reg, reg).out(port_saa_data, banks_[2].value[reg]);
  }
  if (cards & EVO_CARD_OPL4) {
    for (uint8_t bank = 0; bank < 2; ++bank)
      for (uint8_t reg = 0xB0; reg <= 0xB8; ++reg) if (banks_[3 + bank].has(reg)) script.opl(bank, reg, banks_[3 + bank].value[reg]);
    if (banks_[3].has(0xBD)) script.opl(0, 0xBD, banks_[3].value[0xBD]);
    for (uint8_t reg = 0x68; reg < 0x68 + 24; ++reg) if (banks_[5].has(reg)) script.wave(reg, banks_[5].value[reg]);
  }
  if (cards & (EVO_CARD_AY | EVO_CARD_FM | EVO_CARD_SAA)) script.out(port_ay_reg, select_);  // какую микросхему выбрала музыка перед паузой
}

// ---- Песня ----

uint8_t Music::fail(uint8_t error) {
  env::print(env::Warning, "music: %s", result_text(error));
  view_.state = SOUND_IS_FAILED;
  view_.error = error;
  return error;
}

// Прошлая песня оставила в микросхемах свои голоса и режимы. Ноты OS.SPG выключила, остальное — здесь.
void Music::reset_chips() {
  if (cards_ & EVO_CARD_FM) {
    for (const uint8_t chip : {SOUND_FM1, SOUND_FM0}) {
      records_.write(chip, 0x27, 0x30);  // режим каналов обычный, таймеры стоят
      for (uint8_t channel = 0; channel < 3; ++channel) records_.write(chip, 0x28, channel);
      for (uint8_t reg = 0x40; reg < 0x50; ++reg) {
        if ((reg & 3) == 3) continue;    // каналов три: каждый четвёртый регистр пуст
        records_.write(chip, reg, 0x7F);         // громкость операторов — нулевая
        records_.write(chip, reg + 0x40, 0x0F);  // затухание — самое быстрое
        records_.write(chip, reg + 0x50, 0);     // SSG-EG выключен
      }
    }
  }
  if (cards_ & (EVO_CARD_AY | EVO_CARD_FM)) {
    const uint8_t first = cards_ & EVO_CARD_FM ? SOUND_FM0 : SOUND_AY0;
    for (const uint8_t chip : {static_cast<uint8_t>(first + 1), first}) {
      records_.write(chip, 7, 0x3F);
      for (const uint8_t reg : {8, 9, 10, 0, 1, 2, 3, 4, 5, 6, 11, 12, 13}) records_.write(chip, reg, 0);
    }
  }
  if (cards_ & EVO_CARD_SAA) {
    for (const uint8_t reg : {0, 1, 2, 3, 4, 5, 0x14, 0x15, 0x18, 0x19}) records_.write(SOUND_SAA, reg, 0);
    for (const uint8_t value : {2, 0, 1}) records_.write(SOUND_SAA, 0x1C, value);  // сбросить генераторы, отпустить, включить звук
  }
  if (cards_ & EVO_CARD_OPL4) {
    records_.write(SOUND_OPL1, 0x05, 0x03);  // банк 1 и волны видны только в этом режиме
    records_.write(SOUND_OPL1, 0x04, 0);     // каналы из двух операторов
    for (const uint8_t bank : {SOUND_OPL0, SOUND_OPL1}) {
      for (uint8_t i = 0; i < 9; ++i) { records_.write(bank, 0xB0 + i, 0); records_.write(bank, 0xC0 + i, 0x30); }
      for (uint8_t i = 0; i < 22; ++i) {
        if ((i & 7) >= 6) continue;          // у оператора 18 мест с дырами
        records_.write(bank, 0x40 + i, 0x3F);
        records_.write(bank, 0x60 + i, 0xFF);
        records_.write(bank, 0x80 + i, 0xFF);
        records_.write(bank, 0xE0 + i, 0);
      }
    }
    for (const uint8_t reg : {0xBD, 0x08, 0x01}) records_.write(SOUND_OPL0, reg, 0);
    records_.write(SOUND_WAVE, 0xF8, 0x1B);  // громкость FM −9 дБ и волн 0 дБ — как после включения
    records_.write(SOUND_WAVE, 0xF9, 0);
    records_.write(SOUND_OPL1, 0x05, 0);
  }
}

uint8_t Music::open(uint8_t cards, uint32_t rate, uint32_t period) {
  stop();
  if (!cards || cards & ~stream_cards || !rate || rate > rate_limit) return EVO_E_PARAM;
  session_ = orders_.session();
  cards_ = cards;
  rate_ = rate;
  // Трекеру с его 50 Гц хватит тиков по 2,56 мс, а музыке, что пишет в регистры когда угодно, нужны почаще.
  step_ = period >= rate / 100 ? 40 : 20;
  time_ = tick_ = 0;
  ended_ = started_ = false;
  history_last_ = history_first_ = group_tick_ = 0;
  registers_ = {};
  view_ = {};
  if (!session_) return fail(EVO_E_SESSION);
  MusicStatus status = {};
  uint8_t result = orders_.sound_open(cards_, step_);
  if (result == EVO_OK) result = orders_.sound_control(EVO_SOUND_ASK, &status);
  if (result != EVO_OK) return fail(result);
  free_ = status.free;
  reset_chips();
  view_.state = SOUND_IS_PAUSED;
  return EVO_OK;
}

// Память OPL4 доступна через её волновую часть. Регистр 2, разряд 0 — «доступ к памяти»; 3, 4, 5 — адрес; 6 — байт,
// адрес растёт сам.
uint8_t Music::memory(uint32_t address, const uint8_t* data, size_t size) {
  if (view_.state != SOUND_IS_PAUSED || started_ || !(cards_ & EVO_CARD_OPL4) || address + size > 0x400000) return EVO_E_PARAM;
  // Регистр 2: разряд 0 — доступ к памяти, 10 — заголовки звуков от 384-го лежат в памяти карты, а не в ПЗУ.
  script_.opl(1, 0x05, 0x03).wave(0x02, 0x11).wave(0x03, static_cast<uint8_t>(address >> 16 & 0x3F));
  script_.wave(0x04, static_cast<uint8_t>(address >> 8)).wave(0x05, static_cast<uint8_t>(address)).out(port_wave_reg, 0x06);
  uint8_t result = script_.run(orders_);
  while (result == EVO_OK && size) {
    const size_t part = size < script_.block_room() ? size : script_.block_room();
    result = script_.block(port_wave_data, port_opl_reg[0], opl_busy, 0, data, part).run(orders_);
    data += part;
    size -= part;
  }
  if (result == EVO_OK) result = script_.wave(0x02, 0x10).opl(1, 0x05, 0x00).run(orders_);
  return result == EVO_OK ? result : fail(result);
}

bool Music::put(const sound_item& item) {
  if (ended_) return true;  // после конца песни записей не бывает
  if (records_.size() >= Records::accept) return false;
  if (item.chip == SOUND_WAIT) {
    uint64_t units = item.reg | item.value << 8 | static_cast<uint32_t>(item.extra) << 16;
    if (units > static_cast<uint64_t>(rate_) * wait_limit) units = static_cast<uint64_t>(rate_) * wait_limit;
    time_ += units;
    // Строка экрана — 64 мкс, это 15625 строк в секунду.
    const uint64_t tick = time_ * 15625 / (static_cast<uint64_t>(rate_) * step_);
    if (tick != tick_) records_.wait(static_cast<uint32_t>(tick - tick_));
    tick_ = tick;
  } else if (item.chip == SOUND_END) {
    records_.end();
    ended_ = true;
  } else {
    records_.write(item.chip, item.reg, item.value);
  }
  return true;
}

uint8_t Music::fill(bool all) {
  while (view_.state == SOUND_IS_PLAYING || view_.state == SOUND_IS_PAUSED) {
    if (!all && !ended_ && records_.size() < chunk) break;
    const size_t bytes = records_.whole(chunk);
    if (!bytes || bytes > free_ || history_last_ - history_first_ + bytes > history_size) break;
    MusicStatus status = {};
    const uint8_t result = orders_.sound_put(records_.data(), bytes, &status);
    if (result != EVO_OK) return fail(result);
    for (size_t i = 0; i < bytes; ++i) history_[history_last_++ % history_size] = records_.data()[i];
    records_.take(bytes);
    take(status);
  }
  return EVO_OK;
}

// Сыграно ticks тиков: их записи — из истории в копию регистров. Записи тика S сыграны, если S < ticks.
void Music::settle(uint32_t ticks) {
  uint8_t record[2 + 255 * 2];
  while (history_first_ != history_last_ && group_tick_ < ticks) {
    record[0] = history_[history_first_ % history_size];
    record[1] = history_[(history_first_ + 1) % history_size];
    const size_t size = Records::length(record);
    for (size_t i = 0; i < size; ++i) record[i] = history_[(history_first_ + i) % history_size];
    history_first_ += static_cast<uint32_t>(size);
    if (record[0] == RecordWait) group_tick_ += record[1];
    else registers_.apply(record);
  }
}

void Music::take(const MusicStatus& status) {
  free_ = status.free;
  settle(status.ticks);
  view_.missed = status.missed;
  view_.position = static_cast<uint32_t>(static_cast<uint64_t>(status.ticks) * step_ * 64 / 1000);
}

uint8_t Music::play() {
  if (view_.state == SOUND_IS_PLAYING) return EVO_OK;
  if (view_.state != SOUND_IS_PAUSED) return EVO_E_PARAM;
  if (orders_.session() != session_) return fail(EVO_E_SESSION);
  uint8_t result = fill(true);
  if (result != EVO_OK) return result;
  if (started_) {
    registers_.restore(script_, cards_);
    if (script_.size()) result = script_.run(orders_);
  }
  MusicStatus status = {};
  if (result == EVO_OK) result = orders_.sound_control(EVO_SOUND_PLAY, &status);
  if (result != EVO_OK) return fail(result);
  started_ = true;
  take(status);
  view_.state = SOUND_IS_PLAYING;
  return EVO_OK;
}

uint8_t Music::pause() {
  if (view_.state == SOUND_IS_PAUSED) return EVO_OK;
  if (view_.state != SOUND_IS_PLAYING) return EVO_E_PARAM;
  if (orders_.session() != session_) return fail(EVO_E_SESSION);
  MusicStatus status = {};
  const uint8_t result = orders_.sound_control(EVO_SOUND_PAUSE, &status);
  if (result != EVO_OK) return fail(result);
  take(status);
  view_.state = status.state == EVO_SOUND_FINISHED ? SOUND_IS_FINISHED : SOUND_IS_PAUSED;
  return EVO_OK;
}

void Music::stop() {
  if (view_.state != SOUND_IS_CLOSED && session_ && orders_.session() == session_) {
    MusicStatus status;
    orders_.sound_control(EVO_SOUND_STOP, &status);
  }
  session_ = 0;
  records_.clear();
  view_.state = SOUND_IS_CLOSED;
}

uint8_t Music::pump() {
  if (view_.state != SOUND_IS_PLAYING && view_.state != SOUND_IS_PAUSED) return EVO_OK;
  if (orders_.session() != session_) return fail(EVO_E_SESSION);
  MusicStatus status = {};
  const uint8_t result = orders_.sound_control(EVO_SOUND_ASK, &status);
  if (result != EVO_OK) return fail(result);
  take(status);
  if (status.state == EVO_SOUND_FINISHED) { view_.state = SOUND_IS_FINISHED; return EVO_OK; }
  // OS.SPG сама закрывает музыку, если музыкальный приказ послал кто-то ещё; «неизвестная запись» — наша ошибка.
  if (status.state != EVO_SOUND_PLAYING && status.state != EVO_SOUND_PAUSED) return fail(EVO_E_ORDER);
  return fill(true);
}

}  // namespace evo
