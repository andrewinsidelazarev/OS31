// Музыка на звуковых картах Evo: записи в регистры со временем между ними. В микросхемы пишет OS.SPG по прерыванию, а
// здесь — всё между ней и проигрывателем.
//
// ПОТОК. Записи проигрывателя ждут в очереди, превращаются в записи OS.SPG (PROTOCOL.md, «Музыка») и уходят кусками до
// килобайта. На Evo буфер 16 КБ — обычно это секунды музыки, и подливать достаточно несколько раз в секунду (pump).
// Большой запас нужен: приказ, потерянный по дороге, служба evo повторит только через две секунды.
//
// ВРЕМЯ. OS.SPG считает тики — каждые 20 или 40 строк экрана Evo (1,28 или 2,56 мс). Запись попадает в ближайший
// прошедший тик, а ошибка не копится: время считается от начала песни, а не от прошлой записи. Поэтому 50 Гц — это
// ровно 50 Гц, хотя кадр у TS-Conf — 48,8 Гц.
//
// ЧТО УЖЕ ПРОЗВУЧАЛО. Запись остаётся в очереди, пока Evo её не сыграет, — это видно по числу сыгранных тиков, — а сыгранная
// ложится в копию регистров (heard_).
//   Пауза: OS.SPG гасит звук, и часть регистров теряется. Перед продолжением они пишутся обратно из копии — сценарием портов.
//   Громкость (level.hpp) действует на записи по дороге к Evo, а там их уже на секунды. Поэтому Evo велят забыть
//   несыгранное, и оно идёт к ней снова, уже с новой громкостью. OS.SPG до 0.6 этого не умеет: ей музыку даём только на
//   полсекунды вперёд, и через столько громкость станет слышна.
//
// СИНТЕЗАТОР MIDI получает не числа для регистров, а сообщения — и по одному проводу, 0,32 мс на байт. Пока байт идёт, Evo не
// слышит прерываний, поэтому на тик — не больше шести байтов: они успевают уйти до следующего прерывания. Больше — музыка
// раздвигается: лишнее уходит в следующих тиках, а следующие ожидания становятся короче (put).
//   Перед песней синтезатор сбрасывают, и он приходит в себя десятую долю секунды. Эти тики стоят в начале очереди, и время
//   песни считается после них (intro_).
//   Громкость у него общая, одним сообщением. Число в нём ставится, когда сообщение готовят к отправке, поэтому сменить
//   громкость — значит поставить такое сообщение первым в очередь (louder_first).
#pragma once
#include "level.hpp"
#include "song.hpp"

namespace evo {

class Music : public Song {
 public:
  explicit Music(Orders& orders) : orders_(orders) {}

  uint8_t open(uint8_t kinds, uint32_t rate, uint32_t period) override;
  uint8_t memory(uint32_t address, const uint8_t* data, size_t size);  // звуки MoonSound; до первого play
  bool put(const sound_item& item) override;
  uint8_t fill(bool all) override;
  uint8_t play() override;
  uint8_t pause() override;
  uint8_t flush() override { return open(kinds_, rate_, period_); }
  void stop() override;
  uint8_t pump() override;
  void level(uint32_t percent) override;
  uint32_t room() const override {
    const uint32_t used = last_ - first_ + (midi() ? spare : 0);
    return used < queue_size ? queue_size - used : 0;
  }

  static constexpr uint32_t rate_limit = 20000000, wait_limit = 3600;  // единиц в секунде; секунд в одном ожидании

 private:
  bool midi() const { return cards_ == EVO_CARD_MIDI; }
  void push(const sound_item& item) { queue_[last_++ % queue_size] = item; }
  void reset_chips();
  void reset_midi();
  void louder_first();
  void prepare();
  void settle(uint32_t ticks);
  uint8_t repeat();
  void restore();
  void take(const MusicStatus& status);
  static constexpr size_t chunk = 1023;                  // данных в одном приказе
  static constexpr uint32_t queue_size = 16384;          // записей: буфер Evo (в нём запись — два байта) и столько же впрок. Степень двойки
  static constexpr uint32_t spare = 8;                   // мест про запас: ожидание между байтами и сообщение о громкости
  static constexpr uint32_t short_lead = 500;            // мс: столько музыки давать OS.SPG до 0.6

  Orders& orders_;
  uint32_t session_ = 0;
  uint8_t cards_ = 0;                                    // чьи регистры трогаем: разряды приказа SND_OPEN
  bool waves_ = false;                                   // у этой OPL есть волновая часть
  uint16_t step_ = 40;                                   // тик, строк экрана
  uint8_t kinds_ = 0;                                    // с чем открыта
  uint32_t intro_ = 0;                                   // тиков сброса перед песней
  uint32_t bytes_ = 0;                                   // байтов MIDI в последнем тике очереди
  bool special_ = false;                                 // синтезатор слушает особое сообщение: вставить другое внутрь нельзя
  uint32_t rate_ = 1, period_ = 1;
  uint64_t time_ = 0, tick_ = 0;                         // время песни в её единицах; тик, до которого музыка записана
  bool ended_ = false, started_ = false;                 // песня кончилась; уже играла: после паузы восстановить регистры
  uint16_t free_ = 0;                                    // свободно у Evo
  sound_item queue_[queue_size];                         // записи проигрывателя: кольцо. Время в SOUND_WAIT — уже в тиках
  uint32_t first_ = 0, next_ = 0, last_ = 0;             // первая несыгранная, первая не готовая к отправке, конец
  uint32_t part_ = 0;                                    // сколько тиков ожидания next_ уже готово: длинное идёт частями
  uint32_t first_tick_ = 0, next_tick_ = 0;              // тики этих мест
  uint32_t played_ = 0;                                  // сколько тиков сыграно
  bool forgets_ = false, louder_ = false;                // OS.SPG умеет забывать; громкость сменили, а Evo ещё не знает
  Level level_;
  Chips ready_ = {}, heard_ = {};                        // регистры после всего готового и после всего сыгранного
  Records records_;                                      // готовое к отправке
  Script script_;
};

}  // namespace evo
