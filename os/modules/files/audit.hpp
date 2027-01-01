// Проверка читает раздел через BlockClient в обход кэша FatFs. Все адреса здесь — от начала тома.
#pragma once
#include "block_client.hpp"
#include "ff.h"
#include "files.h"

namespace files {
class FatDisk;

class Audit {
 public:
  Audit(FatDisk& drive, BlockClient& io, FATFS& volume, uint32_t start, uint32_t length, uint8_t* scratch, files_audit& report)
      : fs(volume), r(report), buf(scratch), limit(length), block(report.sector_size), drive_(drive), io_(io), start_(start) {}

  FATFS& fs;
  files_audit& r;
  uint8_t* const buf;  // 32 КиБ
  const uint32_t limit, block;

  int run();
  int progress(uint32_t phase, uint32_t permille);
  int read(uint32_t sector, uint32_t count, void* to);
  int exfat();

 private:
  int step();
  int scan_surface();
  int fat32();
  int repair();
  int write_verified(uint32_t sector, const void* from);
  void failed(uint32_t sector);
  FatDisk& drive_;
  BlockClient& io_;
  const uint32_t start_;
  uint64_t bytes_ = 0;
  uint32_t since_ = 0;
  uint32_t info_sector_ = 0;
};
}  // namespace files
