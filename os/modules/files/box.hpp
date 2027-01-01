// Архивы как папки. Путь упёрся в файл — /evo/GAMES.ZIP/ELITE, — и диск отвечает «нет такого». Тогда путь приходит сюда, а отсюда вопрос идёт модулю,
// который умеет заглядывать внутрь файлов: договор — в abi/inside.h.
//
// Это такое же хранилище со своим потоком, как и диск, но томов у него нет, и в списке дисков его не видно: сюда попадают только с дисков
// (Store::path_step). Ответ приходит не сразу, архив ещё надо открыть и распаковать. Модуль тогда просит спросить позже, работа встаёт в конец
// очереди, и медленный архив не задерживает тех, у кого всё готово.
#pragma once
#include "store.hpp"

namespace files {

class Box : public Store {
 public:
  Box(uint32_t id, uint32_t owner, Holder holder, int port) : Store("inside", id, owner, holder), port_(port) {}
  int part_of(const char*, size_t) const override { return -1; }

 private:
  struct Packed : File { uint32_t packed; };      // номер файла у модуля

  void begin() override {}
  void end() override { os_close(port_); }
  int open(const Job& job, File*& file) override;
  int close(File* file) override;
  int get(File& file, uint64_t at, void* to, uint32_t size) override;
  int put(File&, uint64_t, const void*, uint32_t) override { return OS_E_READ_ONLY; }
  int cut(File&, uint64_t) override { return OS_E_READ_ONLY; }
  int save(File&) override { return OS_OK; }
  uint64_t largest() override { return 0; }
  int where(const Job&, File&, uint32_t*) override { return OS_E_NO_OPERATION; }
  int with_path(const Job& job, uint32_t ret[4], bool& more) override;
  bool inside() const override { return true; }

  int ask(uint32_t code, const Job& job, uint32_t from, void* out, uint32_t room, os_call& call);

  const int port_;
  char path_[path_limit + 2];                     // путь файла, нуль, путь внутри него
};

}  // namespace files
