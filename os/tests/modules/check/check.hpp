// Общее для частей программы check.
#pragma once
#include "os.h"

extern int echo, echo_rust;                       // связи с проверочными службами
void check(bool ok, const char* what, long got = 0);
int call(int handle, uint32_t code, os_call& c, uint32_t a0 = 0, const void* in = nullptr, uint32_t in_size = 0, void* out = nullptr,
         uint32_t out_size = 0, uint32_t ms = 5000, int pass = 0);
void check_enemies();                             // enemies.cpp
void check_sound();                               // sound.cpp
void check_network(int (*launch)(const char*, const char*), struct os_exit (*finish)(int, uint32_t, bool));  // network.cpp
void check_tables(int (*launch)(const char*, const char*), struct os_exit (*finish)(int, uint32_t, bool));   // tables.cpp
