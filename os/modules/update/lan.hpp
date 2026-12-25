// Приём выпуска по домашней сети с любого компьютера.
#pragma once
#include "base.hpp"

constexpr uint32_t code_size = 16;                // букв в коде
void lan_begin();                                 // запустить поток приёма
// Включить, выключить, сменить код (UPDATE_LAN_...). В code — код, если приём включён. Результат — включён ли, или ошибка.
int lan_switch(uint32_t what, char code[code_size + 1]);
