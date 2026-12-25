// Вызовы, которые ждут одного и того же события: конца поиска сетей, нового ввода. Мест — по правилу долей (fair.hpp).
//
// Клиент может не дождаться и уйти. Ядро об этом не говорит, и его место в счёте ядра сразу свободно, а запись в таблице службы
// остаётся: бросая вызов за вызовом, таблицу можно заполнить. Поэтому, когда мест нет, служба сначала выбрасывает брошенные.
#pragma once
#include "fair.hpp"
#include "os.h"

// Клиент этого вызова ответа уже не ждёт.
inline bool abandoned(uint32_t token) {
  uint8_t nothing;
  return os_fetch(token, 0, &nothing, 0) == OS_E_BAD_HANDLE;
}

// Waiter — запись с полями holder и token. nullptr — свою долю занимают вызовы, которых ещё ждут.
template <class Waiter, size_t total> Waiter* take_waiter(Waiter (&waiters)[total], const os_request& r) {
  Waiter* w = take_row(waiters, holder_of(r));
  if (!w) {
    for (Waiter& other : waiters) if (other.holder && abandoned(other.token)) other = {};
    w = take_row(waiters, holder_of(r));
  }
  if (w) w->token = r.token;
  return w;
}
