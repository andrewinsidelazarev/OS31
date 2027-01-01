// FAT32. Два бита на кластер и стек непросмотренных папок в куче. Глубина дерева
// не расходует стек потока диска. Обе копии читаются по частям даже на большой SD.
#include "audit.hpp"
#include <stdlib.h>
#include <string.h>

namespace files {
namespace {
constexpr uint32_t mask = 0x0FFFFFFF, reserved = 0x0FFFFFF0, bad_mark = 0x0FFFFFF7, end_mark = 0x0FFFFFF8;
constexpr uint32_t half = 16384;
uint32_t word(const uint8_t* p) { return p[0] | p[1] << 8; }
uint32_t dword(const uint8_t* p) { return word(p) | word(p + 2) << 16; }

struct Folder { uint32_t first, parent; };

struct LongName {
  uint32_t next = 0, sum = 0;
  uint32_t units = 0;
  uint16_t text[260];
  bool pending = false;
  bool valid() const {
    bool high = false;
    for (uint32_t i = 0; i < units; ++i) {
      const uint16_t ch = text[i];
      if (!ch) {
        if (!i || high || units - i > 13) return false;
        for (++i; i < units; ++i) if (text[i] != 0xFFFF) return false;
        return true;
      }
      if (i >= 255 || ch == 0xFFFF || ch < 32 || (ch < 128 && strchr("\"*/:<>?\\|", ch))) return false;
      if (high != (ch >= 0xDC00 && ch <= 0xDFFF)) return false;
      high = ch >= 0xD800 && ch <= 0xDBFF;
    }
    return !high;
  }
  void discard(files_audit& r) {
    if (pending) ++r.names;
    pending = false;
  }
  void piece(const uint8_t* p, files_audit& r) {
    if (p[0] & 0x40) {
      discard(r);
      pending = true;
      next = p[0] & 0x3F;
      units = next * 13;
      sum = p[13];
    }
    if (!pending || !next || next > 20 || (p[0] & ~0x40) != next || p[12] || p[13] != sum || word(p + 26)) {
      ++r.names;
      pending = false;
    } else {
      --next;
      static constexpr uint8_t offsets[] = {1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30};
      for (uint32_t i = 0; i < 13; ++i) text[next * 13 + i] = static_cast<uint16_t>(word(p + offsets[i]));
    }
  }
  void finish(const uint8_t* p, files_audit& r) {
    if (!pending) return;
    uint8_t check = 0;
    for (int i = 0; i < 11; ++i) check = static_cast<uint8_t>((check >> 1) + (check << 7) + p[i]);
    if (next || check != sum || p[0] == '.' || !valid()) ++r.names;
    pending = false;
  }
};

class FatTree {
 public:
  FatTree(Audit& audit, uint32_t base) : a(audit), r(audit.r), fat(base), block(a.block), per(r.cluster_size / block) {}
  ~FatTree() { free(map); free(todo); }
  int check() {
    map = static_cast<uint8_t*>(calloc((r.clusters + 3) / 4, 1));
    if (!map) return OS_E_NO_MEMORY;
    const int status = tables();
    if (status < 0) return status;
    const uint32_t root = a.fs.dirbase;
    if (!push(root, 0)) return OS_E_NO_MEMORY;
    while (pending) {
      const Folder folder = todo[--pending];
      uint32_t length;
      if (const int s = claim(folder.first, length); s < 0) return s;
      if (!length) { incomplete = true; continue; }
      ++r.dirs;
      if (const int s = directory(folder, length); s < 0) return s;
    }
    if (!incomplete) {
      for (uint32_t i = 0; i < r.clusters; ++i) {
        if (!(i & 8191)) {
          const int s = a.progress(4, 750 + static_cast<uint64_t>(i) * 250 / r.clusters);
          if (s < 0) return s;
        }
        if (state(i + 2) == Orphan) {
          ++r.lost;
          problem(i + 2);
        }
      }
      r.complete = 1;
    }
    return OS_OK;
  }

 private:
  enum State { Unavailable, Orphan, Current, Owned };
  State state(uint32_t c) const {
    const uint32_t bit = c - 2;
    return static_cast<State>((map[bit / 4] >> ((bit % 4) * 2)) & 3);
  }
  void mark(uint32_t c, State value) {
    const uint32_t bit = c - 2, shift = (bit % 4) * 2;
    uint8_t& old = map[bit / 4];
    old = static_cast<uint8_t>((old & ~(3 << shift)) | value << shift);
  }
  void problem(uint32_t c) {
    if (!r.first_cluster) r.first_cluster = c;
    if (r.first_issue == UINT32_MAX) r.first_issue = fat + c / (block / 4);
  }
  bool legal(uint32_t c) const { return c >= 2 && c - 2 < r.clusters; }
  bool push(uint32_t first, uint32_t parent) {
    if (pending >= capacity) {
      if (capacity >= 131072) return false;
      const uint32_t more = capacity ? capacity * 2 : 32;
      auto* grown = static_cast<Folder*>(realloc(todo, more * sizeof(Folder)));
      if (!grown) return false;
      capacity = more;
      todo = grown;
    }
    todo[pending++] = {first, parent};
    return true;
  }
  int tables() {
    const uint32_t size = a.fs.fsize;
    // При выключенном зеркалировании (бит 7) вторая таблица может законно отличаться.
    const bool compare = a.fs.n_fats == 2 && mirrored;
    for (uint32_t at = 0; at < size;) {
      const uint32_t count = size - at < half / block ? size - at : half / block;
      int s = a.progress(2, 20 + static_cast<uint64_t>(at) * 280 / size);
      if (s < 0) return s;
      s = a.read(fat + at, count, a.buf);
      if (s < 0) return s;
      if (compare) {
        s = a.read(fat + size + at, count, a.buf + half);
        if (s < 0) return s;
        for (uint32_t j = 0; j < count; ++j) {
          if (memcmp(a.buf + j * block, a.buf + half + j * block, block) != 0) {
            if (r.first_issue == UINT32_MAX) r.first_issue = fat + size + at + j;
            ++r.mismatch;
          }
        }
      }
      if (!at) {
        const uint32_t first = dword(a.buf) & mask, flags = dword(a.buf + 4) & mask;
        if (first != (0x0FFFFF00 | media) || (flags & 0x03FFFFFF) != 0x03FFFFFF) {
          ++r.broken;
          if (r.first_issue == UINT32_MAX) r.first_issue = fat;
        }
        r.dirty = (flags & 0x0C000000) != 0x0C000000;
      }
      const uint64_t base = static_cast<uint64_t>(at) * (block / 4);
      for (uint32_t i = at ? 0 : 2; i < count * block / 4 && base + i < r.clusters + 2; ++i) {
        const uint32_t c = static_cast<uint32_t>(base + i), link = dword(a.buf + 4 * i) & mask;
        if (!link) ++r.free;
        else if (link == bad_mark) ++r.bad;
        else {
          mark(c, Orphan);
          if (link < end_mark && (!legal(link) || link >= reserved)) { ++r.broken; problem(c); }
        }
      }
      at += count;
    }
    return OS_OK;
  }
  // Нижняя половина буфера — окно FAT, верхняя — записи папки. При осмотре
  // файлов текущая порция каталога остаётся на месте.
  int follow(uint32_t c, uint32_t& next) {
    const uint32_t sector = c / (block / 4);
    if (sector - window >= loaded) {
      window = sector / (half / block) * (half / block);
      loaded = a.fs.fsize - window < half / block ? a.fs.fsize - window : half / block;
      const int s = a.read(fat + window, loaded, a.buf);
      if (s < 0) return s;
    }
    next = dword(a.buf + (sector - window) * block + c * 4 % block) & mask;
    return OS_OK;
  }
  int claim(uint32_t start, uint32_t& length) {
    uint32_t c = start;
    length = 0;
    for (;;) {
      if (!legal(c)) {
        if (!length) ++r.broken; // неверную ссылку внутри FAT уже учли в tables()
        if (!r.first_cluster) r.first_cluster = c;
        incomplete = true;
        break;
      }
      const State now = state(c);
      if (now != Orphan) {
        if (now == Owned) ++r.cross_links;
        else if (now == Current) ++r.cycles;
        else ++r.broken;
        problem(c);
        incomplete = true;
        break;
      }
      mark(c, Current);
      ++length;
      if (!(++visited & 1023) || visited == 1) {
        const int s = a.progress(3, 300 + static_cast<uint64_t>(visited) * 450 / (r.clusters - r.free));
        if (s < 0) return s;
      }
      if (const int s = follow(c, c); s < 0) return s;
      if (c >= end_mark) break;
    }
    // Отличаем замыкание внутри этой цепочки от пересечения с уже пройденной.
    c = start;
    for (uint32_t i = 0; i < length; ++i) {
      mark(c, Owned);
      if (i + 1 == length) break;
      if (!((i + 1) & 4095)) {
        if (const int s = a.progress(3, 300); s < 0) return s;
      }
      if (const int s = follow(c, c); s < 0) return s;
      if (!legal(c) || state(c) != Current) return OS_E_CHANGED;
    }
    return OS_OK;
  }
  int directory(Folder folder, uint32_t length) {
    uint32_t c = folder.first;
    LongName name;
    for (uint32_t i = 0; i < length; ++i) {
      if (!legal(c)) return OS_E_CHANGED;
      const uint32_t base = a.fs.database + (c - 2) * per;
      for (uint32_t at = 0; at < per;) {
        const uint32_t n = per - at < half / block ? per - at : half / block;
        if (const int s = a.read(base + at, n, a.buf + half); s < 0) return s;
        for (uint32_t offset = 0; offset < n * block; offset += 32) {
          const uint8_t* p = a.buf + half + offset;
          const uint32_t sector = base + at + offset / block;
          const bool dots = folder.first != a.fs.dirbase && !i && !at && offset < 64;
          if (dots && (memcmp(p, offset ? "..         " : ".          ", 11) || !(p[11] & 16))) {
            ++r.broken;
            if (r.first_issue == UINT32_MAX) r.first_issue = sector;
          }
          if (!p[0]) { name.discard(r); return OS_OK; }  // продолжение уже отмечено в claim
          if (p[0] == 0xE5) { name.discard(r); continue; }
          if (p[11] == 0x0F) { name.piece(p, r); continue; }
          const uint32_t first = ((word(p + 20) & 0xFFF) << 16) | word(p + 26), bytes = dword(p + 28);
          if ((p[11] & 0xC0) || ((p[11] & 8) && ((p[11] & 16) || folder.first != a.fs.dirbase || first || bytes))) {
            ++r.broken;
            if (r.first_issue == UINT32_MAX) r.first_issue = sector;
          }
          if (p[11] & 8) { name.discard(r); continue; }
          name.finish(p, r);
          if (p[0] == ' ' || (p[11] & 0xC0)) ++r.names;
          if (r.names && r.first_issue == UINT32_MAX) r.first_issue = sector;
          if (p[0] == '.') {
            const bool self = !memcmp(p, ".          ", 11), parent = !memcmp(p, "..         ", 11);
            if (!dots || bytes || (!self && !parent) || first != (self ? folder.first : folder.parent)) {
              ++r.broken;
              if (r.first_issue == UINT32_MAX) r.first_issue = base + at + offset / block;
            }
          } else if (p[11] & 16) {
            if (bytes) ++r.sizes;
            if (!push(first, folder.first == a.fs.dirbase ? 0 : folder.first)) return OS_E_NO_MEMORY;
          } else {
            ++r.files;
            r.bytes_lo += bytes;
            if (r.bytes_lo < bytes) ++r.bytes_hi;
            uint32_t found = 0;
            if (first) {
              if (const int s = claim(first, found); s < 0) return s;
            }
            if (found != (static_cast<uint64_t>(bytes) + r.cluster_size - 1) / r.cluster_size) {
              ++r.sizes;
              if (r.first_issue == UINT32_MAX) r.first_issue = base + at + offset / block;
            }
          }
        }
        at += n;
      }
      if (i + 1 < length) {
        if (const int s = follow(c, c); s < 0) return s;
      }
    }
    name.discard(r);
    return OS_OK;
  }
  Audit& a;
  files_audit& r;
  const uint32_t fat, block, per;
  uint8_t* map = nullptr;
  Folder* todo = nullptr;
  uint32_t pending = 0, capacity = 0, window = 0, loaded = 0, visited = 0;
  bool incomplete = false;
 public:
  bool mirrored = true;
  uint32_t media = 0;
};
}  // namespace

int Audit::fat32() {
  if (const int s = progress(1, 0); s < 0) return s;
  if (const int s = read(0, 1, buf); s < 0) return s;
  const uint32_t per = buf[13], res = word(buf + 14), copies = buf[16], media = buf[21];
  const uint32_t total = dword(buf + 32), size = dword(buf + 36), flags = word(buf + 40);
  const uint32_t root = dword(buf + 44), info = word(buf + 48), backup = word(buf + 50);
  const uint32_t active = flags & 128 ? flags & 15 : 0;
  const uint64_t data = res + static_cast<uint64_t>(copies) * size;
  const uint32_t clusters = per && data < total ? static_cast<uint32_t>((total - data) / per) : 0;
  r.total_sectors = total;
  if ((buf[0] != 0xEB && buf[0] != 0xE9) || (media != 0xF0 && media < 0xF8) ||
      word(buf + 510) != 0xAA55 || word(buf + 11) != block || !per || per > 128 || (per & (per - 1)) ||
      !res || (copies != 1 && copies != 2) || active >= copies || word(buf + 17) || word(buf + 19) ||
      word(buf + 22) || word(buf + 42) || total > limit || !clusters || clusters >= reserved - 1 ||
      root < 2 || root - 2 >= clusters || static_cast<uint64_t>(size) * block < (clusters + 2) * 4 ||
      fs.csize != per || fs.fatbase != res || fs.fsize != size || fs.n_fats != copies ||
      fs.database != data || fs.n_fatent != clusters + 2 || fs.dirbase != root) {
    r.boot_errors = r.errors = 1;
    r.first_issue = 0;
    return OS_OK;
  }
  r.clusters = clusters;
  r.cluster_size = per * block;
  if (backup && backup != 0xFFFF) {
    if (backup >= res || backup == info) {
      ++r.boot_errors;
      r.first_issue = 0;
    } else {
      if (const int s = read(backup, 1, buf + block); s < 0) return s;
      if (memcmp(buf, buf + block, 512)) {
        ++r.boot_errors;
        r.first_issue = backup;
      }
    }
  }
  if (info && info != 0xFFFF) {
    const bool present = info < res && info != backup;
    if (present) {
      if (const int s = read(info, 1, buf); s < 0) return s;
    }
    if (!present || dword(buf) != 0x41615252 || dword(buf + 484) != 0x61417272 || dword(buf + 508) != 0xAA550000) {
      ++r.boot_errors;
      ++r.fsinfo_errors;
      if (r.first_issue == UINT32_MAX) r.first_issue = present ? info : 0;
    } else {
      r.fsinfo = dword(buf + 488);
      const uint32_t hint = dword(buf + 492);
      if (hint != UINT32_MAX && (hint < 2 || hint - 2 >= clusters)) {
        ++r.warnings;
        if (r.first_issue == UINT32_MAX) r.first_issue = info;
      }
      // FatFs изменяет основной FSInfo только в секторе 1 и использует первую FAT.
      if (info == 1 && !active) info_sector_ = info;
    }
  }
  FatTree tree(*this, res + active * size);
  tree.mirrored = !(flags & 128);
  tree.media = media;
  const int status = tree.check();
  if (status == OS_OK && r.fsinfo != UINT32_MAX && r.fsinfo != r.free) {
    ++r.fsinfo_errors;
    ++r.warnings;
    if (r.first_issue == UINT32_MAX) r.first_issue = info;
  }
  r.warnings += r.dirty + (r.bad ? 1 : 0);
  r.errors += r.boot_errors + r.mismatch + r.broken + r.sizes + r.names + r.cross_links + r.cycles + r.lost;
  return status;
}
}  // namespace files
