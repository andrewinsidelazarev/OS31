// Доли в службе files: открытые файлы, память под их карты и под кэш дисков. У дисков разные потоки, а места на всех одни, поэтому счёт общий и
// под замком.
//
// Одной программе — 48 открытых файлов из 256, 512 КБ карт из 2 МБ и 384 КБ кэша из 1,5 МБ на все диски, которые она подключила;
// службе — до 128 файлов и 768 КБ кэша. Когда желающих больше, каждому меньше: правило — в fair.hpp.
#pragma once
#include "env.hpp"
#include "fair.hpp"

namespace files {

class Places {
 public:
  // Место для ещё одного открытого файла; -1 — нет.
  static int take(Holder he) {
    env::Guard guard(lock_);
    const Row* const row = take_row(rows_, he);
    return row ? static_cast<int>(row - rows_) : -1;
  }
  static void give(int row) { env::Guard guard(lock_); rows_[row] = {}; }

  // Карта этого файла займёт bytes байтов. false — столько ему не положено; прежняя запись остаётся.
  static bool map(int file, uint32_t bytes) {
    if (file < 0) return false;                   // файл открыла сама служба, на миг: карта ему не нужна
    env::Guard guard(lock_);
    const Holder he = rows_[file].holder;
    uint32_t his = bytes, all = bytes;
    for (const Row& row : rows_) {
      if (!row.holder || &row == &rows_[file]) continue;
      all += row.map;
      if (row.holder == he) his += row.map;
    }
    if (bytes && (he & 1 ? 3 : 1) * his + all > map_store) return false;
    rows_[file].map = bytes;
    return true;
  }

  // Кэш диска, который подключил he: получить ещё кусок (1) или вернуть столько-то (число меньше нуля). false — больше не положено.
  static bool cache(Holder he, int slots) {
    env::Guard guard(lock_);
    Cache* his = nullptr;
    int all = slots;
    for (Cache& row : caches_) {
      all += row.slots;
      if (row.slots ? row.holder == he : !his) his = &row;
    }
    if (!his) return false;
    const int now = his->slots + slots;
    if (slots > 0 && (he & 1 ? 3 : 1) * now + all > cache_store) return false;
    *his = {he, now};
    return true;
  }

 private:
  static constexpr uint32_t map_store = 2 << 20;
  static constexpr int cache_store = 96;          // кусков по 16 КБ
  struct Row { Holder holder; uint32_t map; };
  static inline Row rows_[256] = {};
  struct Cache { Holder holder; int slots; };     // slots = 0 — строка свободна
  static inline Cache caches_[32] = {};           // хозяев не больше, чем дисков
  static inline env::Mutex lock_;
};

}  // namespace files
