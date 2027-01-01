#include "orders.hpp"

namespace evo {

const char* result_text(uint8_t result) {
  switch (result) {
    case EVO_OK: return "done";
    case EVO_E_TIMEOUT: return "Evo does not answer";
    case EVO_E_SUM: return "sector data arrived damaged";
    case EVO_E_SESSION: return "Evo is not connected or was reset";
    case EVO_E_PARAM: return "bad call";
    case EVO_E_READ_ONLY: return "writing to the disk is locked";
    case EVO_E_CHANGED: return "disk was changed";
    case EVO_E_VERIFY: return "written data does not match";
    case EVO_E_MEMORY: return "out of memory";
    case EVO_E_CLOCK: return "Evo clock is not set";
    case EVO_E_NO_DEVICE: return "no such device";
    case EVO_E_COUNT: return "bad number of sectors";
    case EVO_E_NO_DMA: return "channel does not accept DMA blocks";
    case EVO_E_PULL: return "Evo did not get the data to write";
    case EVO_E_ORDER: return "Evo did not understand the order";
    case EVO_E_WAIT: return "port wait timed out";
    case EVO_E_FULL: return "music buffer is full";
    case EVO_E_WC_FILE: return "WC file is damaged or unreadable";
    case EVO_E_SD_SILENT: return "SD card does not answer";
    case EVO_E_SD_ANSWER: return "SD card reported an error";
    case EVO_E_SD_RANGE: return "sector is beyond the end of the card";
    case EVO_E_IDE_SILENT: return "IDE disk does not answer";
    case EVO_E_IDE_ANSWER: return "IDE disk reported an error";
    case EVO_E_IDE_RANGE: return "sector is beyond the end of the disk";
  }
  return "unknown error";
}

uint8_t Orders::cells_get(const uint8_t* cells, size_t count, uint8_t* values) {
  size_t got = 0;
  const uint8_t result = order(EVO_ORDER_CELLS_GET, cells, count, values, count, &got);
  return result == EVO_OK && got != count ? static_cast<uint8_t>(EVO_E_ORDER) : result;
}

uint8_t Orders::sound_open(uint8_t cards, uint16_t step) {
  uint8_t data[3] = {cards};
  put16(data + 1, step);
  return order(EVO_ORDER_SOUND_OPEN, data, sizeof data);
}

uint8_t Orders::music(uint8_t code, const uint8_t* data, size_t size, MusicStatus* status) {
  uint8_t answer[9];
  size_t got = 0;
  const uint8_t result = order(code, data, size, answer, sizeof answer, &got);
  if (got != sizeof answer) return result == EVO_OK ? static_cast<uint8_t>(EVO_E_ORDER) : result;
  if (status) *status = {answer[0], get16(answer + 1), get32(answer + 3), get16(answer + 7)};  // приходит и с отказом «полон»
  return result;
}

}  // namespace evo
