// Сокеты и ожидания службы net.
#pragma once
#include <cstdint>
#include "os.h"

void sockets_begin();
// Вызов клиента. Ответ уходит сразу или позже, когда дело сделается.
void sockets_call(const os_request& request, const uint8_t* input, uint32_t input_size);
void sockets_forget(uint32_t client);     // клиент ушёл
void sockets_judge();                     // человек сменил правила: оборвать то, чего они больше не разрешают
void sockets_advance(bool network_changed, bool online);  // ответить тем, кто дождался; сказать новости
uint32_t sockets_wait();                  // мс до ближайшего срока; OS_FOREVER — некого торопить
