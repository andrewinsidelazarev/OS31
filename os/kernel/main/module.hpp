// Модули: описания, загрузка файлов и запуск в нужном порядке.
#pragma once
#include "memory.hpp"
#include "port.hpp"

namespace os {

class Process;

struct Need {
  char name[OS_NAME_SIZE];
  uint16_t major, minor;
  bool optional;                 // wants: без этого интерфейса модуль тоже работает
  bool for_programs;             // provides у драйвера: интерфейс открыт и программам
};

constexpr int interface_limit = 128;  // столько имён интерфейсов у всех модулей вместе

// Описание модуля — текст module.txt, который сборка кладёт внутрь его файла.
struct Description {
  static constexpr int need_limit = 32, provide_limit = 12;  // отсюда же их берёт tools/build.py
  char name[OS_NAME_SIZE] = {};
  uint32_t kind = 0, version = 0;
  Need needs[need_limit], provides[provide_limit];
  int need_count = 0, provide_count = 0;
  uint32_t memory = 1024 * 1024, stack = 16 * 1024, priority = 5;
  bool at_boot = false, restart = false, internal = false;
  char* text = nullptr;          // строки «right …» ищутся прямо в нём

  int parse(const char* source, uint32_t size, const char** error);  // OS_OK или OS_E_...; error — слова для журнала
  bool has_right(const char* right) const;
  bool may_open(const char* interface_name) const;
};

struct Module {
  enum State { Idle, Waiting, Running, Failed };
  Module* next = nullptr;
  Description description;
  uint32_t file_offset = 0, file_size = 0, file_crc = 0;  // файл в пакете модулей
  Port* ports[Description::provide_limit] = {};
  Process* process = nullptr;
  State state = Idle;
  uint32_t starts = 0;
  int crashes = 0;               // подряд, без долгой спокойной работы
  static constexpr int64_t never = INT64_MAX;
  int64_t started_at = 0, start_after = 0;  // Failed и не never — тогда попробовать снова
  bool served = false;           // в этом запуске объявила свой интерфейс
  char note[128] = {};           // что сказать в журнал: под замком писать туда нельзя, это сделает задача modules
  bool note_is_error = false;
  bool listed = false;           // занесён в таблицу; иначе живёт, пока жив его процесс
  char granted[256] = {};        // права, которые программе с диска дал запустивший, через пробел
  char* place = nullptr;         // …и место приложения на дисках (os_launch.place)
  uint32_t place_size = 0;
  bool allowed(const char* right) const;
};

void modules_begin();
void board_begin();  // board.cpp: описание платы для os_driver_board()                      // прочитать пакет модулей и запустить то, что нужно при включении
void module_needed(Port* port);            // под замком: интерфейс понадобился
void module_process_ended(Process* process);  // под замком: решить, что дальше с портами модуля
void modules_changed();                    // пересмотреть, кого пора запускать
Port* find_port(const char* interface_name);  // под замком
Module* module_at(uint32_t index);         // под замком
int module_from_file(const Memory& file, bool listed, Module** result, const char** error);  // разобрать описание файла
const Need* missing_need(const Description& description);  // под замком: какого из нужных интерфейсов в ОС нет; nullptr — все есть
bool needs_others(const Description& description, const Module* module);  // под замком: просит ли он интерфейсы, которые даёт не module
void module_delete(Module* module);
bool name_is_taken(const char* name);      // под замком: так зовут службу или драйвер ОС

}  // namespace os
