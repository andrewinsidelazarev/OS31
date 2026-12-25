// Файл символической ссылки. FAT32 и exFAT ссылок не знают, поэтому macOS придумала для таких дисков обычный файл особого вида,
// и мы храним ссылки так же:
//
//   XSym\n                     пометка
//   0019\n                     сколько байтов в пути
//   32 буквы и \n               MD5 пути: случайный файл с такой пометкой за ссылку не примем
//   путь, \n и пробелы          до 1067 байтов ровно
#pragma once
#include <stddef.h>
#include <stdint.h>

namespace files {

constexpr uint32_t link_size = 1067, link_head = 43, link_text = 1024;

// Собрать файл. text — куда ведёт ссылка, не длиннее link_text.
void write_link(const char* text, char (&to)[link_size]);
// Разобрать прочитанный файл на месте: возвращает путь с нулём в конце или nullptr — это не ссылка.
const char* read_link(char (&file)[link_size + 1]);

}  // namespace files
