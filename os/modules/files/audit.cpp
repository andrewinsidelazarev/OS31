#include "fat.hpp"
#include "audit.hpp"
#include <stddef.h>
#include <stdlib.h>
#include <string.h>

namespace files {
namespace {
uint32_t u16(const uint8_t* p) { return p[0] | p[1] << 8; }
uint32_t u32(const uint8_t* p) { return u16(p) | u16(p + 2) << 16; }
bool info_ok(const uint8_t* b) {
  return u32(b) == 0x41615252 && u32(b + 484) == 0x61417272 && u32(b + 508) == 0xaa550000;
}
}  // namespace

int FatDisk::audit(const Job& job, uint32_t* ret) {
  const auto& q = job.request;
  if (q.code == FILES_SMART) {
    if (q.out_size < sizeof(block_smart)) return OS_E_TOO_BIG;
    look(true);
    int status;
    if (!volume(job.part, status)) return status;
    block_smart smart = {};
    if ((status = disk_.smart(smart)) < 0) return status;
    const int sent = os_store(q.token, 0, &smart, sizeof smart);
    return sent < 0 ? sent : static_cast<int>(OS_OK);
  }
  const bool format = q.code == FILES_FORMAT_START;
  if (format || q.code == FILES_FORMAT_PREPARE) {
    const int status = prepare_format(job, ret);
    if (!format || status < 0) return status;
  } else if (q.code != FILES_AUDIT_START) {
    if (!audit_token_ || q.client != audit_owner_ || q.arg[0] != audit_token_ || job.part != audit_part_) return OS_E_BAD_HANDLE;
    if (q.code == FILES_AUDIT_CANCEL) {
      if (report_.flags & FILES_AUDIT_FORMAT) return OS_E_DENIED;
      cancel_audit_ = true;
      return OS_OK;
    }
    // У клиента files 2.5 отчёт заканчивался перед полем scanned.
    constexpr uint32_t legacy = offsetof(files_audit, scanned);
    if (q.out_size < legacy) return OS_E_TOO_BIG;
    const int sent = os_store(q.token, 0, &report_, q.out_size < sizeof report_ ? legacy : sizeof report_);
    return sent < 0 ? sent : static_cast<int>(OS_OK);
  } else {
    const uint32_t previous_media = media_.media;
    const bool ready = state_ == FILES_VOLUME_READY;
    look(true);
    int status;
    Volume* const v = volume(job.part, status);
    if (!v) return status;
    const auto& view = shown_[job.part];
    if (q.arg[0] & FILES_AUDIT_SURFACE) {
      if (!media_.blocks) return OS_E_NO_OPERATION;
    } else if (view.system != FILES_FAT32 && view.system != FILES_EXFAT) return OS_E_NO_OPERATION;
    if ((q.arg[0] & FILES_AUDIT_REPAIR) && (view.flags & FILES_VOLUME_READ_ONLY)) return OS_E_READ_ONLY;
    if ((q.arg[0] & FILES_AUDIT_REPAIR) && (!ready || media_.media != previous_media)) return OS_E_CHANGED;
    if (v->fs.wflag) return OS_E_BUSY;
  }
  forget_cursor();
  cache_.clear();
  audit_part_ = job.part;
  audit_owner_ = q.client;
  cancel_audit_ = false;
  report_ = {};
  report_.system = format ? plan_.system : shown_[job.part].system;
  report_.flags = format ? static_cast<uint32_t>(FILES_AUDIT_FORMAT) : q.arg[0];
  report_.sector_size = media_.block_size;
  report_.fsinfo = report_.first_bad = report_.first_issue = report_.last_bad = UINT32_MAX;
  if (!++audit_token_) ++audit_token_;
  ret[0] = audit_token_;
  return OS_OK;
}

void FatDisk::run_audit() {
  const bool format = report_.flags & FILES_AUDIT_FORMAT;
  if (format) report_.status = run_format(*volumes_[audit_part_]);
  if (report_.status == OS_OK) {
    Volume& v = *volumes_[audit_part_];
    const bool surface = report_.flags & FILES_AUDIT_SURFACE;
    Audit check(*this, disk_, v.fs, surface ? 0 : v.start, surface ? media_.blocks : v.count, buffer(), report_);
    report_.status = check.run();
    if (format && report_.status == OS_OK &&
        (!report_.complete || report_.errors || report_.warnings || report_.files || report_.dirs != 1 ||
         report_.total_sectors != plan_.count || (report_.system == FILES_FAT32 && report_.fsinfo != report_.free))) report_.status = OS_E_IO;
    if (format && report_.status == OS_OK) {
      // Таблицы только что проверены целиком. Для первого файла не нужно заново пересчитывать свободное место.
      v.fs.free_clst = report_.free;
      v.fs.fsi_flag &= 0x80;
    }
  }
  if (format) report_.elapsed_ms = env::millis() - plan_.since;
  if (report_.status == OS_OK) {
    report_.phase = 7;
    report_.permille = 1000;
  }
  report_.done = 1;
}

int Audit::step() {
  r.elapsed_ms = env::millis() - since_;
  r.read_kb = bytes_ / 1024 > UINT32_MAX ? UINT32_MAX : static_cast<uint32_t>(bytes_ / 1024);
  if (audit_stopped(drive_.audit_activity_, r.permille)) return OS_E_STOPPED;
  if (drive_.waiting() && !drive_.audit_events(drive_.audit_owner_, r) && !(r.flags & FILES_AUDIT_FORMAT)) return OS_E_STOPPED;
  return drive_.cancel_audit_ ? OS_E_STOPPED : OS_OK;
}

int Audit::progress(uint32_t phase, uint32_t permille) {
  r.phase = phase;
  const uint32_t scale = (r.flags & FILES_AUDIT_FULL) ? 100 : 990;
  const uint32_t at = (r.flags & FILES_AUDIT_FORMAT) ? 500 + permille * 490 / 1000 : permille * scale / 1000;
  if (at > r.permille) r.permille = at;
  return step();
}

int Audit::read(uint32_t sector, uint32_t count, void* to) {
  if (!count || count > chunk / block || sector >= limit || count > limit - sector) return OS_E_BAD_VALUE;
  if (const int stopped = step(); stopped < 0) return stopped;
  const int status = r.phase == 5 ? io_.read_direct(start_ + sector, to, count * block) : io_.read(start_ + sector, 0, to, count * block);
  if (status == OS_OK) bytes_ += count * block;
  else if (status == OS_E_IO && r.phase < 5 && r.first_issue == UINT32_MAX) {
    // Уточнить место сбоя чтения метаданных. В полном режиме дефекты посчитает scan_surface.
    for (uint32_t i = 0; i < count; ++i) {
      if (const int stopped = step(); stopped < 0) return stopped;
      const int one = count == 1 ? status : io_.read(start_ + sector + i, 0, to, block);
      if (one == OS_E_IO) {
        r.first_issue = sector + i;
        if (!(r.flags & FILES_AUDIT_FULL) || !r.total_sectors) failed(sector + i);
        break;
      }
      if (one < 0) return one;
    }
  }
  return status;
}

void Audit::failed(uint32_t sector) {
  if (!r.unreadable++) r.first_bad = sector;
  r.last_bad = sector;
  ++r.errors;
}

// Участок, который не читается целиком, перепроверяем по секторам. Исчезновение
// устройства отличается от дефекта одного сектора — обход надо сразу прекратить.
int Audit::scan_surface() {
  r.phase = 5;
  const uint32_t base = (r.flags & FILES_AUDIT_SURFACE) ? 0 : 100;
  constexpr uint32_t samples = 512;
  const uint32_t span = chunk / block;
  const bool sample = r.flags & FILES_AUDIT_SAMPLE;
  const uint32_t planned = sample && r.total_sectors > samples * span ? samples * span : r.total_sectors;
  for (uint32_t done = 0; done < planned;) {
    const uint32_t began = env::millis();
    // У больших дисков распределяем начала участков от LBA 0 до последнего полного участка.
    // Шаг не меньше span. Умножаем до деления, чтобы округление не сдвигало конец выборки.
    const uint32_t sector = planned == r.total_sectors ? done :
        static_cast<uint64_t>(done / span) * (r.total_sectors - span) / (samples - 1);
    const uint32_t left = planned - done;
    const uint32_t n = left < span ? left : span;
    int status = read(sector, n, buf);
    if (status == OS_E_IO) {
      ++r.retries;
      const uint32_t before = r.unreadable;
      for (uint32_t i = 0; i < n; ++i) {
        status = read(sector + i, 1, buf);
        if (status == OS_E_IO) failed(sector + i);
        else if (status < 0) return status;
        r.scanned = done + i + 1;
      }
      if (before == r.unreadable && (r.flags & FILES_AUDIT_SURFACE)) ++r.warnings;
    } else if (status < 0) return status;
    done += n;
    r.scanned = done;
    const uint32_t took = env::millis() - began;
    if (took > r.max_ms) r.max_ms = took;
    r.permille = base + static_cast<uint64_t>(done) * (sample ? 1000 : 990 - base) / planned;
  }
  return OS_OK;
}

int Audit::write_verified(uint32_t sector, const void* from) {
  if (!(r.flags & FILES_AUDIT_REPAIR) || sector >= limit) return OS_E_DENIED;
  if (const int status = step(); status < 0) return status;
  // После начала записи даже при отмене дождаться синхронизации и вычитать сектор.
  int status = io_.write(start_ + sector, 0, from, block);
  fs.winsect = static_cast<LBA_t>(-1);
  if (status == OS_OK) status = io_.sync();
  if (status == OS_OK) status = io_.read(start_ + sector, 0, buf + block, block);
  if (status < 0) return status;
  if (memcmp(from, buf + block, block)) return OS_E_IO;
  ++r.fixed;
  return OS_OK;
}

// Исправляем только производный счётчик. Для восстановления цепочек, выбора между
// разными FAT или замены загрузочного сектора одних чисел в отчёте недостаточно.
int Audit::repair() {
  if (!r.complete || r.errors || r.dirty || r.bad || r.warnings > r.fsinfo_errors ||
      !r.clusters || r.free > r.clusters) return OS_OK;
  r.phase = 6;
  if (r.system == FILES_EXFAT) {
    const uint32_t used = static_cast<uint64_t>(r.clusters - r.free) * 100 / r.clusters;
    if (r.fsinfo == used || r.fsinfo > 255) return OS_OK;
    int status = read(0, 1, buf);
    if (status < 0) return status;
    if (memcmp(buf + 3, "EXFAT   ", 8) || buf[112] != r.fsinfo || u32(buf + 92) != r.clusters || (u16(buf + 106) & 0x0e)) return OS_E_CHANGED;
    buf[112] = static_cast<uint8_t>(used);  // это поле не участвует в контрольной сумме области загрузки
    return write_verified(0, buf);
  }
  if (!info_sector_ || r.fsinfo == r.free) return OS_OK;
  int status = read(info_sector_, 1, buf);
  if (status < 0) return status;
  if (!info_ok(buf) || u32(buf + 488) != r.fsinfo) return OS_E_CHANGED;
  for (int i = 0; i < 4; ++i) buf[488 + i] = static_cast<uint8_t>(r.free >> (8 * i));
  status = write_verified(info_sector_, buf);
  if (status == OS_OK) {
    fs.free_clst = r.free;
    fs.count_next = fs.count_free = fs.fsi_pending = 0;
    fs.fsi_flag &= 0x80;
  }
  return status;
}

int Audit::run() {
  since_ = (r.flags & FILES_AUDIT_FORMAT) ? drive_.plan_.since : env::millis();
  const bool surface = r.flags & FILES_AUDIT_SURFACE;
  if (surface) r.total_sectors = limit;
  const int metadata = surface ? scan_surface() : r.system == FILES_FAT32 ? fat32() : exfat();
  if (surface) r.complete = metadata == OS_OK;
  int status = metadata;
  if ((metadata == OS_OK || metadata == OS_E_IO) && (r.flags & FILES_AUDIT_FULL) && r.total_sectors && r.total_sectors <= limit) {
    status = scan_surface();
    if (status == OS_OK) status = metadata;
  }
  if (status == OS_OK && (r.flags & FILES_AUDIT_REPAIR)) status = repair();
  r.elapsed_ms = env::millis() - since_;
  r.read_kb = bytes_ / 1024 > UINT32_MAX ? UINT32_MAX : static_cast<uint32_t>(bytes_ / 1024);
  return status;
}

}  // namespace files
