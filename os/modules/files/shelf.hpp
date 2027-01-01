// Полка — том из одних папок и ссылок. Что на ней стоит, знает модуль, который её завёл: договор — в abi/shelf.h.
//
// Настоящих файлов здесь нет, поэтому открыть на полке нечего: вместо файла поток находит ссылку, а дальше служба идёт по ней, как по
// любой другой. Менять полку нельзя: что на ней стоит, решает не человек, а то, что лежит на дисках.
#pragma once
#include "store.hpp"

namespace files {

class Shelf : public Store {
 public:
  // names — имена томов через нуль, count — сколько их.
  Shelf(const char* names, uint32_t count, uint32_t id, uint32_t owner, Holder holder, int port);
  int part_of(const char* name, size_t length) const override;

 private:
  void begin() override {}
  void end() override { os_close(port_); }
  int open(const Job& job, File*& file) override;
  int close(File*) override { return OS_OK; }
  int get(File&, uint64_t, void*, uint32_t) override { return OS_E_NO_OPERATION; }
  int put(File&, uint64_t, const void*, uint32_t) override { return OS_E_READ_ONLY; }
  int cut(File&, uint64_t) override { return OS_E_READ_ONLY; }
  int save(File&) override { return OS_OK; }
  uint64_t largest() override { return 0; }
  int where(const Job&, File&, uint32_t*) override { return OS_E_NO_OPERATION; }
  int with_path(const Job& job, uint32_t ret[4], bool& more) override;
  const char* link_at(uint32_t part, const char* path) override;

  int ask(uint32_t code, uint32_t part, uint32_t from, const char* path, void* out, uint32_t room, os_call& call);
  int look(uint32_t part, const char* path);      // FILES_IS_FOLDER, FILES_IS_LINK (тогда ссылка — в target_) или ошибка

  const int port_;
  char names_[volume_limit][32] = {};
  uint32_t count_ = 0;
  char target_[link_text + 1];
};

}  // namespace files
