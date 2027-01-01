// Соединение FatFs с ОС: диск, часы, память. Всё это она зовёт сама, имена и вид функций — её.
#include "fatfs_port.hpp"
#include <stdlib.h>
#include "calendar.hpp"
#include "ff.h"
#include "diskio.h"

namespace files {
namespace {

env::Mutex lock;
Slice slices[FF_VOLUMES];

bool inside(uint32_t sector, uint32_t count, uint32_t limit) { return sector < limit && count <= limit - sector; }

}  // namespace

int slice_take(const Slice& slice) {
  env::Guard guard(lock);
  for (int i = 0; i < FF_VOLUMES; ++i) if (!slices[i].disk) { slices[i] = slice; return i; }
  return -1;
}
void slice_free(int number) { env::Guard guard(lock); slices[number] = {}; }
Slice& slice_at(int number) { return slices[number]; }

}  // namespace files

using namespace files;

extern "C" DSTATUS disk_status(BYTE number) {
  const Slice& s = slices[number];
  return !s.disk || s.disk->lost() ? STA_NOINIT : s.writable ? 0 : STA_PROTECT;
}
extern "C" DSTATUS disk_initialize(BYTE number) { return disk_status(number); }

extern "C" DRESULT disk_read(BYTE number, BYTE* to, LBA_t sector, UINT count) {
  const Slice& s = slices[number];
  if (!inside(sector, count, s.readable)) return RES_PARERR;
  if (to == s.window) return s.cache->read(s.start + sector, s.start + s.readable, to) == OS_OK ? RES_OK : RES_ERROR;
  return s.disk->read(s.start + sector, 0, to, count * s.block_size) == OS_OK ? RES_OK : RES_ERROR;
}
extern "C" DRESULT disk_write(BYTE number, const BYTE* from, LBA_t sector, UINT count) {
  Slice& s = slices[number];
  if (!s.writable) return RES_WRPRT;
  if (!count || !inside(sector, count, s.writable)) return RES_PARERR;
  const bool ok = s.disk->write(s.start + sector, 0, from, count * s.block_size) == OS_OK;
  s.cache->written(s.start + sector, count, ok ? from : nullptr);
  if (ok && s.progress) {
    s.written += count;
    const uint32_t done = s.total ? static_cast<uint32_t>(uint64_t(s.written) * 1000 / s.total) : 0;
    s.progress(s.context, done);
  }
  return ok ? RES_OK : RES_ERROR;
}
extern "C" DRESULT disk_ioctl(BYTE number, BYTE command, void* data) {
  Slice& s = slices[number];
  switch (command) {
    case CTRL_SYNC: return !s.writable || s.disk->sync() == OS_OK ? RES_OK : RES_ERROR;
    case GET_SECTOR_COUNT: *static_cast<LBA_t*>(data) = s.writable; return RES_OK;
    case FF_GET_SLICE_START: *static_cast<LBA_t*>(data) = s.start; return RES_OK;
    case FF_FORMAT_LEFT: s.total = s.written + *static_cast<const DWORD*>(data); return RES_OK;
    case GET_SECTOR_SIZE: *static_cast<WORD*>(data) = static_cast<WORD>(s.block_size); return RES_OK;
    case GET_BLOCK_SIZE: *static_cast<DWORD*>(data) = 1; return RES_OK;
  }
  return RES_PARERR;
}

extern "C" DWORD get_fattime() { return calendar_now(); }
extern "C" void* ff_memalloc(UINT size) { return malloc(size); }
extern "C" void ff_memfree(void* memory) { free(memory); }
