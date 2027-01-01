// Приказы Evo через службу evo: так их отдают остальные службы.
#pragma once
#include "orders.hpp"
#include "os.h"

namespace evo {

class Remote : public Orders {
 public:
  bool open() { handle_ = os_open("evo"); return handle_ > 0; }
  // События о начале и конце сеанса — в этот порт. Служба evo перезапустилась — она об этом уже не помнит:
  // forgotten() скажет «да» один раз, и watch() надо повторить.
  int watch(int port);
  bool forgotten() { const bool was = forgotten_; forgotten_ = false; return was; }

  uint8_t order(uint8_t code, const uint8_t* data, size_t size, uint8_t* answer = nullptr, size_t capacity = 0,
                size_t* answered = nullptr, uint32_t session = 0) override;
  uint8_t read(uint8_t device, uint32_t sector, uint32_t count, uint8_t* data, uint32_t session = 0) override;
  uint8_t write(uint8_t device, uint32_t sector, uint32_t count, const uint8_t* data, uint32_t session = 0) override;
  uint8_t store(uint8_t device, uint32_t sector, uint32_t count, const uint8_t* data, uint32_t session = 0) override;
  State state() override;

 private:
  uint8_t run(os_call& call);
  int handle_ = 0;
  bool forgotten_ = false;
};

}  // namespace evo
