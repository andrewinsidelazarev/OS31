#include "partitions.hpp"
#include <string.h>
#include "os_abi.h"

namespace files {
namespace {

constexpr int chain_limit = 64;          // разделов в расширенном: защита от цепочки, замкнутой в кольцо
constexpr uint32_t gpt_entries = 1024;   // больше не бывает; защита от испорченного заголовка

uint16_t get16(const uint8_t* p) { return p[0] | p[1] << 8; }
uint32_t get32(const uint8_t* p) { return p[0] | p[1] << 8 | p[2] << 16 | static_cast<uint32_t>(p[3]) << 24; }
bool power_of_2(uint32_t n) { return n && !(n & (n - 1)); }

// Та же сумма CRC-32, что в архивах ZIP; считается по частям.
uint32_t crc32(uint32_t crc, const uint8_t* data, uint32_t size) {
  crc = ~crc;
  while (size--) {
    crc ^= *data++;
    for (int bit = 0; bit < 8; ++bit) crc = crc >> 1 ^ (crc & 1 ? 0xEDB88320u : 0);
  }
  return ~crc;
}

class Finder {
 public:
  Finder(const Disk& disk, Partition* out, int limit, uint8_t* work) : disk_(disk), out_(out), limit_(limit), table_(work), first_(work + disk.block_size) {}

  int run() {
    int status = read(0, table_);
    if (status < 0) return status;
    if (is_volume_start(table_)) {
      out_[0] = {0, end(), false};
      return 1;
    }
    if (!is_table(table_)) return 0;
    uint8_t entries[64];                 // table_ понадобится под блоки расширенного раздела
    memcpy(entries, table_ + 446, sizeof entries);
    for (int i = 0; i < 4; ++i) if (entries[i * 16 + 4] == 0xEE) return gpt();
    for (int i = 0; i < 4; ++i) {
      const uint8_t* const e = entries + i * 16;
      const uint8_t type = e[4];
      if (!type) continue;
      const uint32_t start = get32(e + 8), count = get32(e + 12);
      status = type == 0x05 || type == 0x0F || type == 0x85 ? extended(start) : add(start, count, type == 0xEF);
      if (status < 0) return status;
    }
    return found_;
  }

 private:
  uint32_t end() const { return disk_.blocks ? disk_.blocks : 0xFFFFFFFF; }
  int read(uint32_t block, uint8_t* to) { return disk_.read(disk_.context, block, 1, to); }

  // Таблица MBR: подпись и у каждой записи признак загрузки — 0 или #80.
  static bool is_table(const uint8_t* block) {
    if (get16(block + 510) != 0xAA55) return false;
    for (int i = 0; i < 4; ++i) if (block[446 + i * 16] & 0x7F) return false;
    return true;
  }

  // Раздел годится, если он весь на диске и начинается с тома. Нечитаемый первый блок — не повод отказаться от
  // остальных разделов, а вот вынутый носитель — повод.
  int add(uint32_t start, uint32_t count, bool hidden) {
    if (!start || !count || start >= end() || found_ == limit_) return OS_OK;
    if (count > end() - start) count = end() - start;
    const int status = read(start, first_);
    if (status == OS_E_NO_MEDIA) return status;
    if (status < 0 || !is_volume_start(first_)) return OS_OK;
    for (int i = 0; i < found_; ++i) if (out_[i].start == start) return OS_OK;
    out_[found_++] = {start, count, hidden};
    return OS_OK;
  }

  // Расширенный раздел: в каждом звене цепочки — запись о разделе (начало — от этого звена) и о следующем звене
  // (начало — от первого).
  int extended(uint32_t base) {
    uint32_t link = base;
    for (int i = 0; i < chain_limit && link && link < end(); ++i) {
      int status = read(link, table_);
      if (status == OS_E_NO_MEDIA) return status;
      if (status < 0 || !is_table(table_)) return OS_OK;
      const uint32_t start = get32(table_ + 446 + 8), count = get32(table_ + 446 + 12), next = get32(table_ + 462 + 8);
      const bool used = table_[446 + 4], more = table_[462 + 4];
      if (used && start < end() - link) status = add(link + start, count, table_[446 + 4] == 0xEF);
      if (status < 0) return status;
      if (!more || !next || next >= end() - base) return OS_OK;
      link = base + next;
    }
    return OS_OK;
  }

  // Заголовок GPT в блоке at. true — цел, таблица под ним — тоже.
  bool gpt_header(uint32_t at, uint32_t& first, uint32_t& count, uint32_t& size) {
    if (read(at, table_) < 0 || memcmp(table_, "EFI PART", 8)) return false;
    const uint32_t length = get32(table_ + 12), sum = get32(table_ + 16);
    if (length < 92 || length > disk_.block_size) return false;
    memset(table_ + 16, 0, 4);  // сумма считается так, будто на её месте нули
    if (crc32(0, table_, length) != sum || get32(table_ + 24) != at || get32(table_ + 28) || get32(table_ + 76)) return false;
    first = get32(table_ + 72); count = get32(table_ + 80); size = get32(table_ + 84);
    const uint32_t entries_sum = get32(table_ + 88);
    if (!count || count > gpt_entries || size < 128 || size > disk_.block_size || !power_of_2(size)) return false;
    uint32_t actual = 0;
    for (uint32_t left = count * size, block = first; left; ++block) {
      const uint32_t part = left < disk_.block_size ? left : disk_.block_size;
      if (read(block, table_) < 0) return false;
      actual = crc32(actual, table_, part);
      left -= part;
    }
    return actual == entries_sum;
  }

  int gpt() {
    static constexpr uint8_t efi[16] = {0x28, 0x73, 0x2A, 0xC1, 0x1F, 0xF8, 0xD2, 0x11, 0xBA, 0x4B, 0x00, 0xA0, 0xC9, 0x3E, 0xC9, 0x3B};
    uint32_t first, count, size;
    if (!gpt_header(1, first, count, size) && !(disk_.blocks > 1 && gpt_header(disk_.blocks - 1, first, count, size))) return 0;
    for (uint32_t i = 0; i < count; ++i) {
      const int status = read(first + i * size / disk_.block_size, table_);
      if (status < 0) return status;
      const uint8_t* const e = table_ + i * size % disk_.block_size;
      bool used = false;
      for (int k = 0; k < 16; ++k) used |= e[k] != 0;
      const uint32_t from = get32(e + 32), to = get32(e + 40);
      if (!used || get32(e + 36) || get32(e + 44) || to < from) continue;  // дальше 2^32 блоков наши диски не адресуются
      const int added = add(from, to - from + 1, !memcmp(e, efi, sizeof efi));
      if (added < 0) return added;
    }
    return found_;
  }

  const Disk& disk_;
  Partition* const out_;
  const int limit_;
  uint8_t* const table_;
  uint8_t* const first_;
  int found_ = 0;
};

}  // namespace

// Правила те же, что у FatFs (check_fs): что пройдёт здесь, то она и откроет.
bool is_volume_start(const uint8_t* b) {
  const bool sign = get16(b + 510) == 0xAA55;
  if (sign && !memcmp(b, "\xEB\x76\x90" "EXFAT   ", 11)) return true;
  if (b[0] != 0xEB && b[0] != 0xE9 && b[0] != 0xE8) return false;
  if (sign && !memcmp(b + 82, "FAT32   ", 8)) return true;
  // Дискеты времён MS-DOS: ни подписи, ни названия — только правдоподобные числа.
  const uint32_t sector = get16(b + 11);
  return power_of_2(sector) && sector >= 512 && sector <= 4096 && power_of_2(b[13]) && get16(b + 14) && b[16] >= 1 && b[16] <= 2 &&
         get16(b + 17) && (get16(b + 19) >= 4 || get32(b + 32) >= 0x10000) && get16(b + 22);
}

int find_partitions(const Disk& disk, Partition* out, int limit, uint8_t* work) { return Finder(disk, out, limit, work).run(); }

}  // namespace files
