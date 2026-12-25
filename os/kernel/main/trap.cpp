#include "trap.hpp"
#include <cstddef>
#include "esp_ipc.h"
#include "riscv/csr.h"
#include "riscv/csr_clic.h"

extern "C" char kernel_exception_entry[], kernel_interrupt_table[];

namespace os {

static_assert(offsetof(UserContext, cause) == 128 && offsetof(UserContext, value) == 132 && offsetof(UserContext, satp) == 136 &&
              offsetof(UserContext, stack) == 140 && offsetof(UserContext, illegal) == 144 && offsetof(UserContext, stop) == 148,
              "смещения записаны в entry.S");

static void use_kernel_entries(void*) {
  RV_WRITE_CSR(mscratch, 0);  // сейчас исполняется ядро
  RV_WRITE_CSR(mtvec, reinterpret_cast<uint32_t>(kernel_exception_entry) | 3);  // 3 — режим CLIC, как у ESP-IDF
  RV_WRITE_CSR(MTVT_CSR, reinterpret_cast<uint32_t>(kernel_interrupt_table));
}

void trap_begin() {
  // Регистры входов у каждого ядра процессора свои.
  esp_ipc_call_blocking(0, use_kernel_entries, nullptr);
  esp_ipc_call_blocking(1, use_kernel_entries, nullptr);
}

bool enable_fpu(const UserContext& context) {
  constexpr uint32_t fpu_off = 1, fpu_state = 3u << 13;
  if (!(context.illegal & fpu_off) || (RV_READ_CSR(mstatus) & fpu_state)) return false;  // FPU включён — команда и правда неверна
  // Копия ft0 в ft0 ничего не меняет, но заставляет ESP-IDF включить FPU этой задаче и вернуть её
  // прежние регистры: сохраняет их она же, при переключении задач.
  __asm__ volatile("fmv.s ft0, ft0");
  return true;
}

const char* cause_text(uint32_t cause) {
  switch (cause) {
    case FetchFault: case FetchPageFault: return "jump to a forbidden address";
    case IllegalInstruction: return "illegal instruction";
    case Breakpoint: return "breakpoint";
    case LoadMisaligned: case StoreMisaligned: return "misaligned address";
    case LoadFault: case LoadPageFault: return "read from a forbidden address";
    case StoreFault: case StorePageFault: return "write to a forbidden address";
    default: return "fault";
  }
}

}  // namespace os
