// Пути: /том/папка/файл.
#pragma once
#include <stddef.h>
#include <stdint.h>

namespace files {

// Привести путь к простому виду на месте: без «.», «..», двойных и последних черт. false — это не путь.
// Годится только UTF-8 без управляющих букв и обратных черт: их FAT принимает за разделитель папок.
bool simplify(char* path, size_t length);

// Имя тома из простого пути и путь внутри него: /evo/a/b → evo, /a/b. Путь тома — «/».
struct Inside { const char* volume; size_t volume_length; const char* path; };
Inside split(const char* path);

// Годится ли текст для ссылки: правильный UTF-8 без управляющих букв и обратных черт.
bool good_target(const char* text);

// Имя диска для FILES_ATTACH: буквы a–z и цифры, группы через «-». Окончание -p2 занято: это второй том диска.
bool good_disk_name(const char* name);

}  // namespace files
