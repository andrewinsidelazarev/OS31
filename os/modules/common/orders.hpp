// Приказы программе OS.SPG на Evo — такими их видят службы дисков, ввода, часов и звука.
//
// Сделано это двумя способами: Remote (remote.hpp) передаёт приказ службе evo, а сама служба evo исполняет его
// классом Agent. Службам разницы не видно, и на ПК их код работает прямо с Agent.
//
// Каждая функция возвращает итог EVO_... из abi/evo.h; ноль — получилось.
#pragma once
#include <stddef.h>
#include "evo.h"

namespace evo {

inline uint16_t get16(const uint8_t* p) { return static_cast<uint16_t>(p[0] | p[1] << 8); }
inline uint32_t get32(const uint8_t* p) { return p[0] | p[1] << 8 | p[2] << 16 | static_cast<uint32_t>(p[3]) << 24; }
inline void put16(uint8_t* p, uint32_t v) { p[0] = static_cast<uint8_t>(v); p[1] = static_cast<uint8_t>(v >> 8); }
inline void put32(uint8_t* p, uint32_t v) { put16(p, v); put16(p + 2, v >> 16); }

inline bool is_sd(uint8_t device) { return device == EVO_SD || device == EVO_SD2; }
inline uint32_t store_limit(uint8_t device, uint16_t version) {
  if ((device == EVO_NEMO_MASTER || device == EVO_NEMO_SLAVE) && version >= EVO_STORE_NEMO_SINCE) return EVO_NEMO_STORE_SECTORS;
  if (!is_sd(device) || version < EVO_STORE_SD_SINCE) return EVO_SECTORS;
  return version < EVO_STORE_SD_16K_SINCE ? EVO_SD_STORE_08_SECTORS : EVO_SD_STORE_SECTORS;
}
const char* result_text(uint8_t result);

struct MusicStatus {
  uint8_t state;      // EVO_SOUND_...
  uint16_t missed;    // тиков, на которые буфер был пуст
  uint32_t ticks;     // сыграно
  uint16_t free;      // свободно в буфере, байтов
};

class Orders {
 public:
  virtual ~Orders() = default;

  // Приказ и ответ на него. session — в каком сеансе приказ имеет смысл, 0 — в любом.
  virtual uint8_t order(uint8_t code, const uint8_t* data, size_t size, uint8_t* answer = nullptr, size_t capacity = 0,
                        size_t* answered = nullptr, uint32_t session = 0) = 0;
  // Секторы, до EVO_SECTORS. Суммы прочитанных уже сверены; повторов при ошибке нет — это решает тот, кто просит.
  virtual uint8_t read(uint8_t device, uint32_t sector, uint32_t count, uint8_t* data, uint32_t session = 0) = 0;
  virtual uint8_t write(uint8_t device, uint32_t sector, uint32_t count, const uint8_t* data, uint32_t session = 0) = 0;
  // Записать и сверить: записанное прочитано с диска обратно. На диске не то — EVO_E_VERIFY. Так пишет драйвер дисков: OS.SPG с
  // версии 0.5 делает это одним приказом. Предел store_limit зависит от устройства и версии OS.SPG.
  virtual uint8_t store(uint8_t device, uint32_t sector, uint32_t count, const uint8_t* data, uint32_t session = 0) = 0;

  struct State { uint32_t session; uint8_t boot_device; uint16_t version; uint32_t age; };
  virtual State state() = 0;
  uint32_t session() { return state().session; }

  uint8_t sync(uint8_t device, uint32_t session = 0) { return order(EVO_ORDER_SYNC, &device, 1, nullptr, 0, nullptr, session); }
  uint8_t info(uint8_t device, uint8_t* answer, size_t capacity, size_t* answered, uint32_t session = 0) {
    return order(EVO_ORDER_INFO, &device, 1, answer, capacity, answered, session);
  }
  // Ячейки часов и NVRAM, до 255 за раз.
  uint8_t cells_get(const uint8_t* cells, size_t count, uint8_t* values);
  uint8_t cells_set(const uint8_t* pairs, size_t count) { return order(EVO_ORDER_CELLS_SET, pairs, count * 2); }  // [ячейка][значение]…
  // Сценарий портов: шаги — в evo/PROTOCOL.md; answer — прочитанные байты.
  uint8_t ports(const uint8_t* steps, size_t size, uint8_t* answer = nullptr, size_t capacity = 0, size_t* answered = nullptr) {
    return order(EVO_ORDER_PORTS, steps, size, answer, capacity, answered);
  }
  uint8_t sound_open(uint8_t cards, uint16_t step);
  uint8_t sound_put(const uint8_t* records, size_t size, MusicStatus* status) { return music(EVO_ORDER_SOUND_PUT, records, size, status); }
  uint8_t sound_control(uint8_t action, MusicStatus* status) { return music(EVO_ORDER_SOUND_CONTROL, &action, 1, status); }

 private:
  uint8_t music(uint8_t code, const uint8_t* data, size_t size, MusicStatus* status);
};

}  // namespace evo
