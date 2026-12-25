// Доли. Общего у службы немного — соединений, запросов, мест, — а брать его могут многие. Чтобы одна программа не заняла всё,
// служба записывает, кто сколько держит, и решает по одному правилу: держать можно не больше трети того, что осталось свободным.
// Одна программа займёт четверть всего, следующая — четверть остатка и так далее. Даже после шести жадных программ свободна ещё
// шестая часть, и обычной программе есть с чем работать. Службе — не больше, чем осталось свободным, то есть до половины: ошибка в ней
// или слишком деятельный гость SMB тоже не должны остановить остальные службы.
//
// Вызовы без ответа делит само ядро: у службы их не больше OS_CALL_LIMIT. Но брошенных клиентом оно не считает, поэтому таблице, где
// вызовы ждут, доли нужны тоже (waiters.hpp).
#pragma once
#include <stddef.h>
#include "os_abi.h"

// Кто занял место: номер процесса и, в младшем бите, программа ли это. Связей со службой у процесса бывает много, поэтому номер
// связи (client) здесь не годится.
using Holder = uint32_t;
inline Holder holder_of(const os_request& r) { return r.process << 1 | (r.kind == OS_KIND_PROGRAM); }

struct Taken {
  int his = 0, programs = 0, all = 0;       // сколько держит он сам, все программы, все вместе с службами

  void add(Holder whose, Holder he) {
    ++all;
    programs += whose & 1;
    his += whose == he;
  }
  // Есть ли место для ещё одного. Программы делят for_programs, остальное до total — только службам.
  bool room(Holder he, int for_programs, int total) const { return his + all < total && (!(he & 1) || 3 * his + programs < for_programs); }
};

// Место в таблице, где у каждой записи есть поле holder; ноль в нём — запись свободна. nullptr — все места или своя доля заняты.
// Программам — три четверти таблицы.
template <class Row, size_t total> Row* take_row(Row (&rows)[total], Holder he) {
  Taken taken;
  Row* free = nullptr;
  for (Row& row : rows) {
    if (row.holder) taken.add(row.holder, he);
    else if (!free) free = &row;
  }
  if (!free || !taken.room(he, total * 3 / 4, total)) return nullptr;
  free->holder = he;
  return free;
}
