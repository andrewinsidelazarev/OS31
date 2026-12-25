#include "paths.hpp"
#include <string.h>

namespace files {
namespace {

bool letter(char c) { return c >= 'a' && c <= 'z'; }
bool digit(char c) { return c >= '0' && c <= '9'; }

// Правильный ли это UTF-8: без лишних байтов, недописанных букв и слишком длинной записи.
bool good_text(const unsigned char* s) {
  while (*s) {
    if (*s < 0x20 || *s == '\\' || *s == 0x7F) return false;
    const int more = *s < 0x80 ? 0 : *s >= 0xC2 && *s < 0xE0 ? 1 : *s >= 0xE0 && *s < 0xF0 ? 2 : *s >= 0xF0 && *s < 0xF5 ? 3 : -1;
    if (more < 0) return false;
    if ((*s == 0xE0 && s[1] < 0xA0) || (*s == 0xED && s[1] >= 0xA0) || (*s == 0xF0 && s[1] < 0x90) || (*s == 0xF4 && s[1] >= 0x90)) return false;
    ++s;
    for (int i = 0; i < more; ++i, ++s) if ((*s & 0xC0) != 0x80) return false;
  }
  return true;
}

}  // namespace

bool simplify(char* path, size_t length) {
  if (path[0] != '/' || strlen(path) != length || !good_text(reinterpret_cast<const unsigned char*>(path))) return false;
  char* to = path;                                // to — конец готовой части, она без последней черты
  for (const char* from = path; *from; ) {
    while (*from == '/') ++from;
    const size_t size = strcspn(from, "/");
    if (size == 2 && from[0] == '.' && from[1] == '.') {
      while (to > path && *--to != '/') {}        // выше корня — тот же корень
    } else if (size && !(size == 1 && from[0] == '.')) {
      *to++ = '/';
      memmove(to, from, size);
      to += size;
    }
    from += size;
  }
  if (to == path) *to++ = '/';
  *to = 0;
  return true;
}

Inside split(const char* path) {
  const size_t length = strcspn(path + 1, "/");
  return {path + 1, length, path[1 + length] ? path + 1 + length : "/"};
}

bool good_target(const char* text) { return *text && good_text(reinterpret_cast<const unsigned char*>(text)); }

bool good_disk_name(const char* name) {
  const size_t length = strlen(name);
  if (length > 24 || !letter(name[0]) || !strcmp(name, "sys") || !strcmp(name, "app") || !strcmp(name, "data")) return false;
  for (size_t i = 0; i < length; ++i) if (!letter(name[i]) && !digit(name[i]) && !(name[i] == '-' && name[i + 1] && name[i + 1] != '-')) return false;
  const char* const last = strrchr(name, '-');
  return !last || last[1] != 'p' || !last[2] || strspn(last + 2, "0123456789") != strlen(last + 2);
}

}  // namespace files
