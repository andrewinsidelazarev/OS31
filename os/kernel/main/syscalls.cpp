// Вызовы ядра из служб и программ.
//
// Каждый адрес от программы проходит через copy(): она ищет страницу в таблице именно этого процесса и
// проверяет право. Прямо по адресу программы ядро не ходит никогда.
#include <cstring>
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "journal.hpp"
#include "esp_random.h"
#include "esp_timer.h"
#include "module.hpp"
#include "process.hpp"

namespace os {

static const char* const tag = "os";

static Memory user(Process& process, uint32_t address, uint32_t size) { return {&process.space, address, size}; }

template <class T> static bool read(Process& process, uint32_t address, T& value) {
  return copy(kernel_memory(&value, sizeof value), 0, user(process, address, sizeof value), 0, sizeof value) == Copied;
}
template <class T> static bool write(Process& process, uint32_t address, const T& value) {
  return copy(user(process, address, sizeof value), 0, kernel_memory(&value, sizeof value), 0, sizeof value) == Copied;
}

struct Name {  // имя от программы: длина задана, нуля в конце может не быть
  char text[OS_NAME_SIZE] = {};
  int read(Process& process, uint32_t address, uint32_t size) {
    if (!size || size >= sizeof text) return OS_E_BAD_VALUE;
    return copy(kernel_memory(text, size), 0, user(process, address, size), 0, size) == Copied ? OS_OK : OS_E_BAD_ADDRESS;
  }
};

// Журнал один на всех, и поток строк от одного модуля утопил бы остальные. Двести строк подряд можно, дальше — по строке в 10 мс:
// ни одна не пропадает, просто пишущий ждёт.
static void wait_for_log(Process& process) {
  constexpr uint32_t together = 200, every = 10;
  WaitQueue nobody;
  Guard guard(kernel);
  for (;;) {
    const uint32_t passed = (xTaskGetTickCount() - process.log_time) / every;
    process.log_time += passed * every;
    process.log_lines = process.log_lines > passed ? process.log_lines - passed : 0;
    if (process.log_lines < together) { ++process.log_lines; return; }
    if (nobody.wait(Deadline(every)) == WaitQueue::Stopped) return;
  }
}

static int log_line(Process& process, uint32_t level, uint32_t address, uint32_t size) {
  char text[192];
  if (size > sizeof text - 1) size = sizeof text - 1;
  if (copy(kernel_memory(text, size), 0, user(process, address, size), 0, size) != Copied) return OS_E_BAD_ADDRESS;
  while (size && (text[size - 1] == '\n' || text[size - 1] == '\r')) --size;
  text[size] = 0;
  wait_for_log(process);
  const char* const name = process.module->description.name;
  switch (level) {
    case OS_LOG_ERROR: journal_line('E', name, text); break;
    case OS_LOG_WARNING: journal_line('W', name, text); break;
    case OS_LOG_DEBUG: if (CONFIG_LOG_DEFAULT_LEVEL >= ESP_LOG_DEBUG) journal_line('D', name, text); break;
    default: journal_line('I', name, text); break;
  }
  return OS_OK;
}

static int sleep(uint32_t ms) {
  WaitQueue nobody;
  Guard guard(kernel);
  nobody.wait(Deadline(ms));
  return OS_OK;
}

// ---- Память по просьбе ----
// Свободных страниц не хватило, но кто-то из программ, может быть, обещал отдать лишнее (OS_SYS_LEND): просим и пробуем снова, пока не
// выйдет срок. Не дождались — ближайшие секунды никого не спрашиваем: иначе песня, которая берёт память сотней кусков, ждала бы сто раз.
constexpr uint32_t lend_wait_ms = 1500, lend_step_ms = 20;
constexpr int64_t lend_rest_us = 3000000;
static int64_t lend_quiet_until;  // под замком

static bool ask_lenders(const Process& process, uint32_t bytes) {
  Guard guard(kernel);
  if (esp_timer_get_time() < lend_quiet_until) return false;
  const uint32_t arg[4] = {bytes};
  bool asked = false;
  uint32_t id = 0;
  while (const Process* const one = program_after(id)) {
    id = one->id;
    if (one == &process || one->stopping || !one->lend_port) continue;
    Port* const port = static_cast<Port*>(one->find(one->lend_port, Handle::Receive));
    if (port && port_tell(port, one->lend_code, arg) != OS_E_STOPPED) asked = true;  // очередь полна — значит, просьба там уже есть
  }
  return asked;
}

// take берёт память и отвечает, вышло ли.
template <class Take> static int take_or_ask(Process& process, uint32_t bytes, Take take) {
  int result = take();
  if (result != OS_E_NO_MEMORY || process.space.over_limit(bytes) || !ask_lenders(process, bytes)) return result;
  for (uint32_t waited = 0; waited < lend_wait_ms && !process.stopping; waited += lend_step_ms) {
    sleep(lend_step_ms);
    if ((result = take()) != OS_E_NO_MEMORY) return result;
  }
  Guard guard(kernel);
  lend_quiet_until = esp_timer_get_time() + lend_rest_us;
  return result;
}

static int lend(Process& process, int handle, uint32_t code) {
  if (process.module->description.kind != OS_KIND_PROGRAM) return OS_E_DENIED;  // службы доли не касаются
  if (code == OS_CODE_DISCONNECT) return OS_E_BAD_VALUE;
  Guard guard(kernel);
  if (!process.find(handle, Handle::Receive)) return OS_E_BAD_HANDLE;
  process.lend_port = handle;
  process.lend_code = code;
  process.space.lend();
  return OS_OK;
}

static int map_memory(Process& process, uint32_t bytes, uint32_t how) {
  if (!bytes || bytes > map_end - map_begin) return OS_E_BAD_VALUE;
  const auto take = [&process, bytes] {
    for (;;) {
      const uint32_t address = process.space.find_free(bytes, map_begin, map_end);
      if (!address) return static_cast<int>(OS_E_NO_MEMORY);
      const int result = process.space.map(address, bytes, Read | Write);
      if (result == OS_E_EXISTS) continue;  // место успел занять другой поток
      return result == OS_OK ? static_cast<int>(address) : result;
    }
  };
  return how & OS_MAP_NOW ? take() : take_or_ask(process, bytes, take);
}

static int unmap_memory(Process& process, uint32_t address, uint32_t bytes) {
  bytes = bytes + page_mask & ~page_mask;
  if (address < map_begin || address >= map_end || bytes > map_end - address || !process.space.owns(address, bytes)) return OS_E_BAD_VALUE;
  process.space.unmap(address, bytes);
  return OS_OK;
}

// ---- Слова, на которых спят потоки: из них библиотеки строят замки и условия ----

static int wait_word(Process& process, uint32_t address, uint32_t expected, uint32_t ms) {
  if (address & 3) return OS_E_BAD_VALUE;
  const Deadline deadline(ms);
  Guard guard(kernel);
  // Слово сравнивается под замком ядра, и будят тоже под ним: разбудить «между проверкой и сном» нельзя.
  {
    const Pin pin(&process.space);
    const uint32_t* const word = reinterpret_cast<const uint32_t*>(process.space.locate(address, Read));
    if (!word) return OS_E_BAD_ADDRESS;
    if (__atomic_load_n(word, __ATOMIC_SEQ_CST) != expected) return OS_E_CHANGED;
  }
  WordWaiter me = {process.words, address, {}, false};
  process.words = &me;
  WaitQueue::Result result = WaitQueue::Woken;
  while (!me.woken && result == WaitQueue::Woken) result = me.queue.wait(deadline);
  for (WordWaiter** link = &process.words; *link; link = &(*link)->next) {
    if (*link == &me) { *link = me.next; break; }
  }
  return me.woken ? OS_OK : result == WaitQueue::TimedOut ? OS_E_TIMEOUT : OS_E_STOPPED;
}

static int wake_word(Process& process, uint32_t address, uint32_t count) {
  Guard guard(kernel);
  uint32_t woken = 0;
  while (woken < count) {
    // Новые ждущие встают в начало списка, поэтому будим последнего: он ждёт дольше всех.
    WordWaiter* oldest = nullptr;
    for (WordWaiter* waiter = process.words; waiter; waiter = waiter->next) if (waiter->address == address && !waiter->woken) oldest = waiter;
    if (!oldest) break;
    oldest->woken = true;
    oldest->queue.wake_all();
    ++woken;
  }
  return woken;
}

// ---- Службы ----

static int open(Process& process, uint32_t name_address, uint32_t name_size) {
  Name name;
  const int read = name.read(process, name_address, name_size);
  if (read != OS_OK) return read;
  // Чего нет в описании модуля, того он и не откроет: права видны до запуска, а не посреди работы.
  if (!process.module->description.may_open(name.text)) return OS_E_DENIED;
  Guard guard(kernel);
  Port* const port = find_port(name.text);
  if (!port) return OS_E_ABSENT;
  // Драйвер работает с правами ядра, прямо в потоке клиента. Службам он нужен, а программа зовёт службу: та проверит, что просят.
  if (process.module->description.kind == OS_KIND_PROGRAM && !port->for_programs) return OS_E_DENIED;
  if (port->state == Port::Failed) return OS_E_STOPPED;
  Session* const session = session_open(port, process);
  if (!session) return OS_E_NO_MEMORY;
  const int handle = process.add_handle(Handle::ToPort, session);
  if (handle < 0) {
    port->sessions = session->next;
    destroy(session);
  } else {
    module_needed(port);
  }
  return handle;
}

static int call(Process& process, int handle, uint32_t address) {
  os_call request;
  if (!read(process, address, request)) return OS_E_BAD_ADDRESS;
  Call call;
  call.code = request.code;
  memcpy(call.arg, request.arg, sizeof call.arg);
  call.in = user(process, reinterpret_cast<uint32_t>(request.in), request.in ? request.in_size : 0);
  call.out = user(process, reinterpret_cast<uint32_t>(request.out), request.out ? request.out_size : 0);
  if (request.code == OS_CODE_DISCONNECT) return OS_E_BAD_VALUE;  // об уходе клиента говорит только ядро
  int status;
  {
    Guard guard(kernel);
    Session* const session = static_cast<Session*>(process.find(handle, Handle::ToPort));
    if (!session) return OS_E_BAD_HANDLE;
    if (request.pass) {
      Port* const mine = static_cast<Port*>(process.find(request.pass, Handle::Receive));
      if (!mine) return OS_E_BAD_HANDLE;
      call.passed = session_open(mine, process);
      if (!call.passed) return OS_E_NO_MEMORY;
    }
    ++session->users;  // ручку может закрыть другой поток посреди вызова
    status = port_call(session, call, request.timeout_ms);
    if (call.passed) session_release(call.passed);  // служба порт не взяла
    session_release(session);
  }
  memcpy(request.ret, call.ret, sizeof request.ret);
  request.out_done = call.out_done;
  if (!write(process, address, request)) return OS_E_BAD_ADDRESS;
  return status;
}

static int post(Process& process, int handle, uint32_t code, uint32_t arg_address) {
  uint32_t arg[4] = {};
  if (arg_address && !read(process, arg_address, arg)) return OS_E_BAD_ADDRESS;
  if (code == OS_CODE_DISCONNECT) return OS_E_BAD_VALUE;  // об уходе клиента говорит только ядро
  Session* session;
  {
    Guard guard(kernel);
    session = static_cast<Session*>(process.find(handle, Handle::ToPort));
    if (!session) return OS_E_BAD_HANDLE;
    ++session->users;
  }
  const int status = port_post(session, code, arg);
  session_close(session);
  return status;
}

static int serve(Process& process, uint32_t name_address, uint32_t name_size) {
  Name name;
  const int read = name.read(process, name_address, name_size);
  if (read != OS_OK) return read;
  Guard guard(kernel);
  Port* const port = find_port(name.text);
  if (!port || port->module != process.module || !process.module->listed) return OS_E_DENIED;  // интерфейса нет в её описании
  if (port->receiving) return OS_E_EXISTS;
  const int handle = process.add_handle(Handle::Receive, port);
  if (handle < 0) return handle;
  port->receiving = true;
  port->owner = &process;
  port->state = Port::Ready;
  process.module->served = true;
  port->ready.wake_all();
  modules_changed();  // кто-то мог ждать именно этого интерфейса
  return handle;
}

static int new_port(Process& process) {
  Guard guard(kernel);
  Port* const port = make<Port>(process.module->description.kind == OS_KIND_PROGRAM);
  if (!port) return OS_E_NO_MEMORY;
  const int handle = process.add_handle(Handle::Receive, port);
  if (handle < 0) { destroy(port); return handle; }
  port->receiving = true;
  port->owner = &process;
  port->state = Port::Ready;
  return handle;
}

static int receive(Process& process, int handle, uint32_t request_address, uint32_t buffer, uint32_t size, uint32_t ms) {
  os_request request = {};
  const int status = port_receive(process, handle, request, user(process, buffer, size), ms);
  if (status != OS_OK) return status;
  return write(process, request_address, request) ? OS_OK : OS_E_BAD_ADDRESS;
}

static int right(Process& process, uint32_t token, uint32_t name_address, uint32_t name_size) {
  Name name;
  const int read = name.read(process, name_address, name_size);
  if (read != OS_OK) return read;
  Guard guard(kernel);
  const uint32_t slot = (token & 0xFF) - 1;
  if (slot >= Process::token_limit || !process.tokens[slot].call || process.tokens[slot].call->token != token) return OS_E_BAD_HANDLE;
  const Module* const client = process.tokens[slot].call->session->client;
  return client && client->allowed(name.text);
}

// ---- Процессы ----

// Права, которые запускающий даёт программе. Дать можно только то, что есть у самого: иначе программа с одним лишь правом spawn
// запустила бы другую, которой можно всё.
static int read_grant(Process& process, const os_launch& launch, char (&granted)[sizeof(Module::granted)]) {
  if (launch.rights_size >= sizeof granted) return OS_E_TOO_BIG;
  const uint32_t from = reinterpret_cast<uint32_t>(launch.rights);
  if (copy(kernel_memory(granted, launch.rights_size), 0, user(process, from, launch.rights_size), 0, launch.rights_size) != Copied) return OS_E_BAD_ADDRESS;
  granted[launch.rights_size] = 0;
  char words[sizeof granted];
  strcpy(words, granted);
  char* rest = words;
  while (const char* const word = strsep(&rest, " ")) if (*word && !process.module->allowed(word)) return OS_E_DENIED;
  return OS_OK;
}

// Место приложения на дисках. Назвать его может только служба: по нему files открывает приложению его папки.
static int read_place(Process& process, const os_launch& launch, Module* module) {
  if (!launch.place || !launch.place_size) return OS_OK;
  if (process.module->description.kind != OS_KIND_SERVICE) return OS_E_DENIED;
  if (launch.place_size > OS_PLACE_SIZE) return OS_E_TOO_BIG;
  module->place = static_cast<char*>(heap_caps_malloc(launch.place_size, MALLOC_CAP_SPIRAM));
  if (!module->place) return OS_E_NO_MEMORY;
  module->place_size = launch.place_size;
  const Memory from = user(process, reinterpret_cast<uint32_t>(launch.place), launch.place_size);
  return copy(kernel_memory(module->place, launch.place_size), 0, from, 0, launch.place_size) == Copied ? OS_OK : OS_E_BAD_ADDRESS;
}

static int spawn(Process& process, uint32_t image, uint32_t size, uint32_t arguments, uint32_t arguments_size, uint32_t launch_address) {
  if (!process.module->allowed("spawn")) return OS_E_DENIED;
  if (arguments_size > 4096) return OS_E_TOO_BIG;
  os_launch launch = {};
  if (launch_address && !read(process, launch_address, launch)) return OS_E_BAD_ADDRESS;
  if (launch_address && launch.size < sizeof launch) return OS_E_BAD_VALUE;
  if (launch.flags & ~(OS_LAUNCH_URGENT | OS_LAUNCH_ALONE)) return OS_E_BAD_VALUE;
  if (launch.flags && process.module->description.kind == OS_KIND_PROGRAM) return OS_E_DENIED;
  char granted[sizeof(Module::granted)] = {};
  const int good = read_grant(process, launch, granted);
  if (good != OS_OK) return good;
  if (!kernel_has_room()) return OS_E_NO_MEMORY;
  const Memory file = user(process, image, size);
  const char* error = nullptr;
  Module* module = nullptr;
  const int parsed = module_from_file(file, false, &module, &error);
  if (parsed != OS_OK) {
    ESP_LOGW(tag, "program not started: %s", error);
    return parsed;
  }
  memcpy(module->granted, granted, sizeof granted);
  int status = module->description.kind == OS_KIND_PROGRAM ? OS_OK : OS_E_DENIED;  // драйверы и службы ставит только сама ОС
  if (status == OS_OK) {
    Guard guard(kernel);
    // По имени служба узнаёт клиента: settings отдаёт модулю wifi пароли сетей. Чужим именем программа назваться не может.
    if (name_is_taken(module->description.name)) status = OS_E_EXISTS;
    else if (launch.flags & OS_LAUNCH_ALONE && needs_others(module->description, process.module)) status = OS_E_DENIED;
  }
  if (status == OS_OK) {
    kernel.lock();
    const Need* const need = missing_need(module->description);
    kernel.unlock();
    if (need) {
      // Самое длинное имя с пятизначной версией не поместится: конец версии тогда отрезан, а имя цело.
      if (snprintf(launch.missing, sizeof launch.missing, "%s %u.%u", need->name, need->major, need->minor) < 0) *launch.missing = 0;
      ESP_LOGW(tag, "[%s] not started: this OS has no %s", module->description.name, launch.missing);
      status = OS_E_ABSENT;
      if (launch_address && !write(process, launch_address, launch)) status = OS_E_BAD_ADDRESS;
    }
  }
  if (status == OS_OK) status = read_place(process, launch, module);
  Process* child = nullptr;
  // Места новой программе нет — просим его у тех, кто обещал отдать. Просим от имени запускающего: сама она ещё не существует.
  if (status == OS_OK) {
    status = take_or_ask(process, size, [&] { return Process::start(module, file, user(process, arguments, arguments_size), &child, launch.flags & OS_LAUNCH_URGENT); });
  }
  if (status != OS_OK) {
    module_delete(module);
    return status;
  }
  launch.process = child->id;             // ручки ещё нет, но сам объект цел: start() уже посчитал её
  const bool told = !launch_address || write(process, launch_address, launch);
  Guard guard(kernel);
  const int handle = told ? process.add_handle(Handle::OfProcess, child) : static_cast<int>(OS_E_BAD_ADDRESS);
  if (handle < 0) {
    child->stop(OS_EXIT_KILLED, 0);
    process_release(child);
    return handle;
  }
  child->parent = &process;
  return handle;
}

// Дождаться конца любой из своих программ. Возвращает её ручку.
static int wait_any(Process& process, uint32_t address, const Deadline& deadline) {
  os_exit exit;
  int handle = 0;
  {
    Guard guard(kernel);
    for (WaitQueue::Result result = WaitQueue::Woken; ; result = process.children.wait(deadline)) {
      for (int i = 0; i < process.handle_top && !handle; ++i) {
        const Handle& h = process.handles[i];
        if (h.type != Handle::OfProcess || !static_cast<Process*>(h.object)->finished) continue;
        exit = static_cast<Process*>(h.object)->exit;
        handle = i + 1;
      }
      if (handle) break;
      if (result != WaitQueue::Woken) return result == WaitQueue::TimedOut ? OS_E_TIMEOUT : OS_E_STOPPED;
    }
  }
  return !address || write(process, address, exit) ? handle : static_cast<int>(OS_E_BAD_ADDRESS);
}

static int wait_process(Process& process, int handle, uint32_t address, uint32_t ms) {
  const Deadline deadline(ms);
  if (!handle) return wait_any(process, address, deadline);
  os_exit exit;
  {
    Guard guard(kernel);
    Process* const child = static_cast<Process*>(process.find(handle, Handle::OfProcess));
    if (!child) return OS_E_BAD_HANDLE;
    ++child->watchers;  // ручку может закрыть другой поток, а процесс нужен нам до конца ожидания
    WaitQueue::Result result = WaitQueue::Woken;
    while (!child->finished && result == WaitQueue::Woken) result = child->ended.wait(deadline);
    const bool finished = child->finished;
    exit = child->exit;
    process_release(child);
    if (!finished) return result == WaitQueue::TimedOut ? OS_E_TIMEOUT : OS_E_STOPPED;
  }
  return !address || write(process, address, exit) ? OS_OK : OS_E_BAD_ADDRESS;
}

static int kill(Process& process, int handle) {
  Guard guard(kernel);
  Process* const child = static_cast<Process*>(process.find(handle, Handle::OfProcess));
  if (!child) return OS_E_BAD_HANDLE;
  child->stop(OS_EXIT_KILLED, 0);
  return OS_OK;
}

static int take_program(Process& process, uint32_t id) {
  if (!process.module->allowed("spawn") || process.module->description.kind != OS_KIND_SERVICE) return OS_E_DENIED;
  Guard guard(kernel);
  Process* const child = id ? program_after(id - 1) : nullptr;
  if (!child || child->id != id) return OS_E_NOT_FOUND;
  for (int i = 0; i < process.handle_top; ++i) if (process.handles[i].type == Handle::OfProcess && process.handles[i].object == child) return i + 1;
  const int handle = process.add_handle(Handle::OfProcess, child);
  if (handle < 0) return handle;
  ++child->watchers;
  if (!child->parent) child->parent = &process;
  return handle;
}

// Место приложения — в память процесса. Под замком ядра писать туда нельзя: страницу, может быть, ещё надо дождаться. А без него
// приложение может кончиться вместе со своим местом. Поэтому сначала копия.
class PlaceCopy {
 public:
  PlaceCopy() : text_(static_cast<char*>(heap_caps_malloc(OS_PLACE_SIZE, MALLOC_CAP_SPIRAM))) {}
  ~PlaceCopy() { heap_caps_free(text_); }
  PlaceCopy(const PlaceCopy&) = delete;
  bool good() const { return text_; }
  void take(const Module* module) {               // под замком
    size_ = module ? module->place_size : 0;
    if (size_) memcpy(text_, module->place, size_);
  }
  int give(Process& process, uint32_t address, uint32_t room) const {
    const uint32_t bytes = size_ < room ? size_ : room;
    return copy(user(process, address, bytes), 0, kernel_memory(text_, bytes), 0, bytes) == Copied ? static_cast<int>(size_) : static_cast<int>(OS_E_BAD_ADDRESS);
  }
 private:
  char* const text_;
  uint32_t size_ = 0;
};

static int program_info(Process& process, uint32_t after, uint32_t address, uint32_t place_address, uint32_t place_room) {
  if (!process.module->allowed("spawn")) return OS_E_DENIED;
  PlaceCopy place;
  if (!place.good()) return OS_E_NO_MEMORY;
  os_program_info info = {};
  {
    Guard guard(kernel);
    Process* const program = program_after(after);
    if (!program) return OS_E_NOT_FOUND;
    const Module& module = *program->module;
    info = {program->id, module.description.version, program->space.used(), static_cast<uint32_t>(program->thread_count),
            static_cast<uint32_t>((esp_timer_get_time() - program->started_at) / 1000000), {}};
    memcpy(info.name, module.description.name, sizeof info.name);
    place.take(&module);
  }
  return write(process, address, info) ? place.give(process, place_address, place_room) : static_cast<int>(OS_E_BAD_ADDRESS);
}

// Где лежит приложение, которое прислало этот вызов; вызов 0 — сам спросивший.
static int place_of(Process& process, uint32_t token, uint32_t address, uint32_t room) {
  PlaceCopy place;
  if (!place.good()) return OS_E_NO_MEMORY;
  {
    Guard guard(kernel);
    const Module* module = process.module;
    if (token) {
      const uint32_t slot = (token & 0xFF) - 1;
      if (slot >= Process::token_limit || !process.tokens[slot].call || process.tokens[slot].call->token != token) return OS_E_BAD_HANDLE;
      module = process.tokens[slot].call->session->client;
    }
    place.take(module);
  }
  return place.give(process, address, room);
}

static int module_info(Process& process, uint32_t index, uint32_t address) {
  os_module_info info = {};
  {
    Guard guard(kernel);
    const Module* const module = module_at(index);
    if (!module) return OS_E_NOT_FOUND;
    memcpy(info.name, module->description.name, sizeof info.name);
    info.kind = module->description.kind;
    info.version = module->description.version;
    info.state = module->state;
    info.starts = module->starts;
    if (module->process) {
      info.pages = module->process->space.used();
      info.threads = module->process->thread_count;
    }
  }
  // Запас стека — сколько байтов с его дальнего края ещё не тронуто. Больше килобайта не считаем и на каждый поток берём замок
  // заново: стек в PSRAM, а замок ядра держит прерывания.
  for (uint32_t number = 0; ; ++number) {
    Guard guard(kernel);
    const Module* const module = module_at(index);
    const Thread* thread = module->process ? module->process->threads : nullptr;
    for (uint32_t i = 0; thread && i < number; ++i) thread = thread->next;
    if (!thread) break;
    const uint8_t* const edge = reinterpret_cast<const uint8_t*>(xTaskGetStackStart(thread->task));
    uint32_t left = 0;
    while (left < 1024 && edge[left] == 0xA5 /* им FreeRTOS заполняет новый стек */) ++left;
    if (!info.stack_left || left < info.stack_left) info.stack_left = left;
  }
  return write(process, address, info) ? OS_OK : OS_E_BAD_ADDRESS;
}

static int load_info(Process& process, uint32_t index, uint32_t address) {
  os_load row = {};
  {
    Guard guard(kernel);
    if (!process.module->listed) return OS_E_DENIED;
    const int status = processor_load(index, &row);
    if (status != OS_OK) return status;
  }
  return write(process, address, row) ? OS_OK : OS_E_BAD_ADDRESS;
}

static int memory_info(Process& process, uint32_t address) {
  const os_memory_info info = {page_size, pages.total(), process.space.left(), heap_caps_get_free_size(MALLOC_CAP_SPIRAM),
                               internal_free()};
  return write(process, address, info) ? OS_OK : OS_E_BAD_ADDRESS;
}

// Источник — шум: генератор чипа собирает его с радио и с дрожания тактовых генераторов.
static int random_bytes(Process& process, uint32_t address, uint32_t size) {
  uint8_t part[64];
  for (uint32_t done = 0; done < size; done += sizeof part) {
    const uint32_t bytes = size - done < sizeof part ? size - done : sizeof part;
    esp_fill_random(part, bytes);
    if (copy(user(process, address, size), done, kernel_memory(part, bytes), 0, bytes) != Copied) return OS_E_BAD_ADDRESS;
  }
  return OS_OK;
}

static int arguments(Process& process, uint32_t address, uint32_t size) {
  const uint32_t bytes = size < process.arguments_size ? size : process.arguments_size;
  if (copy(user(process, address, bytes), 0, kernel_memory(process.arguments, bytes), 0, bytes) != Copied) return OS_E_BAD_ADDRESS;
  return process.arguments_size;
}

static int stop_self(Process& process, int code) {
  Guard guard(kernel);
  process.stop(OS_EXIT_NORMAL, code);
  return OS_OK;
}

void run_system_call(Thread& thread) {
  UserContext& c = *thread.context;
  Process& p = *thread.process;
  const uint32_t a0 = c.a(0), a1 = c.a(1), a2 = c.a(2), a3 = c.a(3), a4 = c.a(4);
  int result = OS_E_BAD_CALL;
  switch (c.a(7)) {
    case OS_SYS_EXIT: result = stop_self(p, a0); break;
    case OS_SYS_LOG: result = log_line(p, a0, a1, a2); break;
    case OS_SYS_CLOCK: {
      const int64_t now = esp_timer_get_time();
      c.a(1) = now >> 32;
      result = static_cast<int>(now);
      break;
    }
    case OS_SYS_SLEEP: result = sleep(a0); break;
    case OS_SYS_MAP: result = map_memory(p, a0, a1); break;
    case OS_SYS_UNMAP: result = unmap_memory(p, a0, a1); break;
    case OS_SYS_THREAD: result = take_or_ask(p, a2, [&] { return p.add_thread(a0, a1, a2, a3, a4); }); break;
    case OS_SYS_THREAD_EXIT: ask_stop(c, Leave); result = OS_OK; break;
    case OS_SYS_WAIT_WORD: result = wait_word(p, a0, a1, a2); break;
    case OS_SYS_WAKE_WORD: result = wake_word(p, a0, a1); break;
    case OS_SYS_OPEN: result = open(p, a0, a1); break;
    case OS_SYS_CLOSE: result = p.close(a0); break;
    case OS_SYS_CALL: result = call(p, a0, a1); break;
    case OS_SYS_SERVE: result = serve(p, a0, a1); break;
    case OS_SYS_PORT: result = new_port(p); break;
    case OS_SYS_RECEIVE: result = receive(p, a0, a1, a2, a3, a4); break;
    case OS_SYS_FETCH: result = call_fetch(p, a0, a1, user(p, a2, a3)); break;
    case OS_SYS_STORE: result = call_store(p, a0, a1, user(p, a2, a3)); break;
    case OS_SYS_REPLY: {
      uint32_t ret[4];
      if (a2 && !read(p, a2, ret)) { result = OS_E_BAD_ADDRESS; break; }
      result = call_reply(p, a0, a1, a2 ? ret : nullptr, user(p, a3, a4));
      break;
    }
    case OS_SYS_POST: result = post(p, a0, a1, a2); break;
    case OS_SYS_RIGHT: result = right(p, a0, a1, a2); break;
    case OS_SYS_SPAWN: result = spawn(p, a0, a1, a2, a3, a4); break;
    case OS_SYS_WAIT: result = wait_process(p, a0, a1, a2); break;
    case OS_SYS_KILL: result = kill(p, a0); break;
    case OS_SYS_ARGUMENTS: result = arguments(p, a0, a1); break;
    case OS_SYS_MODULE: result = module_info(p, a0, a1); break;
    case OS_SYS_MEMORY: result = memory_info(p, a0); break;
    case OS_SYS_RANDOM: result = random_bytes(p, a0, a1); break;
    case OS_SYS_PLACE: result = place_of(p, a0, a1, a2); break;
    case OS_SYS_PROGRAM: result = program_info(p, a0, a1, a2, a3); break;
    case OS_SYS_TAKE: result = take_program(p, a0); break;
    case OS_SYS_LOAD: result = load_info(p, a0, a1); break;
    case OS_SYS_LEND: result = lend(p, a0, a1); break;
  }
  c.a(0) = result;
}

}  // namespace os
