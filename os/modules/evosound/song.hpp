// Песня на картах Evo. Их два рода — записи в микросхемы (music.hpp) и модуль для General Sound (module.hpp), — а служба
// обращается с ними одинаково.
#pragma once
#include "evo_sound.h"
#include "orders.hpp"

namespace evo {

class Song {
 public:
  virtual ~Song() = default;
  // Начать: прежняя прекращается, карта сбрасывается. kinds — какая это музыка (EVO_CARD_...), rate — единиц времени в секунде,
  // period — единиц в обычном шаге песни. Песня — на паузе.
  virtual uint8_t open(uint8_t kinds, uint32_t rate, uint32_t period) = 0;
  // Следующая запись. false — места нет: повторить её после pump.
  virtual bool put(const sound_item& item) = 0;
  // Отдать Evo всё, что поместится. all — и неполный кусок; без него он ждёт следующих записей, иначе каждая
  // уходила бы своим приказом.
  virtual uint8_t fill(bool all) = 0;
  virtual uint8_t play() = 0;
  virtual uint8_t pause() = 0;
  virtual uint8_t flush() = 0;                // забыть всё присланное и замолчать: песня пойдёт с другого места
  virtual void stop() = 0;
  // Подлить музыки и узнать, что играет. Звать несколько раз в секунду.
  virtual uint8_t pump() = 0;
  virtual void level(uint32_t percent) = 0;   // 0–100; действует со следующего pump. Помнится и для следующих песен
  virtual uint32_t room() const = 0;          // сколько записей ещё возьмёт

  struct View { uint32_t state, error, position, missed; };  // SOUND_IS_..., EVO_E_..., мс, тики
  const View& view() const { return view_; }

 protected:
  uint8_t fail(uint8_t error);
  View view_ = {};
};

}  // namespace evo
