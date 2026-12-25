// Разбор файлов модулей (ELF для RISC-V).
#pragma once
#include "memory.hpp"

namespace os {

// Служба или программа: собрана под постоянные адреса, поэтому её только раскладывают по страницам.
int elf_load_program(const Memory& file, AddressSpace& space, uint32_t* entry);
// Драйвер: кладётся в память ядра, и его ссылки связываются с функциями ядра по именам.
int elf_load_driver(const Memory& file, bool internal, const char* name, uint32_t* entry);
// Раздел файла по имени (описание модуля лежит в «.osmodule»). Возвращает его место в файле.
bool elf_section(const Memory& file, const char* name, uint32_t* offset, uint32_t* size);

}  // namespace os
