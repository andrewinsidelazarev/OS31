// Защита работы с носителями на время перезапуска, обновления или передачи Evo.
#pragma once
#include "files.h"

namespace files {
struct Activity;
struct Job;

int guard_call(const os_request& r);
void guard_leave(uint32_t client);

// Сначала задание в очереди. При успехе регистрацию забирает открытый файл или проверка.
int begin_activity(Job& job, const char* disk, bool write);
void end_activity(Activity*& work);
void audit_started(Activity* work);
bool audit_stopped(Activity* work, uint32_t permille);
}  // namespace files
