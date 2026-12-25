// Сторож драйвера hci, выставленный наружу для Python.
#include "guard.hpp"

#define OUT extern "C" __declspec(dllexport)
OUT Guard* guard_new() { return new Guard; }
OUT void guard_delete(Guard* guard) { delete guard; }
OUT void guard_seen(Guard* guard, const uint8_t* message, uint32_t length) { guard->seen(message, length); }
OUT int guard_allow(Guard* guard, const uint8_t* message, uint32_t length) { return guard->allow(message, length); }
OUT int guard_advertisement(const uint8_t* message, uint32_t length) { return Guard::advertisement(message, length); }
