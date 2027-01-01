// Быстрое форматирование только уже открытого тома. Границы берём из таблицы разделов,
// не из параметров клиента. Пока человек подтверждает, диск доступен остальным.
#include "fat.hpp"
#include "format_volume.hpp"
#include "partitions.hpp"
#include <string.h>

namespace files {
namespace {

uint32_t word32(const uint8_t* b) {
  return b[0] | b[1] << 8 | b[2] << 16 | static_cast<uint32_t>(b[3]) << 24;
}

bool label_from(const os_request& q, char* label) {
  bool end = false;
  for (int i = 0; i < 12; ++i) {
    const uint8_t c = static_cast<uint8_t>(q.arg[1 + i / 4] >> (8 * (i % 4)));
    if (!c) {
      if (i && label[i - 1] == ' ') return false;
      end = true;
    } else if (end || !((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') ||
                        (i && c == ' ') || c == '_' || c == '-')) return false;
    label[i] = static_cast<char>(c >= 'a' && c <= 'z' ? c - 32 : c);
  }
  return end;
}

}  // namespace

int FatDisk::format_layout(const Volume& v, FormatPlan& p) {
  const uint32_t block = media_.block_size;
  if (!media_.blocks || v.start >= media_.blocks || !v.count || v.count > media_.blocks - v.start) return OS_E_BAD_VALUE;
  p.start = v.start;
  p.count = v.count;
  uint8_t* const b = buffer();
  if (const int s = disk_.read(v.start, 0, b, block); s < 0) return s;
  if (!is_volume_start(b) || b[510] != 0x55 || b[511] != 0xaa) return OS_E_CHANGED;
  const bool exfat = !memcmp(b + 3, "EXFAT   ", 8);
  if (exfat != (v.fs.fs_type == FS_EXFAT)) return OS_E_CHANGED;
  const uint32_t sectors = word32(b + (exfat ? 72 : 32));
  if (sectors != v.count || (exfat && word32(b + 76))) return OS_E_BAD_VALUE;
  memcpy(p.boot, b, sizeof p.boot);
  // Без таблицы допустим только том на весь носитель. Не захватывать неучтённый хвост.
  if (!v.start) {
    if (volume_count_ != 1) return OS_E_BAD_VALUE;
    for (uint32_t i = 446; i < 510; i += 16) {
      if (!(b[i] & 0x7f) && b[i + 4] && word32(b + i + 8) && word32(b + i + 12)) return OS_E_BAD_VALUE;
    }
    return OS_OK;
  }

  if (const int s = disk_.read(0, 0, b, block); s < 0) return s;
  if (b[510] != 0x55 || b[511] != 0xaa || is_volume_start(b)) return OS_E_CHANGED;
  memcpy(p.mbr, b + 440, sizeof p.mbr);
  // При чтении Finder может обрезать раздел до конца диска, пропустить незнакомый
  // или повреждённый том. Для записи проверяем и эти записи, включая все пересечения.
  for (uint32_t i = 446; i < 510; i += 16) {
    const uint32_t type = b[i + 4], start = word32(b + i + 8), count = word32(b + i + 12);
    if ((b[i] & 0x7f) || type == 0xee || type == 5 || type == 0x0f || type == 0x85) return OS_E_NO_OPERATION;
    if (!type && !start && !count) continue;
    if (!type || !start || !count || start >= media_.blocks || count > media_.blocks - start) return OS_E_BAD_VALUE;
    if (start == v.start && count == v.count && !p.type_offset) {
      if (type != 0x07 && type != 0x0b && type != 0x0c) return OS_E_NO_OPERATION;
      p.type_offset = i + 4;
    } else if (start < v.start + v.count && v.start < start + count) return OS_E_BAD_VALUE;
  }
  return p.type_offset ? OS_OK : OS_E_NO_OPERATION;
}

int FatDisk::prepare_format(const Job& job, uint32_t* ret) {
  const os_request& q = job.request;
  const bool start = q.code == FILES_FORMAT_START;
  if (start) {
    if (!plan_.ticket || q.arg[0] != plan_.ticket || q.client != plan_.owner || job.part != plan_.part) return OS_E_BAD_HANDLE;
    plan_.ticket = 0;  // одна попытка, в том числе при отказе
    if (env::millis() - plan_.since >= 120000 || disk_.writes() != plan_.writes) return OS_E_CHANGED;
  }
  if (files()) return OS_E_BUSY;
  const uint32_t media = media_.media;
  const bool ready = state_ == FILES_VOLUME_READY && !disk_.lost();
  look(true);
  int status;
  Volume* const v = volume(job.part, status);
  if (!v) return status;
  if (!ready || media != media_.media) return OS_E_CHANGED;
  if (v->fs.fs_type != FS_FAT32 && v->fs.fs_type != FS_EXFAT) return OS_E_NO_OPERATION;
  if (shown_[job.part].flags & FILES_VOLUME_READ_ONLY) return OS_E_READ_ONLY;
  for (uint32_t i = 0; i < volume_count_; ++i) {
    if (volumes_[i]->fs.wflag) return OS_E_BUSY;
    if (shown_[i].flags & FILES_VOLUME_READ_ONLY) return OS_E_READ_ONLY;
  }
  FormatPlan current = {};
  current.system = start ? plan_.system : q.arg[0];
  if (!start && !label_from(q, current.label)) return OS_E_BAD_VALUE;
  if ((status = format_supported(v->number, current.system)) < 0) return status;
  if ((status = format_layout(*v, current)) < 0) return status;
  if (start) {
    if (current.start != plan_.start || current.count != plan_.count || current.type_offset != plan_.type_offset ||
        memcmp(current.boot, plan_.boot, sizeof current.boot) || memcmp(current.mbr, plan_.mbr, sizeof current.mbr)) return OS_E_CHANGED;
  } else {
    current.ticket = ret[0] = job.ticket;
    current.owner = q.client;
    current.part = job.part;
    current.since = env::millis();
    current.writes = disk_.writes();
    plan_ = current;
  }
  return OS_OK;
}

// Для MBR при смене ФС изменить только тип выбранного первичного раздела.
// Запись цельным сектором с повторной проверкой таблицы до и всего сектора после.
int FatDisk::update_type() {
  const uint32_t at = plan_.type_offset, block = media_.block_size;
  if (!at) return OS_OK;
  uint8_t* const mbr = buffer();
  int status = disk_.read(0, 0, mbr, block);
  if (status < 0) return status;
  if (memcmp(mbr + 440, plan_.mbr, sizeof plan_.mbr)) return OS_E_CHANGED;
  if (plan_.system == FILES_EXFAT ? mbr[at] == 7 : mbr[at] == 11 || mbr[at] == 12) return OS_OK;
  mbr[at] = plan_.system == FILES_EXFAT ? 7 : 12;
  if ((status = disk_.write(0, 0, mbr, block)) < 0 || (status = disk_.sync()) < 0 ||
      (status = disk_.read(0, 0, mbr + block, block)) < 0) return status;
  return memcmp(mbr, mbr + block, block) ? OS_E_IO : OS_OK;
}

void FatDisk::formatting(void* context, uint32_t permille) {
  auto& disk = *static_cast<FatDisk*>(context);
  if (permille <= 1000) disk.report_.permille = permille * 450 / 1000;
  disk.report_.elapsed_ms = env::millis() - disk.plan_.since;
  audit_stopped(disk.audit_activity_, disk.report_.permille);
  if (disk.waiting()) disk.audit_events(disk.audit_owner_, disk.report_);
}

int FatDisk::run_format(Volume& v) {
  plan_.since = env::millis();
  report_.phase = 8;
  const uint32_t media = media_.media;
  const char drive[] = {static_cast<char>('0' + v.number), ':', 0};
  int status = status_of(f_mount(nullptr, drive, 0));
  if (status < 0) return status;
  Slice& slice = slice_at(v.number);
  slice.progress = formatting;
  slice.context = this;
  status = format_volume(v.number, plan_.system, buffer(), chunk, plan_.label);
  slice.progress = nullptr;
  slice.context = nullptr;
  cache_.clear();
  report_.permille = 450;
  if (status == OS_OK) status = disk_.sync();
  if (status == OS_OK && plan_.system == FILES_FAT32) {
    const uint32_t size = media_.block_size;
    status = disk_.read(v.start + 1, 0, buffer(), size);
    if (status == OS_OK) status = disk_.read(v.start + 7, 0, buffer() + size, size);
    if (status == OS_OK && memcmp(buffer(), buffer() + size, size)) status = OS_E_IO;
  }
  if (status == OS_OK) status = update_type();
  // Даже при ошибке старую FAT, список папок и размер тома больше использовать нельзя.
  unmount_all(OS_E_CHANGED);
  state_ = FILES_VOLUME_UNKNOWN;
  look(true);
  if (status < 0) return status;
  if (media != media_.media || disk_.lost()) return OS_E_CHANGED;
  if (audit_part_ >= volume_count_) return OS_E_IO;
  const auto& view = shown_[audit_part_];
  const auto& fresh = *volumes_[audit_part_];
  if (fresh.start != plan_.start || fresh.count != plan_.count || view.system != plan_.system ||
      (view.flags & FILES_VOLUME_READ_ONLY) || strcmp(view.label, plan_.label)) return OS_E_IO;
  report_.permille = 500;
  return OS_OK;
}

}  // namespace files
