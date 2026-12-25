// Время ОС для проверки сроков.
#pragma once

bool time_begin(int port);                // о переменах часов сообщат в этот порт
void time_changed(bool watch_again);      // часы сменились; watch_again — служба часов перезапустилась
bool time_known();
