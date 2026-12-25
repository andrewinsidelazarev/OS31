// Что нужно коду служб Evo от окружения: время, сон, журнал, замок и сигнал.
//
// Код служб не обращается к ядру ОС сам, а зовёт эти функции. В ОС они сделаны из вызовов ядра (env_os.cpp), на ПК
// — из эмулятора Evo (tests/evo/bench.cpp). Поэтому на ПК проверяется тот же код, что работает на плате.
#pragma once
#include <stddef.h>
#include <stdint.h>

#ifdef __GNUC__
#define ENV_PRINTF __attribute__((format(printf, 2, 3)))
#else
#define ENV_PRINTF
#endif

namespace env {

enum { Error = 1, Warning = 2, Info = 3 };  // то же, что OS_LOG_...

uint32_t millis();                          // с включения; через 49 дней начинается сначала, сравнивать — разностью
void sleep(uint32_t ms);
void print(int level, const char* format, ...) ENV_PRINTF;

class Mutex {
 public:
  void lock();
  void unlock();
 private:
  uint32_t state_ = 0;
};
class Guard {
 public:
  explicit Guard(Mutex& mutex) : mutex_(mutex) { mutex_.lock(); }
  ~Guard() { mutex_.unlock(); }
  Guard(const Guard&) = delete;
  Guard& operator=(const Guard&) = delete;
 private:
  Mutex& mutex_;
};

// «Что-то произошло»: один поток ждёт, другие подают. Поданный до ожидания сигнал не теряется. Проснуться можно и
// зря, поэтому после wait() состояние проверяют заново.
class Signal {
 public:
  void raise();
  void wait(uint32_t ms);
 private:
  uint32_t raised_ = 0, seen_ = 0;
};

}  // namespace env
