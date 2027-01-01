// Модуль MOD на General Sound.
//
// Карта получает файл, а дальше играет сама, и спрашивать её о каждом шаге незачем: сколько идёт песня, говорит поток — время и конец
// песни. Поэтому место в ней здесь считается по часам, а карте велят только начать, перейти, замолчать и сменить громкость.
//
// Перейти она умеет на начало любой позиции. При этом сама начинает играть, даже если стояла на паузе, — поэтому переход на паузе ждёт
// play.
#pragma once
#include "gs.hpp"
#include "song.hpp"

namespace evo {

class Module : public Song {
 public:
  explicit Module(Orders& orders) : orders_(orders), gs_(orders) {}

  uint8_t open(uint8_t kinds, uint32_t rate, uint32_t period) override;
  bool put(const sound_item& item) override;
  uint8_t fill(bool) override { return EVO_OK; }     // куски файла уходят по мере того, как набираются
  uint8_t play() override;
  uint8_t pause() override;
  uint8_t flush() override;
  void stop() override;
  uint8_t pump() override;
  void level(uint32_t percent) override;
  uint32_t room() const override { return full() ? 0 : 1024; }

 private:
  uint8_t feed();
  uint8_t begin();
  uint32_t given() const { return static_cast<uint32_t>(time_ * 1000 / rate_); }
  uint32_t now() const;
  bool full() const { return given() >= now() + ahead; }
  static constexpr uint32_t ahead = 10000;           // мс: на столько вперёд рассказывают о песне

  Orders& orders_;
  GeneralSound gs_;
  uint32_t session_ = 0, rate_ = 1;
  uint8_t bytes_[1002];                              // кусок файла: целое число записей, один приказ
  size_t count_ = 0;
  bool loaded_ = false, started_ = false;            // файл весь у карты; она его уже играла
  bool waits_ = false;                               // велено играть с from_, но ещё не начали
  bool sounds_ = false, ended_ = false;              // карта играет; песня рассказана до конца
  struct { uint8_t position, speed, tempo; } from_ = {};
  uint64_t time_ = 0;                                // сколько времени песни рассказано, в её единицах
  uint32_t at_ = 0, since_ = 0;                      // место в песне, мс, и когда оно таким было
  uint8_t volume_ = 64;
  bool louder_ = false;
};

}  // namespace evo
