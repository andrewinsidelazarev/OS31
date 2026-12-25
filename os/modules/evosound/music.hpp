// Музыка на звуковых картах Evo: записи в регистры со временем между ними. В микросхемы пишет OS.SPG по прерыванию, а
// здесь — всё между ней и проигрывателем.
//
// ПОТОК. Записи проигрывателя превращаются в записи OS.SPG (PROTOCOL.md, «Музыка») и уходят кусками до килобайта. На
// Evo буфер 16 КБ — обычно это секунды музыки, и подливать достаточно несколько раз в секунду (pump).
//
// ВРЕМЯ. OS.SPG считает тики — каждые 20 или 40 строк экрана Evo (1,28 или 2,56 мс). Запись попадает в ближайший
// прошедший тик, а ошибка не копится: время считается от начала песни, а не от прошлой записи. Поэтому 50 Гц — это
// ровно 50 Гц, хотя кадр у TS-Conf — 48,8 Гц.
//
// ПАУЗА. На паузе OS.SPG гасит звук, и часть регистров теряется. Что в них было, видно по отправленным записям и числу
// сыгранных тиков: отправленное хранится, пока не сыграно (история), а сыгранное складывается в копию регистров. Перед
// продолжением потерянное пишется обратно сценарием портов.
#pragma once
#include "cards.hpp"
#include "evo_sound.h"

namespace evo {

// Очередь записей OS.SPG; одинаковые подряд собираются в одну.
class Records {
 public:
  void clear();
  void write(uint8_t chip, uint8_t reg, uint8_t value);  // chip — SOUND_AY0…SOUND_WAVE
  void wait(uint32_t ticks);
  void end();
  size_t size() const { return last_ - first_; }
  // Готовые записи: не больше limit байтов, целиком. take — убрать их из очереди.
  const uint8_t* data() const { return data_ + first_; }
  size_t whole(size_t limit) const;
  void take(size_t bytes);

  static size_t length(const uint8_t* record);
  static constexpr size_t accept = 16384;                // набралось столько — новых записей пока не брать
  static constexpr size_t capacity = accept + 24576;     // самое длинное ожидание (час) и сброс микросхем сверх того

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

// Что сейчас в регистрах микросхем.
class Registers {
 public:
  void apply(const uint8_t* record);
  void restore(Script& script, uint8_t cards) const;     // вернуть то, что погашено на паузе
 private:
  struct Bank {
    uint8_t value[256], written[32];
    void put(uint8_t reg, uint8_t v) { value[reg] = v; written[reg >> 3] |= static_cast<uint8_t>(1 << (reg & 7)); }
    bool has(uint8_t reg) const { return written[reg >> 3] >> (reg & 7) & 1; }
  };
  Bank banks_[6] = {};                                   // AY или YM2203: 0, 1; SAA; OPL4: FM 0, FM 1, волны
  uint8_t keys_[2][4] = {};                              // YM2203, регистр 28: ноты каждого канала
  uint8_t select_ = select_ay[0];
};

class Music {
 public:
  explicit Music(Orders& orders) : orders_(orders) {}

  // Начать песню: прежняя прекращается, микросхемы сбрасываются. rate — единиц времени в секунде, period — единиц в
  // обычном шаге песни. Песня — на паузе.
  uint8_t open(uint8_t cards, uint32_t rate, uint32_t period);
  uint8_t memory(uint32_t address, const uint8_t* data, size_t size);  // звуки MoonSound; до первого play
  // Следующая запись. false — очередь полна: повторить её после pump.
  bool put(const sound_item& item);
  uint8_t play();
  uint8_t pause();
  void stop();
  // Подлить музыки и узнать, что играет. Звать несколько раз в секунду.
  uint8_t pump();
  // Отдать Evo всё, что поместится. all — и неполный кусок; без него он ждёт следующих записей, иначе каждая
  // уходила бы своим приказом.
  uint8_t fill(bool all);

  struct View { uint32_t state, error, position, missed; };  // SOUND_IS_..., EVO_E_..., мс, тики
  const View& view() const { return view_; }
  uint32_t room() const { return records_.size() < Records::accept ? static_cast<uint32_t>(Records::accept - records_.size()) / 4 : 0; }

  static constexpr uint32_t rate_limit = 20000000, wait_limit = 3600;  // единиц в секунде; секунд в одном ожидании

 private:
  void reset_chips();
  void settle(uint32_t ticks);
  void take(const MusicStatus& status);
  uint8_t fail(uint8_t error);
  static constexpr size_t history_size = 32768;          // степень двойки, больше буфера Evo
  static constexpr size_t chunk = 1023;                  // данных в одном приказе

  Orders& orders_;
  uint32_t session_ = 0;
  uint8_t cards_ = 0;
  uint16_t step_ = 40;                                   // тик, строк экрана
  uint32_t rate_ = 1;
  uint64_t time_ = 0, tick_ = 0;                         // время песни в её единицах; тик, до которого музыка записана
  bool ended_ = false, started_ = false;                 // песня кончилась; уже играла: после паузы восстановить регистры
  uint16_t free_ = 0;                                    // свободно у Evo
  Records records_;
  Registers registers_;
  Script script_;
  uint8_t history_[history_size];                        // отправленное, но ещё не сыгранное: кольцо
  uint32_t history_last_ = 0, history_first_ = 0;
  uint32_t group_tick_ = 0;                              // тик записей в начале истории
  View view_ = {};
};

}  // namespace evo
