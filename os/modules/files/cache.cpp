#include "cache.hpp"
#include <stdlib.h>
#include <string.h>
#include "places.hpp"

namespace files {

void SectorCache::clear() {
  for (Slot& slot : slots_) {
    free(slot.data);
    slot = {};
  }
  Places::cache(holder_, -static_cast<int>(taken_));
  taken_ = 0;
}

int SectorCache::find(uint32_t block) const {
  for (uint32_t i = 0; i < slot_count; ++i) if (block - slots_[i].first < slots_[i].count) return static_cast<int>(i);  // без знака: раньше начала — тоже «нет»
  return -1;
}

// Кусок для новых данных: ещё не взятый, а если больше не дают — тот, что дольше всех не нужен. -1 — нет ни одного.
int SectorCache::room() {
  int oldest = -1, fresh = -1;
  for (uint32_t i = 0; i < slot_count; ++i) {
    if (!slots_[i].data) { if (fresh < 0) fresh = static_cast<int>(i); continue; }
    if (oldest < 0 || static_cast<int32_t>(slots_[i].used - slots_[oldest].used) < 0) oldest = static_cast<int>(i);
  }
  if (fresh >= 0 && Places::cache(holder_, 1)) {
    if ((slots_[fresh].data = static_cast<uint8_t*>(malloc(slot_size)))) { ++taken_; return fresh; }
    Places::cache(holder_, -1);
  }
  return oldest;
}

int SectorCache::load(uint32_t block, uint32_t end, int& index) {
  uint32_t count = first_read / block_size_;
  for (const Slot& slot : slots_) if (slot.count && slot.first + slot.count == block) count = slot.count * 2;
  if (count > slot_size / block_size_) count = slot_size / block_size_;
  if (count > end - block) count = end - block;
  for (const Slot& slot : slots_) if (slot.count && slot.first - block < count) count = slot.first - block;  // дальше уже прочитано
  index = room();
  if (index < 0) return OS_OK;
  Slot& slot = slots_[index];
  slot.count = 0;
  int status = disk_.read(block, 0, slot.data, count * block_size_);
  if (status < 0 && count > 1 && !disk_.lost()) status = disk_.read(block, 0, slot.data, (count = 1) * block_size_);
  if (status < 0) return status;
  slot.first = block;
  slot.count = count;
  return OS_OK;
}

int SectorCache::read(uint32_t block, uint32_t end, void* to) {
  int index = find(block);
  if (index < 0) {
    const int status = load(block, end, index);
    if (status < 0) return status;
    if (index < 0) return disk_.read(block, 0, to, block_size_);         // памяти под кэш не досталось
  }
  Slot& slot = slots_[index];
  slot.used = ++clock_;
  used_at_ = env::millis();
  memcpy(to, slot.data + (block - slot.first) * block_size_, block_size_);
  return OS_OK;
}

void SectorCache::written(uint32_t block, uint32_t count, const uint8_t* data) {
  for (Slot& slot : slots_) {
    if (!slot.count || block >= slot.first + slot.count || slot.first >= block + count) continue;
    if (!data) { slot.count = 0; continue; }
    const uint32_t from = block > slot.first ? block : slot.first;
    const uint32_t to = block + count < slot.first + slot.count ? block + count : slot.first + slot.count;
    memcpy(slot.data + (from - slot.first) * block_size_, data + (from - block) * block_size_, (to - from) * block_size_);
  }
}

}  // namespace files
