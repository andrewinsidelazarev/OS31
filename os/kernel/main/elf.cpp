#include "elf.hpp"
#include <cstring>
#include "esp_heap_caps.h"
#include "esp_log.h"

namespace os {

static const char* const tag = "elf";

struct FileHeader {
  uint8_t ident[16];
  uint16_t type, machine;
  uint32_t version, entry, program_offset, section_offset, flags;
  uint16_t header_size, program_size, program_count, section_size, section_count, names_index;
};
struct Segment { uint32_t type, offset, address, physical, file_size, memory_size, flags, align; };
struct Section { uint32_t name, type, flags, address, offset, size, link, info, align, entry_size; };
struct Symbol { uint32_t name, value, size; uint8_t info, other; uint16_t section; };
struct Relocation { uint32_t offset, info; int32_t addend; };

enum { TypeProgram = 2, TypeShared = 3, MachineRiscV = 243, SegmentLoad = 1, SegmentDynamic = 2 };
enum { CanExecute = 1, CanWrite = 2, CanRead = 4 };

static bool read(const Memory& file, uint32_t offset, void* to, uint32_t bytes) {
  if (offset > file.size || bytes > file.size - offset) return false;
  return copy(kernel_memory(to, bytes), 0, file, offset, bytes) == Copied;
}

static bool read_header(const Memory& file, FileHeader& header) {
  static const uint8_t ident[7] = {0x7F, 'E', 'L', 'F', 1, 1, 1};  // 32 бита, младший байт первым
  return read(file, 0, &header, sizeof header) && !memcmp(header.ident, ident, sizeof ident) && header.machine == MachineRiscV &&
         header.program_size == sizeof(Segment) && header.program_count <= 16;
}

// Разделов у наших файлов десятка два. Файл с диска мог составить кто угодно, а тысячи выдуманных разделов заняли бы ядро надолго.
constexpr int section_limit = 256;

bool elf_section(const Memory& file, const char* name, uint32_t* offset, uint32_t* size) {
  FileHeader header;
  Section names, section;
  if (!read_header(file, header) || header.section_size != sizeof(Section) || header.section_count > section_limit || header.names_index >= header.section_count) return false;
  if (!read(file, header.section_offset + header.names_index * sizeof(Section), &names, sizeof names)) return false;
  const uint32_t length = strlen(name) + 1;
  for (int i = 0; i < header.section_count; ++i) {
    char text[32];
    if (!read(file, header.section_offset + i * sizeof(Section), &section, sizeof section)) return false;
    if (section.name > names.size || length > names.size - section.name || length > sizeof text) continue;
    if (!read(file, names.offset + section.name, text, length) || memcmp(text, name, length)) continue;
    if (section.offset > file.size || section.size > file.size - section.offset) return false;
    *offset = section.offset;
    *size = section.size;
    return true;
  }
  return false;
}

// Команды amoadd, amoswap и другие amo… и команда sc с пометкой rl на этом чипе программам нельзя. Если
// посреди такой команды придёт прерывание, а то же слово меняет второе ядро процессора, его изменение
// пропадает: на плате при частых прерываниях с миллиона сложений терялось до 830. Ошибка редкая и незаметная,
// поэтому модуль с такими командами не запускается. Чем их заменить — в sdk/atomic.c.
//
// Пара lr/sc годится, если она и команды сразу за ней — в одной странице. Начинается она у самого конца страницы — и чужое
// изменение так же пропадает: на плате терялось, когда от lr до конца страницы было от 4 до 22 байтов. Запас — до 32.
// Смотрим те части файла, которые ядро сделает исполняемыми. Списку разделов верить нельзя: его в файле может не быть вовсе.
// OS_OK, OS_E_BAD_VALUE — нашлась такая команда, OS_E_BAD_MODULE — файл испорчен.
constexpr uint32_t pair_room = 32;
static int check_code(const Memory& file, const FileHeader& header) {
  uint32_t unseen = file.size;  // части настоящего файла не перекрываются, вместе они не больше него; иначе проверка могла бы длиться часами
  for (int i = 0; i < header.program_count; ++i) {
    Segment part;
    if (!read(file, header.program_offset + i * sizeof(Segment), &part, sizeof part)) return OS_E_BAD_MODULE;
    if (part.type != SegmentLoad || !(part.flags & CanExecute)) continue;
    if (part.file_size > unseen) return OS_E_BAD_MODULE;
    unseen -= part.file_size;
    uint16_t half[128];
    for (uint32_t at = 0; at + 4 <= part.file_size; ) {
      const uint32_t left = part.file_size - at, bytes = left < sizeof half ? left & ~1u : sizeof half;
      if (!read(file, part.offset + at, half, bytes)) return OS_E_BAD_MODULE;
      const uint32_t count = bytes / 2;
      uint32_t n = 0;
      while (n + 1 < count) {
        if ((half[n] & 3) != 3) { ++n; continue; }  // короткая команда
        if ((half[n] & 0x7F) == 0x2F) {             // атомарная: 2 — lr, 3 — sc, остальные — amo
          const uint32_t kind = half[n + 1] >> 11;
          const bool release = half[n + 1] & 1 << 9;  // пометка rl
          if (kind != 2 && !(kind == 3 && !release)) return OS_E_BAD_VALUE;
          const uint32_t place = part.address + at + n * 2 & page_mask;
          if (kind == 2 && page_size - place < pair_room) return OS_E_BAD_VALUE;
        }
        n += 2;
      }
      at += n * 2;
    }
  }
  return OS_OK;
}

int elf_load_program(const Memory& file, AddressSpace& space, uint32_t* entry) {
  FileHeader header;
  if (!read_header(file, header) || header.type != TypeProgram) return OS_E_BAD_MODULE;
  const int code = check_code(file, header);
  if (code == OS_E_BAD_VALUE) ESP_LOGE(tag, "module contains amo, sc.rl or lr.w at the end of a page: they lose data on this chip, use sdk/atomic.c");
  if (code != OS_OK) return OS_E_BAD_MODULE;
  bool has_entry = false;
  for (int i = 0; i < header.program_count; ++i) {
    Segment s;
    if (!read(file, header.program_offset + i * sizeof(Segment), &s, sizeof s)) return OS_E_BAD_MODULE;
    if (s.type != SegmentLoad || !s.memory_size) continue;
    // Файл мог испортиться, поэтому проверяется каждое число. Записывать и исполнять одну и ту же память
    // нельзя: тогда испорченные данные не станут командами.
    if (s.address < image_begin || s.address >= image_end || s.memory_size > image_end - s.address || s.file_size > s.memory_size ||
        s.offset > file.size || s.file_size > file.size - s.offset || (s.flags & (CanWrite | CanExecute)) == (CanWrite | CanExecute) ||
        s.address & page_mask) return OS_E_BAD_MODULE;
    const int mapped = space.map(s.address, s.memory_size, Read | Write);  // право записи — на время загрузки
    if (mapped != OS_OK) return mapped == OS_E_EXISTS ? OS_E_BAD_MODULE : mapped;
    if (copy({&space, s.address, s.file_size}, 0, file, s.offset, s.file_size) != Copied) return OS_E_BAD_ADDRESS;
    if (s.flags & CanExecute) {
      for (uint32_t at = s.address; at < s.address + s.file_size; at += page_size) make_executable(space.locate(at, Read), page_size);
      if (header.entry >= s.address && header.entry - s.address < s.file_size) has_entry = true;
    }
    if (!(s.flags & CanWrite)) space.protect(s.address, s.memory_size, s.flags & CanExecute ? Read | Execute : Read);
  }
  *entry = header.entry;
  return has_entry ? OS_OK : OS_E_BAD_MODULE;
}

// ---- Драйвер ----

// Функции ядра, доступные драйверам: имена по алфавиту (файл собирает exports.py из exports.txt).
struct Export { const char* name; uint32_t address; };
extern "C" const Export kernel_exports[];
extern "C" const uint32_t kernel_export_count;

static uint32_t find_export(const char* name) {
  uint32_t low = 0, high = kernel_export_count;
  while (low < high) {
    const uint32_t middle = (low + high) / 2;
    const int order = strcmp(name, kernel_exports[middle].name);
    if (!order) return kernel_exports[middle].address;
    if (order < 0) high = middle; else low = middle + 1;
  }
  return 0;
}

enum { DynEnd = 0, DynPltSize = 2, DynStrings = 5, DynSymbols = 6, DynRela = 7, DynRelaSize = 8, DynPltRela = 23, DynInit = 25, DynInitSize = 27 };
enum { RelocAbsolute = 1, RelocRelative = 3, RelocJump = 5 };  // R_RISCV_32, _RELATIVE, _JUMP_SLOT

int elf_load_driver(const Memory& file, bool internal, const char* name, uint32_t* entry) {
  FileHeader header;
  if (!read_header(file, header) || header.type != TypeShared) return OS_E_BAD_MODULE;
  Segment segments[16];
  uint32_t size = 0, dynamic_offset = 0;
  if (!read(file, header.program_offset, segments, header.program_count * sizeof(Segment))) return OS_E_BAD_MODULE;
  for (int i = 0; i < header.program_count; ++i) {
    const Segment& s = segments[i];
    if (s.type == SegmentDynamic) dynamic_offset = s.address;
    if (s.type != SegmentLoad) continue;
    if (s.memory_size > 0x400000 || s.address > 0x400000 || s.file_size > s.memory_size) return OS_E_BAD_MODULE;
    if (s.address + s.memory_size > size) size = s.address + s.memory_size;
  }
  if (!size || !dynamic_offset || header.entry >= size) return OS_E_BAD_MODULE;
  // Память драйвера не возвращается: он работает до выключения. Берём её целыми строками кэша — почему, сказано у make_executable().
  const uint32_t room = size + code_line - 1 & ~(code_line - 1);
  uint8_t* const base = static_cast<uint8_t*>(heap_caps_aligned_calloc(code_line, 1, room, internal ? MALLOC_CAP_INTERNAL : MALLOC_CAP_SPIRAM));
  if (!base) return OS_E_NO_MEMORY;
  const uint32_t shift = reinterpret_cast<uint32_t>(base);
  int result = OS_OK;
  for (int i = 0; i < header.program_count && result == OS_OK; ++i) {
    const Segment& s = segments[i];
    if (s.type == SegmentLoad && !read(file, s.offset, base + s.address, s.file_size)) result = OS_E_BAD_MODULE;
  }
  uint32_t values[32] = {};
  for (uint32_t at = dynamic_offset; result == OS_OK && at + 8 <= size; at += 8) {
    const uint32_t* const pair = reinterpret_cast<const uint32_t*>(base + at);
    if (pair[0] == DynEnd) break;
    if (pair[0] < 32) values[pair[0]] = pair[1];
  }
  const Symbol* const symbols = reinterpret_cast<const Symbol*>(base + values[DynSymbols]);
  const char* const strings = reinterpret_cast<const char*>(base + values[DynStrings]);
  const uint32_t tables[2][2] = {{values[DynRela], values[DynRelaSize]}, {values[DynPltRela], values[DynPltSize]}};
  for (const auto& table : tables) {
    if (table[0] > size || table[1] > size - table[0]) result = OS_E_BAD_MODULE;
    const Relocation* const list = reinterpret_cast<const Relocation*>(base + table[0]);
    for (uint32_t i = 0; result == OS_OK && i < table[1] / sizeof(Relocation); ++i) {
      const Relocation& r = list[i];
      const uint32_t type = r.info & 0xFF;
      if (r.offset > size - 4) { result = OS_E_BAD_MODULE; break; }
      uint32_t value = shift;
      if (type == RelocAbsolute || type == RelocJump) {
        const Symbol& symbol = symbols[r.info >> 8];
        value = symbol.section ? shift + symbol.value : find_export(strings + symbol.name);
        if (!value) {
          ESP_LOGE(tag, "[%s] kernel does not export %s to drivers", name, strings + symbol.name);
          result = OS_E_ABSENT;
        }
      } else if (type != RelocRelative) {
        ESP_LOGE(tag, "[%s] unknown relocation type %lu", name, type);
        result = OS_E_BAD_MODULE;
      }
      value += r.addend;
      memcpy(base + r.offset, &value, 4);
    }
  }
  if (result != OS_OK) { heap_caps_free(base); return result; }
  make_executable(base, room);
  if (values[DynInit]) {  // конструкторы глобальных объектов C++
    for (uint32_t i = 0; i < values[DynInitSize] / 4; ++i) reinterpret_cast<void (*const*)()>(base + values[DynInit])[i]();
  }
  *entry = shift + header.entry;
  return OS_OK;
}

}  // namespace os
