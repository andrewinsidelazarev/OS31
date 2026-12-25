// General Sound: карта со своим процессором и памятью. Модуль MOD ей отдают целиком, играет она сама — ни OS.SPG, ни
// ESP в этом не участвуют. Команды карты — как у проигрывателя WC (плагин gsplayer).
#pragma once
#include "cards.hpp"

namespace evo {

class GeneralSound {
 public:
  explicit GeneralSound(Orders& orders) : orders_(orders) {}

  // Загрузка модуля: begin, потом feed кусками любой длины, потом finish — и он играет. Прежний модуль карта забывает.
  // Ошибка посреди загрузки — начать сначала.
  uint8_t begin();
  uint8_t feed(const uint8_t* data, size_t size);
  uint8_t finish();
  uint8_t pause();
  uint8_t resume();
  uint8_t stop();
  // Место в песне: номер позиции 0… и строка узора 0…63.
  uint8_t where(uint8_t& position, uint8_t& row);

 private:
  uint8_t command(uint8_t code);
  uint8_t answer(uint8_t& value) { return script_.in(port_gs_data).run(orders_, &value, 1); }
  Orders& orders_;
  Script script_;
};

}  // namespace evo
