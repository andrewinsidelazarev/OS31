#include "links.hpp"
#include <stdio.h>
#include <string.h>
#include "md5.hpp"

namespace files {
namespace {

void head_of(const char* text, size_t size, char (&head)[link_head + 1]) {
  uint8_t sum[16];
  md5(text, static_cast<uint32_t>(size), sum);
  int at = snprintf(head, sizeof head, "XSym\n%04u\n", static_cast<unsigned>(size));
  for (const uint8_t byte : sum) at += snprintf(head + at, sizeof head - at, "%02x", byte);
  head[at] = '\n';
  head[at + 1] = 0;
}

}  // namespace

void write_link(const char* text, char (&to)[link_size]) {
  const size_t size = strlen(text);
  char head[link_head + 1];
  head_of(text, size, head);
  memset(to, ' ', sizeof to);
  memcpy(to, head, link_head);
  memcpy(to + link_head, text, size);
  if (size < link_text) to[link_head + size] = '\n';
}

const char* read_link(char (&file)[link_size + 1]) {
  if (memcmp(file, "XSym\n", 5) || file[9] != '\n') return nullptr;
  size_t size = 0;
  for (int i = 5; i < 9; ++i) {
    if (file[i] < '0' || file[i] > '9') return nullptr;
    size = size * 10 + static_cast<size_t>(file[i] - '0');
  }
  if (!size || size > link_text) return nullptr;
  char head[link_head + 1];
  char* const text = file + link_head;
  head_of(text, size, head);
  if (memcmp(file, head, link_head) || memchr(text, 0, size)) return nullptr;
  text[size] = 0;
  return text;
}

}  // namespace files
