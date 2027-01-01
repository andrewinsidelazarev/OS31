// Кэш папок и таблиц диска FAT.
//
// ЗАЧЕМ. FatFs держит в памяти один сектор и ходит по папке и по таблице FAT сектор за сектором. В папке на 3000 файлов это 750
// обращений к диску, чтобы найти один файл, и ещё столько же на каждый следующий вопрос. Поэтому диск читается кусками, а прочитанное
// остаётся в памяти.
//
// ЧТЕНИЕ ВПЕРЁД. Первый кусок — 4 КБ. Понадобился сектор сразу за концом куска — значит, читают подряд, и следующий вдвое больше, до
// 16 КБ. Так одиночный вопрос стоит недорого, а большая папка читается крупно. Не прочёлся кусок — читается один нужный сектор:
// испорченный сосед ему не помеха.
//
// ЗАПИСЬ идёт на диск сразу, как и без кэша; кусок в памяти только поправляется.
//
// Данные файлов сюда не попадают: их читают сразу большими порциями. Память у дисков общая и поделена по долям (Places). Не досталось —
// диск работает без кэша, медленнее. Замка внутри нет: диском пользуется один поток.
#pragma once
#include "block_client.hpp"
#include "fair.hpp"

namespace files {

class SectorCache {
 public:
  SectorCache(BlockClient& disk, Holder holder) : disk_(disk), holder_(holder) {}
  void begin(uint32_t block_size) { block_size_ = block_size; }          // новый носитель
  void clear();                                                          // забыть всё и вернуть память
  uint32_t trim();                                                       // когда снова проверить, не тесно ли другим

  int read(uint32_t block, uint32_t end, void* to);                      // один блок; end — дальше этого места читать нельзя
  void written(uint32_t block, uint32_t count, const uint8_t* data);     // на диске теперь это; nullptr — неизвестно что

  bool empty() const { return !taken_; }
  uint32_t used_at() const { return used_at_; }                          // мс: когда кэш пригодился в последний раз

 private:
  static constexpr uint32_t slot_count = 32, small = 4, slot_size = 16384, first_read = 4096;
  struct Slot { uint8_t* data; uint32_t first, count, used; };           // count = 0 — пуст

  int find(uint32_t block) const;
  int oldest() const;
  int room();
  int load(uint32_t block, uint32_t end, int& index);

  BlockClient& disk_;
  const Holder holder_;
  uint32_t block_size_ = 0, clock_ = 0, taken_ = 0, used_at_ = 0;        // taken_ — сколько кусков получено из общей памяти
  Slot slots_[slot_count] = {};
  uint32_t checked_ = 0;
  bool tight_ = false;
};

}  // namespace files
