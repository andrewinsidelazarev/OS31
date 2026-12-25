// Пробный запуск новой версии: чего от неё ждём и чем кончилось.
#pragma once
#include "base.hpp"

int trial_expect(const char* version, uint32_t build);  // перед переключением: запомнить, что работает сейчас
void trial_forget();
// При запуске службы. true — эта версия на пробе: вызвать trial_run().
bool trial_begin();
void trial_run();
void trial_last(update_state& to);
