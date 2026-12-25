// Выпуски на сервере: что там последнее и как его скачать.
#pragma once
#include "base.hpp"

struct Address { char host[256]; uint32_t port; char path[1024]; };
struct Release {
  update_offer offer;
  uint8_t sha256[32];
  Address file;
};
Result server_ask(Release& to);
Result server_install(const Release& release);
bool newer(const char* version, const char* than);
