// Программа с диска — та, которую привезла не сама ОС. Своё место есть у каждого приложения (programs.h), и у приложений ОС оно на её диске. Модули ОС
// места не имеют вовсе.
//
// ЗАЧЕМ. Кое-что служба рассказывает своим без права: имена сетей Wi-Fi вокруг, соседей по сети. Своим это нужно на каждом шагу, а чужая программа
// узнала бы так, где стоит плата и что есть в доме.
#pragma once
#include <string.h>
#include "os.h"

inline bool stranger(const os_request& r) {
  constexpr char ours[] = "/sys/";
  char start[sizeof ours] = {};
  return os_place(r.token, start, sizeof start - 1) > 0 && strcmp(start, ours);
}
