#include "music.hpp"
#include <initializer_list>
#include "env.hpp"

namespace evo {
namespace {

constexpr uint8_t stream_cards = EVO_CARD_AY | EVO_CARD_FM | EVO_CARD_SAA | EVO_CARD_OPL4;
constexpr uint8_t open_midi = 0x20;             // синтезатор MIDI в приказе SND_OPEN: там этот разряд свободен
constexpr uint32_t tick_bytes = 6;              // байтов MIDI на тик: 1,9 мс из 2,56
constexpr uint32_t midi_tune = 8;               // тиков, 20 мс: синтезатор меняет свои эффекты
constexpr uint32_t midi_wake = 40;              // тиков, десятая доля секунды: синтезатор сбрасывается

// Запись очереди «кусок сообщения о громкости», reg — какой из трёх. В потоке проигрывателя такой не бывает.
constexpr uint8_t level_part = SOUND_MIDI;

uint32_t ticks_of(const sound_item& wait) { return wait.reg | wait.value << 8 | static_cast<uint32_t>(wait.extra) << 16; }
void put_ticks(sound_item& wait, uint32_t ticks) {
  wait = {SOUND_WAIT, static_cast<uint8_t>(ticks), static_cast<uint8_t>(ticks >> 8), static_cast<uint8_t>(ticks >> 16)};
}

sound_item ticks_item(uint32_t ticks) { sound_item item; put_ticks(item, ticks); return item; }
uint32_t midi_size(const sound_item& item) { return item.chip > SOUND_MIDI && item.chip <= SOUND_MIDI + 3 ? item.chip - SOUND_MIDI : 0u; }

}  // namespace

// Прошлая песня оставила в микросхемах свои голоса и режимы. Ноты OS.SPG выключила, остальное — здесь.
void Music::reset_chips() {
  const auto put = [this](uint8_t chip, uint8_t reg, uint8_t value) { level_.write(ready_, chip, reg, value, records_); };
  if (cards_ & EVO_CARD_FM) {
    for (const uint8_t chip : {SOUND_FM1, SOUND_FM0}) {
      put(chip, 0x27, 0x30);  // режим каналов обычный, таймеры стоят
      for (uint8_t channel = 0; channel < 3; ++channel) put(chip, 0x28, channel);
      for (uint8_t reg = 0x40; reg < 0x50; ++reg) {
        if ((reg & 3) == 3) continue;    // каналов три: каждый четвёртый регистр пуст
        put(chip, reg, 0x7F);         // громкость операторов — нулевая
        put(chip, reg + 0x40, 0x0F);  // затухание — самое быстрое
        put(chip, reg + 0x50, 0);     // SSG-EG выключен
      }
    }
  }
  if (cards_ & (EVO_CARD_AY | EVO_CARD_FM)) {
    const uint8_t first = cards_ & EVO_CARD_FM ? SOUND_FM0 : SOUND_AY0;
    for (const uint8_t chip : {static_cast<uint8_t>(first + 1), first}) {
      put(chip, 7, 0x3F);
      for (const uint8_t reg : {8, 9, 10, 0, 1, 2, 3, 4, 5, 6, 11, 12, 13}) put(chip, reg, 0);
    }
  }
  if (cards_ & EVO_CARD_SAA) {
    for (const uint8_t reg : {0, 1, 2, 3, 4, 5, 0x14, 0x15, 0x18, 0x19}) put(SOUND_SAA, reg, 0);
    for (const uint8_t value : {2, 0, 1}) put(SOUND_SAA, 0x1C, value);  // сбросить генераторы, отпустить, включить звук
  }
  if (cards_ & EVO_CARD_OPL4) {
    put(SOUND_OPL1, 0x05, 0x03);  // банк 1 и волны видны только в этом режиме
    put(SOUND_OPL1, 0x04, 0);     // каналы из двух операторов
    for (const uint8_t bank : {SOUND_OPL0, SOUND_OPL1}) {
      for (uint8_t i = 0; i < 9; ++i) { put(bank, 0xB0 + i, 0); put(bank, 0xC0 + i, 0x30); }
      for (uint8_t i = 0; i < 22; ++i) {
        if ((i & 7) >= 6) continue;          // у оператора 18 мест с дырами
        put(bank, 0x40 + i, 0x3F);
        put(bank, 0x60 + i, 0xFF);
        put(bank, 0x80 + i, 0xFF);
        put(bank, 0xE0 + i, 0);
      }
    }
    for (const uint8_t reg : {0xBD, 0x08, 0x01}) put(SOUND_OPL0, reg, 0);
    if (waves_) {
      put(SOUND_WAVE, 0xF8, 0x1B);  // громкость FM −9 дБ и волн 0 дБ — как после включения
      put(SOUND_WAVE, 0xF9, 0);
    }
    put(SOUND_OPL1, 0x05, 0);
  }
  if (midi()) {
    // Провод синтезатора — вывод порта A второй AY. В покое на нём 1: сначала число, потом «порт — выход».
    put(SOUND_AY1, 14, 0xFF);
    put(SOUND_AY1, 7, 0x7F);
  }
}

// Начало очереди: сброс в General MIDI, общая громкость и эффекты. Прошлая песня могла настроить синтезатор под себя.
//
// ЭКВАЛАЙЗЕР после сброса включён и поднимает басы и верха на 6 дБ, то есть вдвое. В плотной песне такая сумма уже не помещается, и звук
// хрипит. Выключаем его; заодно синтезатор отдаёт его голоса нотам: их сразу звучит 48, а не 38. Реверберацию и хорус оставляем.
// Это особый параметр Dream 375F, его выбирают ручками 99 и 98, а число даёт ручка 6. Потом говорим «не выбран никакой»: песня может
// тронуть ручку 6 сама, а число 45 у этого параметра — полный сброс.
void Music::reset_midi() {
  push(ticks_item(1));                                          // провод только что стал выходом: пусть синтезатор увидит покой
  push({SOUND_MIDI + 3, 0xF0, 0x7E, 0x7F});
  push({SOUND_MIDI + 3, 0x09, 0x01, 0xF7});
  push(ticks_item(midi_wake));
  push({level_part, 0, 0, 0});
  push({level_part, 1, 0, 0});
  push(ticks_item(1));
  push({level_part, 2, 0, 0});
  push(ticks_item(1));
  constexpr uint8_t effects[][2] = {{99, 0x37}, {98, 0x5F}, {6, 0x30}, {101, 127}, {100, 127}};
  constexpr uint32_t count = sizeof effects / sizeof effects[0], pair = tick_bytes / 3;
  for (uint32_t i = 0; i < count; ++i) {
    if (i && i % pair == 0) push(ticks_item(1));
    push({SOUND_MIDI + 3, 0xB0, effects[i][0], effects[i][1]});
  }
  push(ticks_item(midi_tune));
  intro_ = 1 + midi_wake + 2 + (count - 1) / pair + midi_tune;
  tick_ = intro_;
}

// Сообщение о громкости — первым в очередь. Оно занимает два тика; чтобы песня от него не отстала, следующие ожидания отдают по
// лишнему тику.
void Music::louder_first() {
  for (uint32_t i = first_; i != last_ && i - first_ < 16; ++i)
    if (queue_[i % queue_size].chip == level_part && queue_[i % queue_size].reg == 2) return;  // громкость ещё не сказана: скажется новая
  if (special_) { louder_ = true; return; }                     // посреди особого сообщения нельзя: в следующий раз
  uint32_t owed = 2;
  for (uint32_t i = first_; i != last_ && owed; ++i) {
    sound_item& item = queue_[i % queue_size];
    if (item.chip != SOUND_WAIT) continue;
    const uint32_t ticks = ticks_of(item), given = ticks - 1 < owed ? ticks - 1 : owed;
    put_ticks(item, ticks - given);
    owed -= given;
  }
  tick_ += owed;
  const sound_item message[] = {{level_part, 0, 0, 0}, {level_part, 1, 0, 0}, ticks_item(1), {level_part, 2, 0, 0}, ticks_item(1)};
  constexpr uint32_t count = sizeof message / sizeof message[0];
  first_ -= count;
  for (uint32_t i = 0; i < count; ++i) queue_[(first_ + i) % queue_size] = message[i];
  next_ = first_;
}

uint8_t Music::open(uint8_t kinds, uint32_t rate, uint32_t period) {
  stop();
  // Две AY глушит то же место OS.SPG, что и одну, а OPL3 — то же, что OPL4.
  const uint8_t cards = (kinds & stream_cards) | (kinds & EVO_CARD_TURBO ? EVO_CARD_AY : 0) | (kinds & EVO_CARD_OPL3 ? EVO_CARD_OPL4 : 0);
  const bool synthesizer = kinds == EVO_CARD_MIDI;
  if (!synthesizer && (!cards || kinds & ~(stream_cards | EVO_CARD_TURBO | EVO_CARD_OPL3))) return EVO_E_PARAM;
  if (!rate || rate > rate_limit) return EVO_E_PARAM;
  const Orders::State evo = orders_.state();
  if (synthesizer && evo.session && evo.version < EVO_MIDI_SINCE) return EVO_E_PARAM;
  session_ = evo.session;
  forgets_ = evo.version >= EVO_FORGET_SINCE;
  cards_ = synthesizer ? static_cast<uint8_t>(EVO_CARD_MIDI) : cards;
  waves_ = kinds & EVO_CARD_OPL4;
  kinds_ = kinds;
  rate_ = rate;
  period_ = period;
  // Трекеру с его 50 Гц хватит тиков по 2,56 мс, а музыке, что пишет в регистры когда угодно, нужны почаще.
  step_ = synthesizer || period >= rate / 100 ? 40 : 20;
  time_ = tick_ = intro_ = bytes_ = 0;
  special_ = false;
  ended_ = started_ = false;
  first_ = next_ = last_ = part_ = first_tick_ = next_tick_ = played_ = 0;
  ready_ = heard_ = {};
  records_.clear();
  level_.open(waves_);
  louder_ = false;
  view_ = {};
  if (!session_) return fail(EVO_E_SESSION);
  MusicStatus status = {};
  uint8_t result = orders_.sound_open(synthesizer ? open_midi : cards_, step_);
  if (result == EVO_OK) result = orders_.sound_control(EVO_SOUND_ASK, &status);
  if (result != EVO_OK) return fail(result);
  free_ = status.free;
  reset_chips();
  if (synthesizer) reset_midi();
  heard_ = ready_;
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
  if (!room()) return false;
  sound_item kept = item;
  if (item.chip == SOUND_WAIT) {
    uint64_t units = item.reg | item.value << 8 | static_cast<uint32_t>(item.extra) << 16;
    if (units > static_cast<uint64_t>(rate_) * wait_limit) units = static_cast<uint64_t>(rate_) * wait_limit;
    time_ += units;
    // Строка экрана — 64 мкс, это 15625 строк в секунду.
    const uint64_t tick = intro_ + time_ * 15625 / (static_cast<uint64_t>(rate_) * step_);
    if (tick <= tick_) return true;                             // меньше тика — или байты MIDI заняли эти тики раньше
    put_ticks(kept, static_cast<uint32_t>(tick - tick_));
    tick_ = tick;
    bytes_ = 0;
  } else if (midi() && item.chip != SOUND_END) {
    const uint32_t size = midi_size(item);
    if (!size) return true;                                     // не для этой карты
    if (bytes_ + size > tick_bytes) {
      push(ticks_item(1));
      ++tick_;
      bytes_ = 0;
    }
    bytes_ += size;
  }
  ended_ = item.chip == SOUND_END;
  push(kept);
  return true;
}

// Из очереди — в записи для Evo, на один кусок.
void Music::prepare() {
  const uint32_t lead = short_lead * 1000 / (step_ * 64u);
  while (next_ != last_ && records_.size() < chunk && (forgets_ || next_tick_ - played_ < lead)) {
    const sound_item& item = queue_[next_ % queue_size];
    if (item.chip == SOUND_WAIT) {
      const uint32_t left = ticks_of(item) - part_, part = left < 255 ? left : 255;
      records_.wait(static_cast<uint8_t>(part));
      next_tick_ += part;
      part_ += part;
      if (part < left) continue;
      part_ = 0;
    } else if (item.chip == SOUND_END) {
      records_.end();
    } else if (item.chip == level_part) {
      const uint8_t message[] = {0xF0, 0x7F, 0x7F, 0x04, 0x01, 0x00, level_.midi(), 0xF7};
      records_.midi(message + item.reg * 3, item.reg == 2 ? 2 : 3);
    } else if (const uint32_t size = midi_size(item)) {
      const uint8_t bytes[] = {item.reg, item.value, item.extra};
      records_.midi(bytes, size);
    } else {
      level_.write(ready_, item.chip, item.reg, item.value, records_);
    }
    ++next_;
  }
}

void Music::level(uint32_t percent) {
  if (level_.set(percent)) louder_ = true;
}

// Громкость сменили: всё, что Evo ещё не сыграла, — заново.
uint8_t Music::repeat() {
  louder_ = false;
  if (forgets_) {
    MusicStatus status = {};
    const uint8_t result = orders_.sound_control(EVO_SOUND_FORGET, &status);
    if (result != EVO_OK) return fail(result);
    take(status);
    // Первое несыгранное может быть ожиданием, часть которого уже прошла.
    if (first_ != last_ && queue_[first_ % queue_size].chip == SOUND_WAIT) put_ticks(queue_[first_ % queue_size], ticks_of(queue_[first_ % queue_size]) - (played_ - first_tick_));
    first_tick_ = next_tick_ = played_;
    next_ = first_;
    part_ = 0;
    ready_ = heard_;
    records_.clear();
  }
  if (midi() && !played_) records_.clear();  // вместе с ним — и провод: он уже выход
  if (midi()) louder_first();
  else if (played_ || !forgets_) level_.again(ready_, records_);
  else reset_chips();              // и сброса микросхем Evo ещё не играла
  records_.unselect();             // перед следующей записью песни микросхему выбрать явно: на паузе порт знает только heard_
  return EVO_OK;
}

uint8_t Music::fill(bool all) {
  while (view_.state == SOUND_IS_PLAYING || view_.state == SOUND_IS_PAUSED) {
    prepare();
    if (!all && records_.size() < chunk) break;
    const size_t bytes = records_.whole(chunk);
    if (!bytes || bytes > free_) break;
    MusicStatus status = {};
    const uint8_t result = orders_.sound_put(records_.data(), bytes, &status);
    if (result != EVO_OK) return fail(result);
    records_.take(bytes);
    take(status);
  }
  return EVO_OK;
}

// Сыграно ticks тиков: их записи — из очереди в копию регистров. Записи тика S сыграны, если S < ticks.
void Music::settle(uint32_t ticks) {
  for (; first_ != next_; ++first_) {
    const sound_item& item = queue_[first_ % queue_size];
    if (item.chip == SOUND_WAIT) {
      if (first_tick_ + ticks_of(item) > ticks) return;
      first_tick_ += ticks_of(item);
    } else {
      if (first_tick_ >= ticks) return;
      heard_.put(item.chip, item.reg, item.value);
      const uint8_t bytes[] = {item.reg, item.value, item.extra};
      for (uint32_t i = 0; i < midi_size(item); ++i) if (bytes[i] & 0x80) special_ = bytes[i] == 0xF0;
      if (item.chip == level_part) special_ = item.reg != 2;
    }
  }
}

// Вернуть в микросхемы то, что погасила пауза.
void Music::restore() {
  const auto has = [this](uint8_t chip, uint8_t reg) { return heard_.banks[chip].has(reg); };
  const auto value = [this](uint8_t chip, uint8_t reg) { return level_.value(heard_, chip, reg); };
  const bool fm = cards_ & EVO_CARD_FM;
  if (cards_ & (EVO_CARD_AY | EVO_CARD_FM)) {
    for (int number = 1; number >= 0; --number) {
      const uint8_t chip = static_cast<uint8_t>((fm ? SOUND_FM0 : SOUND_AY0) + number);
      script_.out(port_ay_reg, fm ? select_fm[number] : select_ay[number]);
      for (uint8_t reg = 8; reg <= 10; ++reg) {
        if (!has(chip, reg)) continue;
        if (fm) script_.fm(reg, value(chip, reg));
        else script_.out(port_ay_reg, reg).out(port_ay_data, value(chip, reg));
      }
      for (int channel = 0; fm && channel < 3; ++channel) if (heard_.keys[number][channel] >> 4) script_.fm(0x28, heard_.keys[number][channel]);
    }
  }
  if (cards_ & EVO_CARD_SAA) {
    script_.out(port_ay_reg, select_saa);
    for (const uint8_t reg : {0, 1, 2, 3, 4, 5, 0x1C}) if (has(SOUND_SAA, reg)) script_.out(port_saa_reg, reg).out(port_saa_data, value(SOUND_SAA, reg));
  }
  if (cards_ & EVO_CARD_OPL4) {
    for (uint8_t bank = 0; bank < 2; ++bank)
      for (uint8_t reg = 0xB0; reg <= 0xB8; ++reg) if (has(SOUND_OPL0 + bank, reg)) script_.opl(bank, reg, value(SOUND_OPL0 + bank, reg));
    if (has(SOUND_OPL0, 0xBD)) script_.opl(0, 0xBD, value(SOUND_OPL0, 0xBD));
    for (uint8_t reg = 0x68; reg < 0x68 + 24; ++reg) if (has(SOUND_WAVE, reg)) script_.wave(reg, value(SOUND_WAVE, reg));
  }
  // Какую микросхему выбрала музыка перед паузой.
  const uint8_t last = heard_.last;
  if (last <= SOUND_AY1) script_.out(port_ay_reg, select_ay[last - SOUND_AY0]);
  else if (last <= SOUND_FM1) script_.out(port_ay_reg, select_fm[last - SOUND_FM0]);
  else if (last == SOUND_SAA) script_.out(port_ay_reg, select_saa);
}

void Music::take(const MusicStatus& status) {
  free_ = status.free;
  played_ = status.ticks;
  settle(status.ticks);
  view_.missed = status.missed;
  view_.position = static_cast<uint32_t>(static_cast<uint64_t>(status.ticks > intro_ ? status.ticks - intro_ : 0) * step_ * 64 / 1000);
}

uint8_t Music::play() {
  if (view_.state == SOUND_IS_PLAYING) return EVO_OK;
  if (view_.state != SOUND_IS_PAUSED) return EVO_E_PARAM;
  if (orders_.session() != session_) return fail(EVO_E_SESSION);
  uint8_t result = louder_ ? repeat() : static_cast<uint8_t>(EVO_OK);
  if (result == EVO_OK) result = fill(true);
  if (result != EVO_OK) return result;
  if (started_) {
    restore();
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
  if (louder_ && repeat() != EVO_OK) return view_.error;
  return fill(true);
}

}  // namespace evo
