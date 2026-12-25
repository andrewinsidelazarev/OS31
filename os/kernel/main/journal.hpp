// Журнал ОС в памяти: последние строки, чтобы прочесть их позже и не только по кабелю USB.
#pragma once

namespace os {

void journal_line(char level, const char* from, const char* text);  // строка модуля: уровень — I, W, E или D
void journal_begin();   // первым делом при старте: дальше каждая строка журнала попадает и сюда

}  // namespace os
