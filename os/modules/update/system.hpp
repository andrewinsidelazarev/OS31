// Часть выпуска system: файлы для диска самой ОС (abi/release.h).
#pragma once
#include "base.hpp"
#include "release.h"

// Принимает часть system кусками, как она идёт из сети или из файла, и раскладывает её файлы по /sys/SYSTEM31.
//
// Писать поверх прежних файлов нельзя: приём может оборваться, а сумму части мы узнаём только в её конце. Поэтому каждый файл
// пишется рядом, с именем «….new», а подменяет прежний в commit() — когда выпуск принят целиком и сверен. Не дошло до commit() —
// abandon() убирает написанное, и на диске всё как было.
class SystemFiles {
 public:
  static Result room(uint32_t size);                  // хватит ли места на диске ОС для части такого размера
  void begin();                                       // новый выпуск: забыть всё прежнее
  Result feed(const uint8_t* data, uint32_t size);    // очередной кусок части
  Result end() const;                                 // часть кончилась: все ли файлы приняты целиком
  Result commit();                                    // подменить прежние файлы новыми
  void abandon();                                     // убрать написанное

 private:
  enum State { Head, Entry, Path, Data, Done };
  Result open(const char* path);
  Result close();
  void next();                                        // файл принят: ждём следующую запись или конец
  void tidy(uint32_t total);                          // убрать с диска ОС то, чего в выпуске больше нет
  void sweep(char* path, uint32_t total);             // …из этой папки и всех, что в ней

  State state_ = Head;
  uint8_t small_[OS_FILES_PATH + 1] = {};             // сюда собирается заголовок, запись или путь, если кусок разрезал их
  uint32_t need_ = sizeof(os_files), have_ = 0;
  uint32_t files_left_ = 0, left_ = 0;                // сколько файлов ещё впереди и сколько байтов осталось в этом
  uint32_t number_ = 0;                               // номер открытого файла; 0 — файл не открыт
  uint64_t at_ = 0;
  uint32_t count_ = 0;                                // сколько файлов уже написано рядом с прежними
  char names_[OS_FILES_LIMIT][OS_FILES_PATH + 1] = {};
};
