// Замки ядра и ожидание.
//
// Все таблицы ядра (процессы, порты, ручки, модули) защищает один замок `kernel`. Пока он взят, прерывания
// на этом ядре процессора запрещены, а второе ядро ждёт его, не засыпая. Поэтому под ним — только короткие
// действия с таблицами: ни копирования, ни журнала, ни загрузки модулей, ни создания задач. Зато взять и
// отпустить его в десять раз быстрее, чем мьютекс FreeRTOS, а нужен он при каждом вызове по нескольку раз.
#pragma once
#include <cstdint>
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"

namespace os {

class Mutex {  // для долгих действий: кто не успел — спит
 public:
  Mutex() : handle_(xSemaphoreCreateMutexStatic(&storage_)) {}
  Mutex(const Mutex&) = delete;
  void lock() { xSemaphoreTake(handle_, portMAX_DELAY); }
  void unlock() { xSemaphoreGive(handle_); }

 private:
  StaticSemaphore_t storage_;
  SemaphoreHandle_t handle_;
};

class KernelLock {
 public:
  void lock() { portENTER_CRITICAL(&spin_); }
  void unlock() { portEXIT_CRITICAL(&spin_); }
  void lock_in_interrupt() { portENTER_CRITICAL_ISR(&spin_); }  // драйвер будит клиента прямо из прерывания
  void unlock_in_interrupt() { portEXIT_CRITICAL_ISR(&spin_); }

 private:
  portMUX_TYPE spin_ = portMUX_INITIALIZER_UNLOCKED;
};
extern KernelLock kernel;

template <class Lock> class Guard {
 public:
  explicit Guard(Lock& lock) : lock_(lock) { lock_.lock(); }
  ~Guard() { lock_.unlock(); }
  Guard(const Guard&) = delete;

 private:
  Lock& lock_;
};

// Запись о спящем потоке. Лежит на его же стеке: уйти оттуда он может, только взяв замок ядра, поэтому
// тот, кто его будит под замком, всегда видит её целой.
struct Waiter {
  enum State { Sleeping, Woken, Stopped };
  Waiter* next = nullptr;
  TaskHandle_t task = nullptr;
  State state = Sleeping;
  void wake(State why);  // под замком kernel
};

// У каждой задачи FreeRTOS есть свои счётчики уведомлений. Нулевым пользуется сама ESP-IDF, ядро — первым.
constexpr UBaseType_t signal = 1;
static_assert(configTASK_NOTIFICATION_ARRAY_ENTRIES > signal);

// Срок ожидания: считается один раз, чтобы повторные пробуждения его не продлевали.
class Deadline {
 public:
  explicit Deadline(uint32_t ms);
  TickType_t left() const;

 private:
  bool forever_;
  TickType_t end_ = 0;
};

// Очередь спящих потоков. Все функции вызывают под замком kernel; wait() на время сна его отпускает.
class WaitQueue {
 public:
  enum Result { Woken, TimedOut, Stopped };  // Stopped — процесс этого потока снимают
  Result wait(const Deadline& deadline, bool can_stop = true);
  void wake_all();

 private:
  Waiter* first_ = nullptr;
};

}  // namespace os
