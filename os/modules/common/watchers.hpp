// Подписчики службы: клиент отдал свой порт и получает в него события, пока не уйдёт.
//
// Одной программе — не больше 12 подписок из 64, а когда таких программ несколько — меньше (fair.hpp).
#pragma once
#include "fair.hpp"
#include "os.h"

class Watchers {
 public:
  // Подписать на события порт, который пришёл с вызовом. Не вышло — порт закрывает тот, кто позвал.
  int add(const os_request& r) {
    if (r.passed <= 0) return OS_E_BAD_VALUE;
    Row* const row = take_row(rows_, holder_of(r));
    if (!row) return OS_E_FULL;
    row->port = r.passed;
    row->client = r.client;
    return OS_OK;
  }
  void tell(uint32_t code, const uint32_t arg[4]) const { for (const Row& row : rows_) if (row.holder) os_post(row.port, code, arg); }
  void client_left(uint32_t client) {
    for (Row& row : rows_) if (row.holder && row.client == client) { os_close(row.port); row = {}; }
  }

 private:
  struct Row { Holder holder; int port; uint32_t client; };
  Row rows_[64] = {};
};
