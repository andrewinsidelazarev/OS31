#include "process.hpp"
#include <cstring>
#include <new>
#include "elf.hpp"
#include "esp_attr.h"
#include "esp_freertos_hooks.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "freertos/idf_additions.h"
#include "freertos/queue.h"
#include "module.hpp"

namespace os {

static const char* const tag = "process";
// Стек потока внутри ядра. Их столько же, сколько потоков у всех служб и программ, — десятки, — поэтому они лежат в PSRAM:
// внутренней памяти всего 280 КБ, и без неё не работает радио. Часто нужное процессор всё равно держит в кэше. Запись во
// flash обмен с PSRAM не останавливает (sdkconfig.defaults), а прерывания работают на своём, внутреннем стеке.
static constexpr uint32_t kernel_stack = 8192;
static constexpr int reaper_priority = 20;
static uint32_t next_process = 1;
static Process* programs;  // работающие программы, которых нет в пакете ОС
static QueueHandle_t ended_threads;

// Указатель на поток ОС хранит сама задача FreeRTOS, в своей ячейке. Ячейка 0 занята: в ней библиотека pthread из ESP-IDF держит
// список своих значений, и ядро приняло бы его за поток (23.12.2026 так портилась память радио).
constexpr int own_cell = 1;
static_assert(configNUM_THREAD_LOCAL_STORAGE_POINTERS > own_cell);
Thread* IRAM_ATTR Thread::current() { return static_cast<Thread*>(pvTaskGetThreadLocalStoragePointer(nullptr, own_cell)); }
Thread* IRAM_ATTR Thread::running(int core) { return static_cast<Thread*>(pvTaskGetThreadLocalStoragePointer(xTaskGetCurrentTaskHandleForCore(core), own_cell)); }

// ---- Потоки ----

static void report_fault(const Thread& thread, uint32_t cause) {
  const uint32_t* const x = thread.context->x;
  ESP_LOGE(tag, "[%s] stopped: %s 0x%08lx, instruction 0x%08lx, called from 0x%08lx, stack 0x%08lx", thread.process->module->description.name,
           cause_text(cause), thread.context->value, x[0], x[1], x[2]);
}

// Страница есть и право дано, а процессор отказал: он помнит старую запись таблицы. Но если на ту же команду он отказывает тысячу
// раз подряд, без перерывов, дело не в старой записи, и поток ходил бы по этому кругу вечно.
static bool stale_translation(Thread& thread, uint32_t cause) {
  const uint32_t right = cause == FetchPageFault ? Execute : cause == LoadPageFault ? Read : cause == StorePageFault ? Write : 0;
  if (!right) return false;
  const Pin pin(&thread.process->space);
  if (!thread.process->space.locate(thread.context->value, right)) return false;
  const uint32_t now = esp_timer_get_time();
  if (thread.refused_pc != thread.context->pc() || thread.refused_address != thread.context->value || now - thread.refused_at > 1000) thread.refusals = 0;
  thread.refused_pc = thread.context->pc();
  thread.refused_address = thread.context->value;
  thread.refused_at = now;
  if (++thread.refusals > 1000) return false;
  __asm__ volatile("sfence.vma");
  return true;
}

// ---- Процессор — на всех ----

// FreeRTOS отдаёт процессор старшему, и программа, которая считает без остановки, не пустила бы младших никогда. Поэтому прерывание
// часов ведёт счёт (Load), и если процесс слишком долго занимает больше своей доли, его потоки уходят на нижнюю ступень: там такие
// же работают по очереди, а все остальные — раньше них. Счёт вернулся к нулю — и они вернулись на своё место.
// Доля программы — восьмая часть ядра процессора. Больше нельзя: три программы, берущие по трети, вместе заняли бы всё.
// Доля службы — половина. А модулю, который готовит звук, положены восемь девятых: шестьдесят голосов песни MIDI занимают больше
// половины ядра, и это не жадность. Раньше его опускали ниже экрана, и музыка заикалась от каждого движения на нём (28.12.2026).
constexpr struct { uint32_t weight, limit; } program_share = {64, 40 * (64 - Load::pace)},  // сколько прибавляет тик работы и с какого
                                             service_share = {16, 1000 * (16 - Load::pace)},  // числа доля исчерпана: 40 мс работы
                                             sound_share = {9, 1000 * (9 - Load::pace)};      // подряд, у остальных — секунда
// Звуку — своё ядро процессора, второе. Поток, который хоть раз считал дробные числа, ESP-IDF навсегда оставляет на том ядре, где это
// случилось, и звук с экраном могли оказаться на одном, а другое стояло без дела. Поэтому остальные такие потоки живут на первом:
// ordinary_core в trap.cpp.
constexpr BaseType_t sound_core = 1;
// Служба, которая работает столько времени и ни разу не позвала ядро, зациклилась: ответа от неё никто не дождётся.
constexpr uint32_t hang_limit = 10000;

int level_of(uint32_t kind, uint32_t priority) {
  if (kind != OS_KIND_PROGRAM) return service_level + priority - 1;
  return priority > 8 ? sound_level : program_level + (priority - 1) / 4;
}

// Сколько тиков каждое ядро процессора стояло без дела и сколько работало само ядро ОС: драйверы, радио, сеть.
static volatile uint32_t idle_ticks[2], kernel_ticks[2];
static TaskHandle_t idle_tasks[2];

// Прерывание системных часов на каждом из двух ядер процессора. Всё, что ему нужно, — во внутренней памяти.
static void IRAM_ATTR on_tick() {
  const int core = xPortGetCoreID();
  Thread* const thread = Thread::current();
  if (!thread) {
    volatile uint32_t& ticks = xTaskGetCurrentTaskHandleForCore(core) == idle_tasks[core] ? idle_ticks[core] : kernel_ticks[core];
    ticks = ticks + 1;
    return;
  }
  Usage& usage = *thread->usage;
  usage.busy[core] = usage.busy[core] + 1;
  Load& load = usage.load[core];
  const TickType_t now = xTaskGetTickCountFromISR();
  const uint32_t limit = !thread->generous ? program_share.limit : thread->sound ? sound_share.limit : service_share.limit;
  load.sum = load.left(now) + (!thread->generous ? program_share.weight : thread->sound ? sound_share.weight : service_share.weight);
  load.at = now;
  if (load.sum > limit) {
    load.sum = limit;                                   // дальше не копим: иначе после часа счёта пришлось бы час спать
    usage.greedy = true;
  }
  thread->silent = thread->silent + 1;
  if ((usage.greedy && !thread->lowered) || (thread->service && thread->silent == hang_limit)) ask_stop(*thread->context, Attend);
}

static int greedy_level(const Thread& thread) {
  return !thread.lowered ? thread.level : thread.service ? busy_service_level : thread.generous || thread.level == sound_level ? program_level : busy_program_level;
}

// Поток вышел из программы по просьбе on_tick(). Приоритет он меняет себе сам: в прерывании это делать нельзя.
static void attend(Thread& thread) {
  __atomic_fetch_and(&thread.context->stop, ~Attend, __ATOMIC_SEQ_CST);
  if (thread.service && thread.silent >= hang_limit) {
    ESP_LOGE(tag, "[%s] stopped: %lu s in a loop without a single call, instruction 0x%08lx, called from 0x%08lx", thread.process->module->description.name,
             hang_limit / 1000, thread.context->pc(), thread.context->x[1]);
    Guard guard(kernel);
    thread.process->stop(OS_EXIT_HUNG, 0, 0, thread.context->pc());
    return;
  }
  if (thread.lowered || !thread.usage->greedy) return;
  thread.lowered = true;
  vTaskPrioritySet(nullptr, greedy_level(thread));
}
static void restore_level(Thread& thread) {
  Usage& usage = *thread.usage;
  const TickType_t now = xTaskGetTickCount();
  if (usage.load[0].left(now) || usage.load[1].left(now)) return;
  usage.greedy = false;
  thread.lowered = false;
  vTaskPrioritySet(nullptr, thread.level);
}

static void thread_main(void* argument) {
  Thread& thread = *static_cast<Thread*>(argument);
  vTaskSetThreadLocalStoragePointer(nullptr, own_cell, &thread);
  ulTaskNotifyTakeIndexed(signal, pdTRUE, portMAX_DELAY);  // ждём, пока add_thread() занесёт поток в таблицу
  while (!(thread.context->stop & Leave)) {
    const uint32_t cause = enter_user(thread.context);
    if (cause == StopRequested) {
      if (thread.context->stop & Attend) attend(thread);
    } else if (cause == SystemCall) {
      thread.context->pc() += 4;  // вернуться за команду ecall
      run_system_call(thread);
      thread.silent = 0;         // долго работать мог и драйвер: например, стирать flash. Это не зацикливание
      if (thread.lowered) restore_level(thread);
    } else if (!(cause == IllegalInstruction && enable_fpu(*thread.context)) && !stale_translation(thread, cause)) {
      if (cause == FetchFault || cause == FetchPageFault) psram_note_jump(thread.context->value);
      report_fault(thread, cause);
      Guard guard(kernel);
      thread.process->stop(OS_EXIT_FAULT, cause, thread.context->value, thread.context->pc());
    }
  }
  Thread* const self = &thread;
  xQueueSend(ended_threads, &self, portMAX_DELAY);
  for (;;) vTaskSuspend(nullptr);  // дальше задачу удалит уборщик: сама себя она убрала бы не сразу
}

int Process::add_thread(uint32_t entry, uint32_t argument, uint32_t stack_size, uint32_t priority, uint32_t end_word) {
  if (stack_size < page_size) stack_size = page_size;
  stack_size = stack_size + page_mask & ~page_mask;
  if (priority < 1 || priority > 10 || stack_size > 0x1000000) return OS_E_BAD_VALUE;
  const bool service = module->description.kind != OS_KIND_PROGRAM;
  const bool sound = priority > 8;
  Usage* const count = &usage[sound];
  if (!service && !kernel_has_room(thread_count)) return OS_E_NO_MEMORY;
  uint32_t stack;
  int result;
  do {
    stack = space.find_free(stack_size, stack_begin, stack_end);
    if (!stack) return OS_E_NO_MEMORY;
    result = space.map(stack, stack_size, Read | Write);
  } while (result == OS_E_EXISTS);  // место успел занять другой поток
  if (result != OS_OK) return result;
  Thread* thread = static_cast<Thread*>(heap_caps_calloc(1, sizeof(Thread), MALLOC_CAP_INTERNAL));
  if (thread && !(thread->context = static_cast<UserContext*>(heap_caps_calloc(1, sizeof(UserContext), MALLOC_CAP_SPIRAM)))) {
    heap_caps_free(thread);
    thread = nullptr;
  }
  if (thread) {
    thread->process = this;
    thread->usage = count;
    thread->stack = stack;
    thread->stack_size = stack_size;
    thread->end_word = end_word;
    thread->service = service;
    thread->generous = service || urgent;
    thread->sound = sound;
    thread->level = level_of(module->description.kind, priority);
    thread->lowered = count->greedy;
    thread->context->pc() = entry;
    thread->context->sp() = stack + stack_size;
    thread->context->a(0) = argument;
    thread->context->satp = space.satp();
    if (xTaskCreatePinnedToCoreWithCaps(thread_main, module->description.name, kernel_stack, thread, greedy_level(*thread), &thread->task,
                                        sound ? sound_core : tskNO_AFFINITY, MALLOC_CAP_SPIRAM) == pdPASS) {
      kernel.lock();
      result = stopping ? OS_E_STOPPED : thread_count == thread_limit ? OS_E_FULL : OS_OK;
      if (result == OS_OK) {
        thread->next = threads;
        threads = thread;
        ++thread_count;
        xTaskNotifyGiveIndexed(thread->task, signal);
      }
      kernel.unlock();
      if (result == OS_OK) return OS_OK;
      vTaskDeleteWithCaps(thread->task);  // задача ещё спит в самом начале
    } else {
      result = OS_E_NO_MEMORY;
    }
    heap_caps_free(thread->context);
    heap_caps_free(thread);
  }
  space.unmap(stack, stack_size);
  return thread ? result : OS_E_NO_MEMORY;
}

void Process::stop(uint32_t reason, int code, uint32_t address, uint32_t pc) {
  if (stopping) return;
  exit = {reason, code, address, pc};
  stopping = true;
  for (Thread* thread = threads; thread; thread = thread->next) {
    ask_stop(*thread->context, Leave);                         // в программу больше не войдёт
    if (thread->waiter) thread->waiter->wake(Waiter::Stopped);  // а если спит в ядре — проснётся
  }
}

// ---- Запуск ----

Process* program_after(uint32_t id) {
  Process* found = nullptr;
  for (Process* p = programs; p; p = p->next) if (p->id > id && (!found || p->id < found->id)) found = p;
  return found;
}
static void forget_program(const Process* process) {
  for (Process** link = &programs; *link; link = &(*link)->next) if (*link == process) { *link = process->next; return; }
}

int Process::start(Module* module, const Memory& image, const Memory& arguments, Process** result, bool urgent) {
  const Description& description = module->description;
  const bool program = description.kind == OS_KIND_PROGRAM;
  if (program && !kernel_has_room()) return OS_E_NO_MEMORY;
  Process* const process = make<Process>(true);  // в PSRAM: одни таблицы ручек и вызовов — 2,5 КБ
  if (!process) return OS_E_NO_MEMORY;
  process->usage = static_cast<Usage*>(heap_caps_calloc(2, sizeof(Usage), MALLOC_CAP_INTERNAL));
  if (!process->usage) { destroy(process); return OS_E_NO_MEMORY; }
  process->module = module;
  process->urgent = urgent;
  // Запас служб программам не достаётся: любая служба сможет перезапуститься и тогда, когда программы заняли всё, что могли.
  int status = process->space.begin(description.memory / page_size, program ? service_pages : 0) ? OS_OK : OS_E_NO_MEMORY;
  uint32_t entry = 0;
  if (status == OS_OK) status = elf_load_program(image, process->space, &entry);
  if (status == OS_OK && arguments.size) {
    process->arguments = static_cast<char*>(heap_caps_malloc(arguments.size, MALLOC_CAP_SPIRAM));
    process->arguments_size = arguments.size;
    if (!process->arguments) status = OS_E_NO_MEMORY;
    else if (copy(kernel_memory(process->arguments, arguments.size), 0, arguments, 0, arguments.size) != Copied) status = OS_E_BAD_ADDRESS;
  }
  if (status == OS_OK) {
    kernel.lock();
    process->id = next_process++;
    process->started_at = esp_timer_get_time();
    if (!module->listed) { process->next = programs; programs = process; }
    module->process = process;
    ++module->starts;
    process->watchers = result ? 1 : 0;
    kernel.unlock();
    status = process->add_thread(entry, 0, description.stack, description.priority, 0);
    if (status != OS_OK) {
      kernel.lock();
      module->process = nullptr;
      forget_program(process);
      process->module = nullptr;  // описание сейчас удалит тот, кто запускал
      kernel.unlock();
    }
  }
  if (status != OS_OK) {
    process->space.~AddressSpace();
    new (&process->space) AddressSpace;
    heap_caps_free(process->arguments);
    process->arguments = nullptr;
    kernel.lock();
    // Программа уже стояла в списке, и служба programs могла успеть взять на неё ручку: для неё это программа, которая сразу кончилась.
    if (result && process->watchers) --process->watchers;
    process->exit.reason = OS_EXIT_KILLED;
    process->finished = true;
    process->ended.wake_all();
    if (process->parent) process->parent->children.wake_all();
    if (!process->watchers) destroy(process);
    kernel.unlock();
    return status;
  }
  if (result) *result = process;
  return OS_OK;
}

// ---- Ручки ----

int Process::add_handle(Handle::Type type, void* object) {
  const int limit = module->description.kind == OS_KIND_PROGRAM ? program_handle_limit : handle_limit;
  for (int i = 0; i < limit; ++i) {
    if (handles[i].type == Handle::Empty) {
      handles[i] = {type, object};
      if (handle_top <= i) handle_top = i + 1;
      return i + 1;
    }
  }
  return OS_E_FULL;
}

void* Process::find(int handle, Handle::Type type) const {
  if (handle < 1 || handle > handle_top || handles[handle - 1].type != type) return nullptr;
  return handles[handle - 1].object;
}

int Process::close(int handle) {
  kernel.lock();
  if (handle < 1 || handle > handle_top || handles[handle - 1].type == Handle::Empty) { kernel.unlock(); return OS_E_BAD_HANDLE; }
  const Handle old = handles[handle - 1];
  handles[handle - 1] = {};
  while (handle_top && handles[handle_top - 1].type == Handle::Empty) --handle_top;
  if (old.type == Handle::ToPort) {
    kernel.unlock();
    session_close(static_cast<Session*>(old.object));  // может вызвать драйвер, поэтому без замка
    return OS_OK;
  }
  if (old.type == Handle::OfProcess) {
    Process* const child = static_cast<Process*>(old.object);
    if (child->parent == this) child->parent = nullptr;
    process_release(child);
  }
  if (old.type == Handle::Receive) {
    Port* const port = static_cast<Port*>(old.object);
    if (port->name[0]) { port->receiving = false; port_server_lost(port, Port::Idle); }
    else port_delete(port);
  }
  kernel.unlock();
  return OS_OK;
}

void process_release(Process* process) {
  if (--process->watchers == 0 && process->finished) destroy(process);
}

// ---- Уборка ----

// Потоков больше нет: вернуть всё, чем владел процесс.
static void clean_up(Process* process) {
  Module* const module = process->module;
  kernel.lock();
  // Принятые, но не отвеченные вызовы: ответа уже не будет.
  for (auto& token : process->tokens) {
    if (!token.call) continue;
    token.call->session->told = true;
    call_finish(token.call, OS_E_RESTARTED);
  }
  // Порты интерфейсов закрываются под тем же замком: port_server_lost() вернёт и те вызовы знакомых клиентов, что ещё ждали в очереди, — иначе они
  // достались бы новой службе с номерами, которых она не знает. Вызовы новых клиентов останутся в очереди, и их выполнит перезапущенная служба.
  for (int i = 0; i < process->handle_top; ++i) {
    Handle& handle = process->handles[i];
    if (handle.type != Handle::Receive) continue;
    Port* const port = static_cast<Port*>(handle.object);
    if (!port->name[0]) continue;
    handle = {};
    port->receiving = false;
    port_server_lost(port, Port::Idle);
  }
  kernel.unlock();
  for (int handle = 1; handle <= process->handle_top; ++handle) process->close(handle);
  process->space.~AddressSpace();
  new (&process->space) AddressSpace;
  heap_caps_free(process->arguments);
  process->arguments = nullptr;
  if (process->exit.reason == OS_EXIT_NORMAL) ESP_LOGI(tag, "[%s] finished, code %ld", module->description.name, process->exit.code);
  kernel.lock();
  forget_program(process);
  module->process = nullptr;
  module_process_ended(process);
  process->module = nullptr;
  process->finished = true;
  process->ended.wake_all();
  if (process->parent) process->parent->children.wake_all();
  if (!process->watchers) destroy(process);
  kernel.unlock();
  modules_changed();
}

// Стек ядра, которого потоку еле хватило, — ошибка ядра или драйвера: следующему может не хватить, и он испортит чужую память.
static void check_stack(const Thread& thread) {
  constexpr uint32_t least = 1024;
  const uint8_t* const edge = reinterpret_cast<const uint8_t*>(xTaskGetStackStart(thread.task));
  uint32_t left = 0;
  while (left < least && edge[left] == 0xA5 /* им FreeRTOS заполняет новый стек */) ++left;
  if (left < least) ESP_LOGE(tag, "[%s] kernel stack almost ran out: only %lu bytes were left", thread.process->module->description.name, left);
}

static void reaper(void*) {
  for (;;) {
    Thread* thread;
    xQueueReceive(ended_threads, &thread, portMAX_DELAY);
    while (eTaskGetState(thread->task) != eSuspended) vTaskDelay(1);
    Process* const process = thread->process;
    check_stack(*thread);
    process->space.unmap(thread->stack, thread->stack_size);
    kernel.lock();
    for (Thread** link = &process->threads; *link; link = &(*link)->next) {
      if (*link == thread) { *link = thread->next; break; }
    }
    if (thread->end_word) {  // сообщить ждущим, что поток кончился
      const Pin pin(&process->space);
      uint32_t* const word = reinterpret_cast<uint32_t*>(process->space.locate(thread->end_word, Write));
      if (word) *word = 0;
      for (WordWaiter* waiter = process->words; waiter; waiter = waiter->next) {
        if (waiter->address == thread->end_word) { waiter->woken = true; waiter->queue.wake_all(); }
      }
    }
    const bool last = --process->thread_count == 0;
    if (last) process->stopping = true;  // последний поток ушёл через OS_SYS_THREAD_EXIT
    kernel.unlock();
    vTaskDeleteWithCaps(thread->task);   // только теперь: пока поток в списке, его задачу смотрит module_info()
    heap_caps_free(thread->context);
    heap_caps_free(thread);
    if (last) clean_up(process);
  }
}

int processor_load(uint32_t index, os_load* row) {
  const auto of_kernel = [row](const char* name, const volatile uint32_t* ticks) {
    strlcpy(row->name, name, sizeof row->name);
    row->busy = ticks[0] + ticks[1];
    return static_cast<int>(OS_OK);
  };
  if (index == 0) return of_kernel("idle", idle_ticks);
  if (index == 1) return of_kernel("kernel", kernel_ticks);
  const Process* process = nullptr;
  uint32_t left = index - 2;
  for (uint32_t at = 0; const Module* const module = module_at(at); ++at) {
    if (module->process && left-- == 0) { process = module->process; break; }
  }
  for (const Process* p = process ? nullptr : programs; p; p = p->next) if (left-- == 0) { process = p; break; }
  if (!process) return OS_E_NOT_FOUND;
  memcpy(row->name, process->module->description.name, sizeof row->name);
  row->process = process->id;
  for (int kind = 0; kind < 2; ++kind) row->busy += process->usage[kind].busy[0] + process->usage[kind].busy[1];
  return OS_OK;
}

void processes_begin() {
  ended_threads = xQueueCreate(32, sizeof(Thread*));
  xTaskCreate(reaper, "reaper", 6144, nullptr, reaper_priority, nullptr);
  for (int core = 0; core < 2; ++core) idle_tasks[core] = xTaskGetIdleTaskHandleForCore(core);
  for (int core = 0; core < 2; ++core) ESP_ERROR_CHECK(esp_register_freertos_tick_hook_for_cpu(on_tick, core));
}

}  // namespace os
