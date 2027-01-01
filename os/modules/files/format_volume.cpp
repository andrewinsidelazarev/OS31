#include "format_volume.hpp"
#include "fatfs_port.hpp"
#include "ff.h"
#include "files.h"

namespace files {
namespace {

// f_mkfs сначала оценивает размер FAT по всему разделу и только затем вычитает
// служебные секторы. Считаем так же, чтобы отказать до отключения и записи.
int parameters(int number, uint32_t system, MKFS_PARM& options) {
  if (number < 0 || number >= FF_VOLUMES || (system != FILES_FAT32 && system != FILES_EXFAT)) return OS_E_BAD_VALUE;
  const Slice& s = slice_at(number);
  if (!s.disk || s.disk->lost()) return OS_E_NO_MEDIA;
  if (!s.writable) return OS_E_READ_ONLY;
  const uint32_t block = s.block_size, sectors = s.writable;
  if (block < FF_MIN_SS || block > FF_MAX_SS || (block & (block - 1)) ||
      sectors > s.readable || sectors > UINT32_MAX - s.start) return OS_E_BAD_VALUE;
  const uint32_t mib = sectors / (1048576 / block);
  options.align = 1;    // 32 резервных сектора, без дополнительного выравнивания
  if (system == FILES_EXFAT) {
    // При 4096 секторах и кластере 4 КиБ помещаются даже несжатые 128 КиБ таблицы регистра.
    if (sectors < 4096) return OS_E_BAD_VALUE;
    options.fmt = FM_SFD | FM_EXFAT;
    options.n_fat = 1;
    options.au_size = mib >= 32768 ? 131072 : mib >= 256 ? 32768 : 4096;
  } else {
    options.fmt = FM_SFD | FM_FAT32;
    options.n_fat = 2;
    uint32_t unit = mib >= 16384 ? 32768 : mib >= 8192 ? 16384 : mib >= 4096 ? 8192 : 4096;
    for (;; unit /= 2) {
      const uint32_t per = unit / block, estimate = sectors / per;
      if (estimate > 0x0FFFFFF5) return OS_E_BAD_VALUE;  // MAX_FAT32 в f_mkfs
      const uint32_t fat = ((estimate + 2) * 4 + block - 1) / block;
      const uint32_t data = 32 + fat * options.n_fat;
      if (sectors > data && (sectors - data) / per > 0xFFF5) break;  // MAX_FAT16
      if (unit == block) return OS_E_BAD_VALUE;
    }
    options.au_size = unit;
  }
  return OS_OK;
}

}  // namespace

int format_supported(int number, uint32_t system) {
  MKFS_PARM options{};
  return parameters(number, system, options);
}

int format_volume(int number, uint32_t system, void* buffer, uint32_t bytes, const char* label) {
  MKFS_PARM options{};
  if (const int s = parameters(number, system, options); s < 0) return s;
  Slice& slice = slice_at(number);
  if (!buffer || bytes < slice.block_size) return OS_E_BAD_VALUE;
  slice.written = slice.total = 0;
  options.label = label;
  const char drive[] = {static_cast<char>('0' + number), ':', 0};
  // FM_SFD строит том с сектора 0 внутри Slice. CTRL_SYNC выполняет сам f_mkfs.
  switch (f_mkfs(drive, &options, buffer, bytes > 32768 ? 32768 : bytes)) {
    case FR_OK: return OS_OK;
    case FR_WRITE_PROTECTED: return OS_E_READ_ONLY;
    case FR_NOT_READY: return OS_E_NO_MEDIA;
    case FR_MKFS_ABORTED: case FR_INVALID_PARAMETER: return OS_E_BAD_VALUE;
    case FR_NOT_ENOUGH_CORE: return OS_E_NO_MEMORY;
    default: return slice.disk->lost() ? OS_E_NO_MEDIA : OS_E_IO;
  }
}

}  // namespace files
