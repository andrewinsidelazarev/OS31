// Диск ОС /sys: файловая система LittleFS во flash платы.
//
// LittleFS выбрана за то, что переживает выключение посреди записи: файл остаётся либо прежним, либо новым целиком.
//
// Этот поток не зовёт никаких служб, только драйвер flash: на /sys лежат настройки, их ждут почти все, и служба,
// которую он позвал бы, могла бы сама ждать его.
#pragma once
#include "block_client.hpp"
#include "lfs.h"
#include "store.hpp"

namespace files {

class Little : public Store {
 public:
  Little(const char* name, uint32_t id, int port) : Store(name, id, 0, 0, true), disk_(port) {}

 private:
  struct LittleFile : File {
    lfs_file_t file;
    char* path;
  };

  void begin() override;
  void end() override;
  int open(const Job& job, File*& file) override;
  int close(File* file) override;
  int get(File& file, uint64_t at, void* to, uint32_t size) override;
  int put(File& file, uint64_t at, const void* from, uint32_t size) override;
  int cut(File& file, uint64_t size) override;
  int save(File& file) override;
  uint64_t largest() override { return LFS_FILE_MAX; }
  int where(const Job& job, File& file, uint32_t ret[4]) override;
  int with_path(const Job& job, uint32_t ret[4], bool& more) override;

  bool mount();
  int list(const Job& job, uint32_t ret[4]);
  bool busy(const char* path) const;
  int rename(const char* from, const char* to);

  BlockClient disk_;
  lfs_config config_ = {};
  lfs_t fs_ = {};
  bool mounted_ = false;
};

}  // namespace files
