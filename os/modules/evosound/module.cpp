#include "module.hpp"
#include <initializer_list>
#include "env.hpp"
#include "level.hpp"

namespace evo {

uint32_t Module::now() const { return sounds_ ? at_ + (env::millis() - since_) : at_; }

uint8_t Module::open(uint8_t kinds, uint32_t rate, uint32_t) {
  if (kinds != EVO_CARD_GS || !rate) return EVO_E_PARAM;
  session_ = orders_.session();
  rate_ = rate;
  count_ = 0;
  time_ = at_ = 0;
  loaded_ = started_ = waits_ = sounds_ = ended_ = false;
  view_ = {};
  const uint8_t result = session_ ? gs_.begin() : static_cast<uint8_t>(EVO_E_SESSION);
  if (result != EVO_OK) return fail(result);
  view_.state = SOUND_IS_PAUSED;
  return EVO_OK;
}

uint8_t Module::feed() {
  const uint8_t result = gs_.feed(bytes_, count_);
  count_ = 0;
  return result == EVO_OK ? result : fail(result);
}

bool Module::put(const sound_item& item) {
  if (ended_ || (view_.state != SOUND_IS_PAUSED && view_.state != SOUND_IS_PLAYING)) return true;  // этой записи уже некому играть
  const uint32_t number = item.reg | item.value << 8 | static_cast<uint32_t>(item.extra) << 16;
  switch (item.chip) {
    case SOUND_GS_SIZE:
      if (number > gs_.room()) fail(EVO_E_MEMORY);
      break;
    case SOUND_GS_FILE:
      if (loaded_) break;
      for (const uint8_t byte : {item.reg, item.value, item.extra}) bytes_[count_++] = byte;
      if (count_ == sizeof bytes_) feed();
      break;
    case SOUND_GS_PLAY:
      if (!loaded_) {
        uint8_t result = feed();
        if (result == EVO_OK && (result = gs_.finish()) != EVO_OK) fail(result);
        if (result != EVO_OK) break;
        loaded_ = true;
      }
      from_ = {item.reg, item.value, item.extra};
      waits_ = true;
      if (view_.state == SOUND_IS_PLAYING) begin();
      break;
    case SOUND_WAIT:
      if (full()) return false;
      time_ += number;
      break;
    case SOUND_END:
      ended_ = true;
      break;
  }
  return true;
}

// Играть с from_. Начать модуль карта умеет только с начала: нужно другое место — до перехода она молчит.
uint8_t Module::begin() {
  uint8_t result = EVO_OK;
  if (!started_) {
    result = gs_.volume(from_.position ? 0 : volume_);
    if (result == EVO_OK) result = gs_.start();
  }
  if (result == EVO_OK && (started_ || from_.position)) result = gs_.jump(from_.position, from_.speed, from_.tempo);
  if (result == EVO_OK) result = gs_.volume(volume_);
  if (result != EVO_OK) return fail(result);
  started_ = sounds_ = true;
  waits_ = louder_ = false;
  since_ = env::millis();
  return EVO_OK;
}

uint8_t Module::play() {
  if (view_.state == SOUND_IS_PLAYING) return EVO_OK;
  if (view_.state != SOUND_IS_PAUSED) return EVO_E_PARAM;
  view_.state = SOUND_IS_PLAYING;
  if (waits_) return begin();
  if (!started_) return EVO_OK;  // файл ещё идёт: начнём, когда дойдёт
  const uint8_t result = gs_.resume();
  if (result != EVO_OK) return fail(result);
  sounds_ = true;
  since_ = env::millis();
  return EVO_OK;
}

uint8_t Module::pause() {
  if (view_.state == SOUND_IS_PAUSED) return EVO_OK;
  if (view_.state != SOUND_IS_PLAYING) return EVO_E_PARAM;
  view_.state = SOUND_IS_PAUSED;
  if (!sounds_) return EVO_OK;
  const uint8_t result = gs_.pause();
  if (result != EVO_OK) return fail(result);
  view_.position = at_ = now();
  sounds_ = false;
  return EVO_OK;
}

uint8_t Module::flush() {
  if (!loaded_ || view_.state == SOUND_IS_FAILED || view_.state == SOUND_IS_CLOSED) return EVO_E_PARAM;
  const uint8_t result = sounds_ ? gs_.pause() : static_cast<uint8_t>(EVO_OK);
  if (result != EVO_OK) return fail(result);
  time_ = at_ = 0;
  sounds_ = waits_ = ended_ = false;
  view_ = {SOUND_IS_PAUSED, 0, 0, 0};
  return EVO_OK;
}

void Module::stop() {
  if (view_.state != SOUND_IS_CLOSED && session_ && orders_.session() == session_) gs_.stop();
  sounds_ = false;
  view_ = {};
}

// Карта слышит громкость ровными шагами, поэтому самое тихое из слышимого — не ноль.
void Module::level(uint32_t percent) {
  const auto volume = static_cast<uint8_t>(64 * Level::gain(percent) + 0.5f);
  volume_ = percent && !volume ? 1 : volume;
  louder_ = true;
}

uint8_t Module::pump() {
  if (view_.state != SOUND_IS_PLAYING && view_.state != SOUND_IS_PAUSED) return view_.error;
  if (orders_.session() != session_) return fail(EVO_E_SESSION);
  if (louder_ && started_) {
    louder_ = false;
    const uint8_t result = gs_.volume(volume_);
    if (result != EVO_OK) return fail(result);
  }
  if (!sounds_) return EVO_OK;
  view_.position = now();
  if (!ended_ || view_.position < given()) return EVO_OK;
  view_.position = at_ = given();
  sounds_ = false;
  const uint8_t result = gs_.pause();
  if (result != EVO_OK) return fail(result);
  view_.state = SOUND_IS_FINISHED;
  return EVO_OK;
}

}  // namespace evo
