// Переход между ядром и программой. Сам переход — в entry.S.
#pragma once
#include <cstdint>

namespace os {

// Всё состояние потока программы, пока он не исполняется. Порядок полей знает entry.S.
struct UserContext {
  uint32_t x[32];    // регистры; x[0] у RISC-V всегда ноль, его место занимает pc — адрес команды
  uint32_t cause;    // почему остановились: 8 — вызов ядра, остальные — ошибки (mcause)
  uint32_t value;    // адрес или команда, на которой остановились (mtval)
  uint32_t satp;     // таблица страниц процесса
  uint32_t stack;    // стек ядра, на который вернуться
  uint32_t illegal;  // подробность к «неверной команде»: бит 0 — FPU ещё не включён
  uint32_t stop;     // не ноль — в программу не входить, вернуться в ядро: Leave и Attend

  uint32_t& pc() { return x[0]; }
  uint32_t& sp() { return x[2]; }
  uint32_t& a(int n) { return x[10 + n]; }  // a0–a7: параметры вызова и результат
};

enum Cause : uint32_t {
  FetchFault = 1, IllegalInstruction = 2, Breakpoint = 3, LoadMisaligned = 4, LoadFault = 5, StoreMisaligned = 6, StoreFault = 7,
  SystemCall = 8, FetchPageFault = 12, LoadPageFault = 13, StorePageFault = 15, StopRequested = 0xFFFFFFFF
};

enum Stop : uint32_t {
  Leave = 1,   // процесс снимают: в программу больше не входить
  Attend = 2   // ядру надо заняться этим потоком (process.cpp, attend), потом он пойдёт дальше
};
inline void ask_stop(UserContext& context, Stop why) { __atomic_fetch_or(&context.stop, why, __ATOMIC_SEQ_CST); }  // можно и из прерывания

extern "C" uint32_t enter_user(UserContext* context);

void psram_begin();                // ошибки контроллера PSRAM (psram.cpp)
void psram_note_jump(uint32_t address);  // программа прыгнула туда, где ей ничего нет
void trap_begin();                 // поставить входы ядра на обоих ядрах процессора
bool enable_fpu(const UserContext& context);  // программа впервые тронула FPU: отдать его этому потоку
const char* cause_text(uint32_t cause);

}  // namespace os
