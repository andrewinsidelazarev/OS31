// Проверка exFAT на уже открытом томе. Метаданные читаем через Audit в обход окон и кэша FatFs.
// Занятость определяет bitmap, а не значения FAT. У NoFatChain в FAT может остаться что угодно.
#include "audit.hpp"
#include <stdlib.h>
#include <string.h>

namespace files {
namespace {

constexpr uint32_t end_marker = 0xFFFFFFFF, bad_marker = 0xFFFFFFF7;
constexpr uint32_t chunk_bytes = 32768, directory_limit = 0x10000000;
uint32_t le16(const uint8_t* p) { return p[0] | uint32_t(p[1]) << 8; }
uint32_t le32(const uint8_t* p) { return le16(p) | le16(p + 2) << 16; }
uint64_t le64(const uint8_t* p) { return le32(p) | uint64_t(le32(p + 4)) << 32; }
uint32_t smaller(uint32_t a, uint32_t b) { return a < b ? a : b; }
uint32_t sum32(uint32_t sum, uint8_t b) { return ((sum >> 1) | (sum << 31)) + b; }
uint16_t sum16(uint16_t sum, uint8_t b) { return static_cast<uint16_t>(((sum >> 1) | (sum << 15)) + b); }
bool mutable_byte(uint32_t pos) { return pos == 106 || pos == 107 || pos == 112; }
bool bit(const uint8_t* map, uint32_t i) { return (map[i / 8] >> (i % 8)) & 1; }
void mark(uint8_t* map, uint32_t i) { map[i / 8] |= static_cast<uint8_t>(1u << (i % 8)); }

struct Stream {
  uint32_t first, count;
  bool flat;
};

// В стеке только ещё не прочитанные папки. Цепочка проверена и занята до помещения в стек.
struct Pending {
  Pending* older;
  uint32_t used;
  Stream dirs[128];
};

struct Special {
  uint32_t cluster = 0, sector = 0;
  uint64_t bytes = 0;
};

class Exfat {
 public:
  explicit Exfat(Audit& audit) : a(audit), r(audit.r) {}
  ~Exfat() {
    while (pending) release();
    free(owned);
    free(bad);
    free(upper);
    free(page);
  }
  int run();

 private:
  Audit& a;
  files_audit& r;
  uint32_t fat = 0, heap = 0, spc = 0, root = 0, map_size = 0;
  uint8_t* owned = nullptr;
  uint8_t* bad = nullptr;                  // выделяется, только если встретилась метка BAD
  uint16_t* upper = nullptr;
  uint8_t* page = nullptr;
  uint32_t cached = end_marker, claimed = 0;
  Pending* pending = nullptr;
  Special bitmap, upcase;
  uint32_t upper_sum = 0;
  bool label = false, usable = true, can_hash = false, incomplete = false;

  bool valid(uint32_t c) const { return c >= 2 && c - 2 < r.clusters; }
  uint32_t start(uint32_t c) const { return heap + (c - 2) * spc; }
  uint32_t table_sector(uint32_t c) const { return fat + c / (a.block / 4); }
  void issue(uint32_t& counter, uint32_t sector, uint32_t cluster = 0) {
    ++counter;
    ++r.errors;
    if (r.first_issue == end_marker) r.first_issue = sector;
    if (!r.first_cluster && valid(cluster)) r.first_cluster = cluster;
  }
  int boot();
  bool geometry(const uint8_t* p);
  int table();
  int link(uint32_t c, uint32_t& next);
  int claim(Stream& file, uint64_t bytes, uint32_t reference, bool is_root = false);
  int duplicate(const Stream& file, uint32_t c, uint32_t sector);
  int push(const Stream& dir);
  void release();
  int special(const Stream& top);
  int letters();
  int scan(const Stream& dir);
  int entry(const uint8_t* set, uint32_t sector);
  bool name(const uint8_t* set, uint32_t chars) const;
  int compare();

  // Читаем только уже проверенную часть цепочки. FAT и содержимое используют разные буферы.
  template<class Part>
  int visit(const Stream& file, uint64_t bytes, Part part) {
    uint32_t c = file.first;
    for (uint32_t i = 0; i < file.count && bytes; ++i) {
      for (uint32_t offset = 0; offset < spc && bytes; ) {
        const uint32_t chunk = smaller(spc - offset, chunk_bytes / a.block);
        const uint32_t size = bytes < chunk * a.block ? static_cast<uint32_t>(bytes) : chunk * a.block;
        const uint32_t count = (size + a.block - 1) / a.block;
        const uint32_t at = start(c) + offset;
        int status = a.read(at, count, a.buf);
        if (status < 0) return status;
        status = part(at, size);
        if (status < 0) return status;
        bytes -= size;
        offset += count;
      }
      if (i + 1 == file.count || !bytes) break;
      if (file.flat) ++c;
      else {
        const int status = link(c, c);
        if (status < 0) return status;
        if (!valid(c)) return OS_E_IO;      // после проверки цепочка изменилась
      }
    }
    return OS_OK;
  }
};

bool Exfat::geometry(const uint8_t* p) {
  const uint64_t total = le64(p + 72);
  fat = le32(p + 80);
  const uint32_t length = le32(p + 84);
  heap = le32(p + 88);
  r.clusters = le32(p + 92);
  root = le32(p + 96);
  if (p[108] < 9 || p[108] > 12 || (1u << p[108]) != a.block || p[109] > 25 - p[108] ||
      p[110] != 1 || le16(p + 104) != 0x100 || total > a.limit || fat < 24 ||
      uint64_t(fat) + length > heap || !r.clusters || r.clusters > 0x7FFFFFFD ||
      uint64_t(length) * a.block < uint64_t(r.clusters + 2) * 4 || !valid(root)) return false;
  spc = 1u << p[109];
  if (heap + uint64_t(r.clusters) * spc > total ||
      a.fs.fatbase != fat || a.fs.fsize != length || a.fs.database != heap || a.fs.dirbase != root ||
      a.fs.n_fatent != r.clusters + 2 || a.fs.csize != spc) return false;
  r.total_sectors = static_cast<uint32_t>(total);
  r.cluster_size = a.block * spc;
  map_size = (r.clusters + 7) / 8;
  r.fsinfo = p[112];
  const uint32_t flags = le16(p + 106);
  r.dirty = (flags >> 1) & 1;
  if (r.dirty) ++r.warnings;
  if (flags & ~2u) issue(r.boot_errors, 0); // ActiveFat при одной FAT, MediaFailure или неподдерживаемые признаки
  return true;
}

int Exfat::boot() {
  if (a.limit < 24 || a.block < 512 || a.block > 4096) {
    issue(r.boot_errors, 0);
    usable = false;
    return OS_OK;
  }
  uint32_t sums[2] = {};
  bool different = false;
  for (uint32_t i = 0; i < 12; ++i) {
    for (uint32_t copy = 0; copy < 2; ++copy) {
      const uint32_t sector = i + copy * 12;
      uint8_t* const p = a.buf + copy * a.block;
      const int status = a.read(sector, 1, p);
      if (status < 0) return status;
      bool valid_boot = true;
      if (!i) {
        valid_boot = !memcmp(p, "\xEB\x76\x90" "EXFAT   ", 11) && le16(p + 510) == 0xAA55;
        for (uint32_t j = 11; j < 64; ++j) if (p[j]) valid_boot = false;
        if (!copy && !geometry(p)) { usable = false; valid_boot = false; }
      } else if (i <= 8) {
        valid_boot = le32(p + a.block - 4) == 0xAA550000;
      }
      if (i == 11) {
        for (uint32_t j = 0; j < a.block; j += 4) if (le32(p + j) != sums[copy]) valid_boot = false;
      } else {
        // VolumeFlags и PercentInUse в резервной копии могут остаться прежними.
        for (uint32_t j = 0; j < a.block; ++j) if (i || !mutable_byte(j)) {
          sums[copy] = sum32(sums[copy], p[j]);
          if (copy && p[j] != a.buf[j]) different = true;
        }
      }
      if (!valid_boot) issue(r.boot_errors, sector);
    }
  }
  if (different) issue(r.boot_errors, 12);
  return OS_OK;
}

int Exfat::table() {
  const uint32_t per = a.block / 4;
  const uint32_t sectors = (r.clusters + 2 + per - 1) / per;
  for (uint32_t i = 0; i < sectors; ) {
    const uint32_t count = smaller(sectors - i, chunk_bytes / a.block);
    int status = a.read(fat + i, count, a.buf);
    if (status < 0) return status;
    if (!i && (le32(a.buf) != 0xFFFFFFF8 || le32(a.buf + 4) != end_marker)) issue(r.broken, fat);
    const uint32_t entries = smaller(per * count, r.clusters + 2 - i * per);
    for (uint32_t j = i ? 0 : 2; j < entries; ++j) {
      if (le32(a.buf + j * 4) != bad_marker) continue;
      if (!bad && !(bad = static_cast<uint8_t*>(calloc(map_size, 1)))) return OS_E_NO_MEMORY;
      mark(bad, i * per + j - 2);
    }
    i += count;
    status = a.progress(2, 20 + static_cast<uint32_t>(uint64_t(i) * 280 / sectors));
    if (status < 0) return status;
  }
  return OS_OK;
}

int Exfat::link(uint32_t c, uint32_t& next) {
  const uint32_t sector = table_sector(c);
  if (cached != sector) {
    const int status = a.read(sector, 1, page);
    if (status < 0) return status;
    cached = sector;
  }
  next = le32(page + c % (a.block / 4) * 4);
  return OS_OK;
}

// Отличить цикл от пересечения без второй карты на весь диск: только при повторе проверяем свою цепочку.
int Exfat::duplicate(const Stream& file, uint32_t c, uint32_t sector) {
  incomplete = true;
  uint32_t test = file.first;
  if (!file.flat) for (uint32_t i = 0; i < file.count; ++i) {
    if (test == c) {
      issue(r.cycles, sector, c);
      return OS_OK;
    }
    const int status = link(test, test);
    if (status < 0) return status;
    if (!valid(test)) return OS_E_IO;
  }
  issue(r.cross_links, sector, c);
  return OS_OK;
}

int Exfat::claim(Stream& file, uint64_t bytes, uint32_t reference, bool is_root) {
  const uint64_t needed = bytes ? (bytes - 1) / r.cluster_size + 1 : 0;
  uint32_t c = file.first;
  if (!needed && !is_root) {
    if (c || file.flat) issue(r.sizes, reference, c);
    return OS_OK;
  }
  if (!valid(c) || (file.flat && needed > r.clusters - (c - 2))) {
    incomplete = true;
    issue(r.broken, reference, c);
    return OS_OK;
  }
  uint32_t sector = reference;
  for (;;) {
    if (bit(owned, c - 2)) return duplicate(file, c, sector);
    uint32_t next = 0;
    if (!file.flat) {
      sector = table_sector(c);
      const int status = link(c, next);
      if (status < 0) return status;
      if (next != end_marker && !valid(next)) {
        incomplete = true;
        issue(r.broken, sector, c);
        return OS_OK;
      }
    }
    mark(owned, c - 2);
    ++file.count;
    if (!(++claimed % 8192)) {
      const int status = a.progress(3, 300 + static_cast<uint32_t>(uint64_t(claimed) * 449 / r.clusters));
      if (status < 0) return status;
    }
    if (file.flat ? file.count == needed : next == end_marker) break;
    c = file.flat ? c + 1 : next;
  }
  if (!is_root && needed != file.count) issue(r.sizes, reference, file.first);
  return OS_OK;
}

int Exfat::push(const Stream& dir) {
  if (!pending || pending->used == 128) {
    auto* p = static_cast<Pending*>(malloc(sizeof(Pending)));
    if (!p) return OS_E_NO_MEMORY;
    p->older = pending;
    p->used = 0;
    pending = p;
  }
  pending->dirs[pending->used++] = dir;
  return OS_OK;
}

void Exfat::release() {
  Pending* old = pending;
  pending = old->older;
  free(old);
}

// Служебные записи могут идти после обычных файлов. Сначала найдём карту и таблицу букв,
// затем обойдём корень вместе с остальными папками, уже зная преобразование имён на этом томе.
int Exfat::special(const Stream& top) {
  bool done = false;
  int status = visit(top, uint64_t(top.count) * r.cluster_size, [&](uint32_t at, uint32_t size) -> int {
    for (uint32_t i = 0; i < size && !done; i += 32) {
      const uint8_t* const p = a.buf + i;
      const uint32_t sector = at + i / a.block;
      if (!*p) { done = true; break; }
      if (*p == 0x83) {
        if (label || p[1] > 11) issue(r.names, sector, root);
        label = true;
      }
      if (*p != 0x81 && *p != 0x82) continue;
      Special& file = *p == 0x81 ? bitmap : upcase;
      if (file.sector) {
        issue(*p == 0x81 ? r.bitmap_errors : r.upcase_errors, sector, root);
        continue;
      }
      file = {le32(p + 20), sector, le64(p + 24)};
      if (*p == 0x82) upper_sum = le32(p + 4);
      else if (p[1]) issue(r.bitmap_errors, sector, file.cluster);
    }
    return OS_OK;
  });
  if (status < 0) return status;
  if (!valid(bitmap.cluster) || bitmap.bytes != map_size || start(bitmap.cluster) != a.fs.bitbase) {
    issue(r.bitmap_errors, bitmap.sector ? bitmap.sector : start(root), bitmap.cluster);
    usable = false;
    return OS_OK;
  }
  Stream map{bitmap.cluster, 0, false};
  const uint32_t before = r.errors;
  status = claim(map, bitmap.bytes, bitmap.sector);
  if (status < 0) return status;
  if (before != r.errors) {
    issue(r.bitmap_errors, bitmap.sector, bitmap.cluster);
    usable = false;
    return OS_OK;
  }
  return letters();
}

int Exfat::letters() {
  if (!valid(upcase.cluster) || !upcase.bytes || upcase.bytes > 65536 * 2 || upcase.bytes % 2) {
    issue(r.upcase_errors, upcase.sector ? upcase.sector : start(root), upcase.cluster);
    return OS_OK;
  }
  Stream file{upcase.cluster, 0, false};
  const uint32_t before = r.errors;
  int status = claim(file, upcase.bytes, upcase.sector);
  if (status < 0) return status;
  if (before != r.errors) {
    issue(r.upcase_errors, upcase.sector, upcase.cluster);
    return OS_OK;
  }
  upper = static_cast<uint16_t*>(malloc(65536 * sizeof(*upper)));
  if (!upper) return OS_E_NO_MEMORY;
  uint32_t sum = 0, pos = 0;
  bool run = false, corrupt = false;
  status = visit(file, upcase.bytes, [&](uint32_t, uint32_t size) -> int {
    for (uint32_t i = 0; i < size; i += 2) {
      sum = sum32(sum32(sum, a.buf[i]), a.buf[i + 1]);
      const uint32_t value = le16(a.buf + i);
      if (run) {                         // FFFF, длина: отрезок, где код буквы не меняется
        run = false;
        if (!value || value > 65536 - pos) { corrupt = true; continue; }
        for (uint32_t j = 0; j < value; ++j, ++pos) upper[pos] = static_cast<uint16_t>(pos);
      } else if (pos == 65536) corrupt = true;
      else if (value == 0xFFFF && pos != 0xFFFF) run = true;
      else upper[pos++] = static_cast<uint16_t>(value);
    }
    return OS_OK;
  });
  if (status < 0) return status;
  can_hash = !corrupt && !run && pos == 65536 && sum == upper_sum;
  // Первые 128 отображений обязательны и для таблиц нестандартной версии.
  for (uint32_t c = 0; can_hash && c < 128; ++c) {
    if (upper[c] != (c >= 'a' && c <= 'z' ? c - 32 : c)) can_hash = false;
  }
  if (!can_hash) issue(r.upcase_errors, start(file.first), file.first);
  return OS_OK;
}

bool Exfat::name(const uint8_t* set, uint32_t chars) const {
  if (!chars || set[1] != 1 + (chars + 14) / 15) return false;
  uint16_t hash = 0;
  bool high = false, dots = true;
  for (uint32_t i = 0; i < chars; ++i) {
    const uint8_t* part = set + 64 + i / 15 * 32;
    if (part[0] != 0xC1 || part[1]) return false;
    const uint32_t c = le16(part + 2 + i % 15 * 2);
    if (c < 32 || (c < 128 && strchr("\"*/:<>?\\|", static_cast<int>(c)))) return false;
    if (high != (c >= 0xDC00 && c <= 0xDFFF)) return false;
    high = c >= 0xD800 && c <= 0xDBFF;
    if (c != '.') dots = false;
    if (can_hash) {
      hash = sum16(hash, static_cast<uint8_t>(upper[c]));
      hash = sum16(hash, static_cast<uint8_t>(upper[c] >> 8));
    }
  }
  return !high && !(dots && chars <= 2) && (!can_hash || hash == le16(set + 36));
}

int Exfat::entry(const uint8_t* set, uint32_t sector) {
  uint16_t checksum = 0;
  for (uint32_t i = 0; i < (1u + set[1]) * 32; ++i) if (i != 2 && i != 3) checksum = sum16(checksum, set[i]);
  if (set[32] != 0xC0) {
    incomplete = true;
    issue(r.names, sector);
    return OS_OK;
  }
  const uint32_t flags = set[33], attrs = le16(set + 4);
  const uint64_t written = le64(set + 40), size = le64(set + 56);
  Stream file{le32(set + 52), 0, (flags & 2) != 0};
  const bool folder = (attrs & 0x10) != 0;
  if (checksum != le16(set + 2) || !name(set, set[35])) issue(r.names, sector, file.first);
  if ((flags & ~2u) != 1 || (attrs & ~0x37u)) issue(r.broken, sector, file.first);
  if (written > size || size > uint64_t(r.clusters) * r.cluster_size ||
      (folder && (!size || written != size || size % r.cluster_size || size > directory_limit)))
    issue(r.sizes, sector, file.first);
  const int status = claim(file, size, sector);
  if (status < 0) return status;
  if (folder) {
    ++r.dirs;
    if (size && size <= directory_limit && size == uint64_t(file.count) * r.cluster_size) return push(file);
    incomplete = true;
  } else {
    ++r.files;
    const uint64_t bytes = (uint64_t(r.bytes_hi) << 32) + r.bytes_lo + size;
    if (bytes < size) { issue(r.sizes, sector, file.first); return OS_OK; }
    r.bytes_lo = static_cast<uint32_t>(bytes);
    r.bytes_hi = static_cast<uint32_t>(bytes >> 32);
  }
  return OS_OK;
}

int Exfat::scan(const Stream& dir) {
  // Один набор может пересечь границу сектора, кластера и даже фрагмента цепочки.
  uint8_t set[19 * 32];                 // основная запись + поток + 17 частей имени
  uint32_t used = 0, first = 0;
  bool ended = false, tail = false;
  const int status = visit(dir, uint64_t(dir.count) * r.cluster_size, [&](uint32_t at, uint32_t size) -> int {
    for (uint32_t i = 0; i < size; i += 32) {
      const uint8_t* p = a.buf + i;
      const uint32_t sector = at + i / a.block;
      if (used && (*p & 0xC0) != 0xC0) {
        incomplete = true;
        issue(r.names, first, dir.first);
        used = 0;
      }
      if (!*p) { ended = true; continue; }
      if (ended) {
        incomplete = true;
        if (!tail) issue(r.names, sector, dir.first);
        tail = true;
        continue;
      }
      if (!(*p & 0x80)) continue;           // удалённая запись
      if (used) {
        memcpy(set + used * 32, p, 32);
        if (++used == set[1] + 1u) {
          const int result = entry(set, first);
          if (result < 0) return result;
          used = 0;
        }
      } else if (*p == 0x85 && p[1] >= 2 && p[1] <= 18) {
        memcpy(set, p, 32);
        first = sector;
        used = 1;
      } else if (*p == 0x81 || *p == 0x82 || *p == 0x83) {
        if (dir.first != root) issue(r.names, sector, dir.first);
      } else if (*p == 0xA0 && dir.first == root && !p[1]) {
        uint16_t checksum = 0;
        for (uint32_t n = 0; n < 32; ++n) if (n != 2 && n != 3) checksum = sum16(checksum, p[n]);
        if (checksum != le16(p + 2)) issue(r.names, sector, root);
      } else {
        incomplete = true;
        issue(r.names, sector, dir.first);
      }
    }
    return OS_OK;
  });
  if (status == OS_OK && used) { incomplete = true; issue(r.names, first, dir.first); }
  return status;
}

int Exfat::compare() {
  const Stream map{bitmap.cluster, (map_size - 1) / r.cluster_size + 1, false};
  uint32_t index = 0;
  bool suspect = false;
  const int status = visit(map, map_size, [&](uint32_t at, uint32_t size) -> int {
    const uint32_t bits = smaller(size * 8, r.clusters - index);
    for (uint32_t i = 0; i < bits; ++i, ++index) {
      const bool used = bit(a.buf, i), found = bit(owned, index);
      if (!used) {
        ++r.free;
        if (found) issue(r.bitmap_errors, at + i / (a.block * 8), index + 2);
      } else if (bad && bit(bad, index)) {
        // У NoFatChain метка BAD не доказывает неисправность. Предупреждаем и не разрешаем ремонт.
        if (found) suspect = true;
        else ++r.bad;
        if (!r.first_cluster) r.first_cluster = index + 2;
        if (r.first_issue == end_marker) r.first_issue = table_sector(index + 2);
      } else if (!found && !incomplete) {
        // После обрыва дерева отсутствие владельца ещё не означает потерю.
        issue(r.lost, at + i / (a.block * 8), index + 2);
      }
    }
    return a.progress(4, 750 + static_cast<uint32_t>(uint64_t(index) * 250 / r.clusters));
  });
  if (status < 0) return status;
  if (r.bad) ++r.warnings;
  if (suspect) ++r.warnings;
  const uint32_t percent = static_cast<uint32_t>(uint64_t(r.clusters - r.free) * 100 / r.clusters);
  if (r.fsinfo != 0xFF && r.fsinfo != percent) {
    ++r.fsinfo_errors;
    ++r.warnings;
    if (r.first_issue == end_marker) r.first_issue = 0;
  }
  r.complete = !incomplete;
  return OS_OK;
}

int Exfat::run() {
  int status = a.progress(1, 0);
  if (status == OS_OK) status = boot();
  if (status < 0 || !usable) return status;
  owned = static_cast<uint8_t*>(calloc(map_size, 1));
  page = static_cast<uint8_t*>(malloc(a.block));
  if (!owned || !page) return OS_E_NO_MEMORY;
  status = a.progress(2, 20);
  if (status == OS_OK) status = table();
  if (status == OS_OK) status = a.progress(3, 300);
  if (status < 0) return status;
  Stream top{root, 0, false};
  r.dirs = 1;
  status = claim(top, 0, 0, true);
  if (status < 0 || !top.count) return status;
  if (uint64_t(top.count) * r.cluster_size > directory_limit) {
    issue(r.sizes, start(root), root);
    return OS_OK;
  }
  status = special(top);
  if (status < 0 || !usable) return status;
  status = scan(top);
  while (status == OS_OK && pending) {
    const Stream dir = pending->dirs[--pending->used];
    if (!pending->used) release();
    status = scan(dir);
  }
  if (status == OS_OK) status = a.progress(4, 750);
  return status < 0 ? status : compare();
}

}  // namespace

int Audit::exfat() { return Exfat(*this).run(); }

}  // namespace files
