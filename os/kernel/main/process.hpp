// Процесс — работающая служба или программа: своя память, потоки и ручки.
#pragma once
#include "memory.hpp"
#include "port.hpp"
#include "trap.hpp"

namespace os {

class Process;
struct Module;
struct Usage;

// Приоритеты FreeRTOS. Она всегда даёт процессор тому, у кого число больше, а остальные ждут. Поэтому у служб и у программ числа
// разные: обычный поток программы всегда ниже любой службы. Числа 1–10 из описания модуля сравнивают только своих.
// Исключение — потоки программ с приоритетом 9 и 10: они готовят и подают звук. Экран и оболочка — службы, и пока они перерисовывали окна на
// обоих ядрах процессора, музыке не доставалось ничего: при переключении программ она прерывалась (28.12.2026). Поэтому звук стоит выше
// окон, но процессора ему положено немного: взял больше своей доли — на время вернулся к обычным программам.
// Тот, кто долго считает и почти не спит, на время переходит на нижнюю ступень (process.cpp, attend).
constexpr int busy_program_level = 1, program_level = 2, busy_service_level = 5, service_level = 6;  // программы 2–3, службы 6–15
constexpr int sound_level = service_level + 7;  // как у службы с приоритетом 8: выше только служба звука и обмен с Evo
int level_of(uint32_t kind, uint32_t priority);

struct Thread {
  UserContext* context;          // регистры программы — в PSRAM, рядом со стеком ядра этого потока
  Process* process;
  Usage* usage;                  // счёт, общий у всех таких же потоков процесса
  Thread* next;
  TaskHandle_t task;
  Waiter* waiter;                // на чём поток спит: снять процесс — значит, разбудить его
  uint32_t stack, stack_size;    // стек программы
  uint32_t end_word;             // адрес слова, которое обнулить в конце потока
  bool service;
  bool generous;                 // долю процессора считаем щедро: это служба или программа, за которую служба поручилась
  bool sound;                    // готовит звук: приоритет 9 или 10
  int level;                     // приоритет, пока поток не занимает процессор слишком долго
  bool lowered;                  // на нижней ступени: его процесс занимает процессор слишком долго
  volatile uint32_t silent;      // сколько тиков работает, ни разу не позвав ядро
  uint32_t refused_pc, refused_address, refused_at, refusals;  // процессор раз за разом отказывает в одном и том же (stale_translation)
  static Thread* current();      // поток программы, в чьей задаче мы сейчас; nullptr — задача самого ядра
  static Thread* running(int core);  // то же, но на этом ядре процессора
};

struct Handle {
  enum Type : uint8_t { Empty, ToPort, Receive, OfProcess };
  Type type = Empty;
  void* object = nullptr;
};

struct WordWaiter { WordWaiter* next; uint32_t address; WaitQueue queue; bool woken; };

// Сколько процесс занимает одно из двух ядер процессора. Каждый тик его работы прибавляет несколько единиц, каждый прошедший тик
// отнимает восемь. Прибавляем 64 — значит, пока процесс берёт меньше восьмой части времени, здесь около нуля, а если больше —
// число растёт. Считаем на весь процесс: иначе программа из тридцати потоков получила бы времени втридцатеро, а новый поток
// начинал бы с нуля.
struct Load {
  static constexpr uint32_t pace = 8;
  uint32_t sum;
  TickType_t at;
  uint32_t left(TickType_t now) const { const TickType_t passed = now - at; return passed < sum / pace ? sum - passed * pace : 0; }
};
// Лежит во внутренней памяти, отдельно от Process: прерывание часов приходит и тогда, когда PSRAM недоступна.
struct Usage {
  Load load[2];                  // пишет только прерывание часов, каждое ядро процессора — своё
  volatile uint32_t busy[2];     // сколько тиков здесь работали эти потоки
  volatile bool greedy;          // занимает процессор слишком долго: потоки уходят на нижнюю ступень
};

class Process {
 public:
  static constexpr int token_limit = OS_CALL_LIMIT, thread_limit = 32;
  static constexpr int handle_limit = 256, program_handle_limit = 64;  // службе отдают порты многие клиенты

  uint32_t id = 0;
  Module* module = nullptr;      // описание; ядро держит его, пока жив процесс
  AddressSpace space;
  Handle handles[handle_limit];  // ручка n лежит в handles[n - 1]
  int handle_top = 0;            // дальше этого места ручек нет
  struct { Call* call; uint32_t serial; } tokens[token_limit] = {};
  int taken = 0;                 // сколько из них занято
  bool crowded = false;          // чей-то вызов оставлен в очереди: клиент уже занял свою долю мест
  Thread* threads = nullptr;
  int thread_count = 0;
  volatile bool stopping = false;
  bool finished = false;
  int watchers = 0;              // сколько ручек указывает на процесс
  os_exit exit = {};
  char* arguments = nullptr;
  uint32_t arguments_size = 0;
  WordWaiter* words = nullptr;
  WaitQueue inbox;               // что-то пришло в один из портов
  WaitQueue ended;
  Process* parent = nullptr;     // у кого ручка этой программы: ему сказать, что она кончилась
  WaitQueue children;            // кончилась одна из его программ
  Process* next = nullptr;       // в списке работающих программ, запущенных через OS_SYS_SPAWN
  int64_t started_at = 0;
  // Сколько времени процессора берёт процесс. Счетов два: у обычных потоков и у спешных — с приоритетом 9 и 10. Иначе проигрыватель,
  // который подаёт звук, опускался бы на нижнюю ступень вместе с окном своей же программы, если та долго рисует.
  Usage* usage = nullptr;
  bool urgent = false;           // OS_LAUNCH_URGENT
  int lend_port = 0;             // OS_SYS_LEND: ручка порта, куда просить лишнюю память; 0 — не обещал
  uint32_t lend_code = 0;
  uint32_t log_lines = 0;        // сколько строк журнала написано подряд (syscalls.cpp, wait_for_log)
  TickType_t log_time = 0;

  ~Process() { heap_caps_free(usage); }

  // Создать процесс из файла модуля и запустить его главный поток. Модуль уже занесён в таблицу.
  static int start(Module* module, const Memory& image, const Memory& arguments, Process** result, bool urgent = false);
  int add_thread(uint32_t entry, uint32_t argument, uint32_t stack_size, uint32_t priority, uint32_t end_word);
  void stop(uint32_t reason, int code, uint32_t address = 0, uint32_t pc = 0);  // под замком

  // Ручки — под замком.
  int add_handle(Handle::Type type, void* object);  // номер или OS_E_FULL
  void* find(int handle, Handle::Type type) const;  // nullptr — нет такой
  int close(int handle);                            // замок берёт сама
};

void processes_begin();
int processor_load(uint32_t index, os_load* row);  // под замком: OS_SYS_LOAD
Process* program_after(uint32_t id);     // под замком: работающая программа со следующим по порядку номером или nullptr
void process_release(Process* process);  // под замком: на одну ручку меньше
void run_system_call(Thread& thread);

}  // namespace os
