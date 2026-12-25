#include "sync.hpp"
#include "process.hpp"

namespace os {

KernelLock kernel;

void Waiter::wake(State why) {
  if (state != Sleeping) return;  // уже разбужен
  state = why;
  if (!xPortInIsrContext()) { xTaskNotifyGiveIndexed(task, signal); return; }
  BaseType_t urgent = pdFALSE;
  vTaskNotifyGiveIndexedFromISR(task, signal, &urgent);
  if (urgent) portYIELD_FROM_ISR();
}

// Текущий тик уже начался, и сколько от него осталось — неизвестно. Поэтому к сроку прибавляем ещё один:
// лучше проспать на миллисекунду дольше, чем разбудить раньше просимого. Ноль значит «не ждать» и остаётся нулём.
Deadline::Deadline(uint32_t ms) : forever_(ms == OS_FOREVER) {
  if (!forever_) end_ = xTaskGetTickCount() + (ms ? pdMS_TO_TICKS(ms > 0x3FFFFFFF ? 0x3FFFFFFF : ms) + 1 : 0);
}

TickType_t Deadline::left() const {
  if (forever_) return portMAX_DELAY;
  const int32_t ticks = static_cast<int32_t>(end_ - xTaskGetTickCount());
  return ticks > 0 ? ticks : 0;
}

WaitQueue::Result WaitQueue::wait(const Deadline& deadline, bool can_stop) {
  Thread* const thread = Thread::current();
  if (can_stop && thread && thread->process->stopping) return Stopped;
  Waiter me;
  me.task = xTaskGetCurrentTaskHandle();
  me.next = first_;
  first_ = &me;
  if (thread && can_stop) thread->waiter = &me;
  kernel.unlock();
  const bool notified = ulTaskNotifyTakeIndexed(signal, pdTRUE, deadline.left());
  kernel.lock();
  if (thread) thread->waiter = nullptr;
  // Срок вышел в тот же миг, когда нас разбудили: уведомление осталось лежать. Не убрать его — и
  // следующее ожидание кончится, не начавшись.
  if (me.state != Waiter::Sleeping && !notified) ulTaskNotifyValueClearIndexed(nullptr, signal, UINT32_MAX);
  if (me.state == Waiter::Woken) return Woken;
  for (Waiter** link = &first_; *link; link = &(*link)->next) {
    if (*link == &me) { *link = me.next; break; }
  }
  return me.state == Waiter::Stopped ? Stopped : TimedOut;
}

void WaitQueue::wake_all() {
  while (first_) {
    Waiter* const waiter = first_;
    first_ = waiter->next;
    waiter->wake(Waiter::Woken);
  }
}

}  // namespace os
