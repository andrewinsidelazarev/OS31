// General Sound: карта со своим процессором и памятью. Модуль MOD ей отдают целиком, играет она сама — ни OS.SPG, ни
// ESP в этом не участвуют. Здесь — разговор с ней командами; команды проверены на её ПЗУ 1.04 и 1.05.
#pragma once
#include "cards.hpp"

namespace evo {

class GeneralSound {
 public:
  explicit GeneralSound(Orders& orders) : orders_(orders) {}

  // Загрузка модуля: begin, потом feed кусками любой длины, потом finish. Прежний модуль карта забывает. Ошибка посреди загрузки — начать
  // сначала. Класть можно только MOD на четыре дорожки: на чужом файле карта виснет.
  uint8_t begin();
  uint32_t room() const { return pages_ * 32768u + 16384; }  // какой файл поместится; известно после begin
  uint8_t feed(const uint8_t* data, size_t size);
  uint8_t finish();

  uint8_t start();                                           // играть загруженный с начала. Карта готовится до полутора секунд
  uint8_t jump(uint8_t position, uint8_t speed, uint8_t tempo);  // играть с этой позиции; на паузе — тоже
  uint8_t volume(uint8_t level);                             // 0–64
  uint8_t pause();
  uint8_t resume();
  uint8_t stop();                                            // и забыть модуль

 private:
  uint8_t command(uint8_t code);
  uint8_t set(uint8_t code, uint8_t value);
  uint8_t answer(uint8_t& value) { return script_.in(port_gs_data).run(orders_, &value, 1); }
  Orders& orders_;
  Script script_;
  uint8_t pages_ = 0, module_ = 0;                           // страниц памяти по 32 КБ; номер загруженного модуля
};

}  // namespace evo
