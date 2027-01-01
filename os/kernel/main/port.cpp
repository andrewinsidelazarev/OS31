#include "port.hpp"
#include <cstring>
#include <new>
#include "module.hpp"
#include "process.hpp"

namespace os {

static uint32_t next_session = 1;

Session* session_open(Port* port, const Process& client) {
  const Description& description = client.module->description;
  Session* const session = make<Session>(true);
  if (!session) return nullptr;
  session->port = port;
  session->id = next_session++;
  strlcpy(session->from, description.name, sizeof session->from);
  session->kind = description.kind;
  session->process = client.id;
  session->client = client.module;
  session->next = port->sessions;
  port->sessions = session;
  return session;
}

static void free_if_unused(Port* port) {
  if (port->name[0] || port->receiving || port->sessions) return;
  heap_caps_free(port->events);
  destroy(port);
}

static void fill_client(os_request& request, const Session& session) {
  request.client = session.id;
  request.process = session.process;
  request.kind = session.kind;
  memcpy(request.from, session.from, sizeof request.from);
}

void session_close(Session* session) {
  Guard guard(kernel);
  session_release(session);
}

void session_release(Session* session) {
  if (--session->users) return;
  Port* const port = session->port;
  for (Session** link = &port->sessions; *link; link = &(*link)->next) {
    if (*link == session) { *link = session->next; break; }
  }
  if (session->known && port->handler) {
    kernel.unlock();
    os_request request = {};
    request.code = OS_CODE_DISCONNECT;
    fill_client(request, *session);
    port->handler(port->context, &request, nullptr);
    destroy(session);
    kernel.lock();
    return;
  }
  if (session->known && port->owner) {  // служба узнает об уходе из следующего OS_SYS_RECEIVE
    session->next = port->left;
    port->left = session;
    port->owner->inbox.wake_all();
  } else {
    destroy(session);
    free_if_unused(port);
  }
}

// Вызов больше не занимает места у службы.
static void leave_server(Call* call) {
  Process* const server = call->server;
  server->tokens[(call->token & 0xFF) - 1].call = nullptr;
  --server->taken;
  if (!server->crowded) return;
  server->crowded = false;
  server->inbox.wake_all();                       // пусть посмотрит очередь снова: в ней ждут те, кому не хватило места
}

void call_finish(Call* call, int status) {
  if (call->state == Call::Taken) leave_server(call);
  call->status = status;
  call->state = Call::Done;
  call->changed.wake_all();
}

static void forget_sessions(Port* port) {
  while (port->left) {
    Session* const session = port->left;
    port->left = session->next;
    destroy(session);
  }
}

void port_server_lost(Port* port, Port::State next) {
  port->owner = nullptr;
  port->state = next;
  forget_sessions(port);
  for (Session* session = port->sessions; session; session = session->next) {
    if (session->known) { session->known = false; session->restarted = true; }
  }
  // Вызовы от клиентов, которых прежняя служба знала, могут опираться на её забытое состояние
  // (например, на номер открытого файла). Их возвращаем все, сколько бы потоков клиента ни ждало; остальные дождутся новой службы.
  for (Call** link = &port->calls; *link; ) {
    Call* const call = *link;
    if (call->session->restarted) {
      *link = call->next;
      call->session->told = true;
      call_finish(call, OS_E_RESTARTED);
    } else {
      link = &call->next;
    }
  }
  // Кто узнал о перезапуске из этих ответов или из ответа на принятый вызов, тому следующий вызов о нём уже не скажет.
  for (Session* session = port->sessions; session; session = session->next) {
    if (session->told) session->told = session->restarted = false;
  }
}

void port_fail(Port* port) {
  port->state = Port::Failed;
  port->owner = nullptr;
  forget_sessions(port);
  while (port->calls) {
    Call* const call = port->calls;
    port->calls = call->next;
    call_finish(call, OS_E_STOPPED);
  }
  port->ready.wake_all();
}

void port_delete(Port* port) {
  for (Session* session = port->sessions; session; session = session->next) session->client = nullptr;  // хозяина порта скоро не станет
  port->receiving = false;
  port_fail(port);
  free_if_unused(port);
}

static int call_driver(Port* port, Call& call) {
  os_request request = {};
  fill_client(request, *call.session);
  request.code = call.code;
  memcpy(request.arg, call.arg, sizeof request.arg);
  request.in_size = call.in.size;
  request.out_size = call.out.size;
  return port->handler(port->context, &request, reinterpret_cast<os_driver_call*>(&call));
}

int port_call(Session* session, Call& call, uint32_t timeout_ms) {
  const Deadline deadline(timeout_ms);
  Port* const port = session->port;
  call.session = session;
  while (port->state != Port::Ready) {  // служба ещё не запущена или перезапускается
    if (port->state == Port::Failed) return OS_E_STOPPED;
    module_needed(port);
    const auto woken = port->ready.wait(deadline);
    if (woken != WaitQueue::Woken) return woken == WaitQueue::TimedOut ? OS_E_TIMEOUT : OS_E_STOPPED;
  }
  if (session->restarted) {
    session->restarted = false;
    return OS_E_RESTARTED;
  }
  if (port->handler) {
    session->known = true;
    call.deadline = &deadline;
    kernel.unlock();
    const int status = call_driver(port, call);
    kernel.lock();
    return status;
  }
  Call** last = &port->calls;
  while (*last) last = &(*last)->next;
  *last = &call;
  port->owner->inbox.wake_all();
  while (call.state != Call::Done) {
    const auto woken = call.changed.wait(deadline);
    if (woken == WaitQueue::Woken || call.state == Call::Done) continue;
    // Время вышло или процесс снимают. Уйти можно, когда служба не трогает нашу память.
    while (call.copying) call.changed.wait(Deadline(OS_FOREVER), false);
    if (call.state == Call::Done) break;
    if (call.state == Call::Queued) {
      for (Call** link = &port->calls; *link; link = &(*link)->next) {
        if (*link == &call) { *link = call.next; break; }
      }
    } else {
      leave_server(&call);
    }
    return woken == WaitQueue::TimedOut ? OS_E_TIMEOUT : OS_E_STOPPED;
  }
  return call.status;
}

static int add_event(Port* port, uint32_t client, bool from_program, uint32_t code, const uint32_t arg[4]) {
  if (port->state == Port::Failed || !port->owner) return OS_E_STOPPED;
  if (port->event_count == Port::event_limit) return OS_E_FULL;
  if (from_program) {
    int theirs = 0;
    for (int i = 0; i < port->event_count; ++i) theirs += port->events[(port->event_first + i) % Port::event_limit].from_program;
    if (theirs >= Port::program_event_limit) return OS_E_FULL;
  }
  if (!port->events) port->events = static_cast<Event*>(heap_caps_malloc(Port::event_limit * sizeof(Event), MALLOC_CAP_SPIRAM));
  if (!port->events) return OS_E_NO_MEMORY;
  Event& event = port->events[(port->event_first + port->event_count++) % Port::event_limit];
  event.client = client;
  event.code = code;
  event.from_program = from_program;
  for (int i = 0; i < 4; ++i) event.arg[i] = arg ? arg[i] : 0;
  port->owner->inbox.wake_all();
  return OS_OK;
}
int port_post(Session* session, uint32_t code, const uint32_t arg[4]) {
  Guard guard(kernel);
  Port* const port = session->port;
  return add_event(port, session->id, port->name[0] && session->kind == OS_KIND_PROGRAM, code, arg);
}
int port_tell(Port* port, uint32_t code, const uint32_t arg[4]) { return add_event(port, 0, false, code, arg); }

// ---- Доли ----
// Мест для принятых вызовов у службы 240. Если их займёт один клиент вызовами, на которые долго нет ответа, остальных она не
// примет. Поэтому у каждого своя доля, а всем программам вместе — не всё. То же с портами, которые клиент отдаёт службе.
constexpr int calls_of_program = 16, calls_of_service = 32, calls_of_programs = 208;
constexpr int ports_of_programs = 128;     // из 256 ручек службы

// Кто сколько мест занял. Считать надо редко: пока занято меньше одной доли, лишнего нет ни у кого.
struct Shares {
  struct { const Module* client; int calls; } list[32];
  int count = 0, programs = 0;
  const Process& server;
  explicit Shares(const Process& process) : server(process) {
    for (const auto& token : server.tokens) {
      if (!token.call) continue;
      const Session& session = *token.call->session;
      programs += session.kind == OS_KIND_PROGRAM;
      int i = 0;
      while (i < count && list[i].client != session.client) ++i;
      if (i == count && count < 32) list[count++] = {session.client, 0};
      if (i < 32) ++list[i].calls;
    }
  }
  bool room_for(const Session& session) const {
    int own = 0, i = 0;
    while (i < count && list[i].client != session.client) ++i;
    if (i < count) own = list[i].calls;
    else if (count == 32) {  // клиентов больше, чем строк в списке: этого считаем отдельно
      for (const auto& token : server.tokens) own += token.call && token.call->session->client == session.client;
    }
    return session.kind == OS_KIND_PROGRAM ? own < calls_of_program && programs < calls_of_programs : own < calls_of_service;
  }
};

// Первый вызов в очереди, для которого есть место; nullptr — нет такого.
static Call** next_call(Process& server, Port& port) {
  if (!port.calls || server.taken < calls_of_program) return port.calls ? &port.calls : nullptr;
  if (server.taken < Process::token_limit) {
    const Shares shares(server);
    for (Call** link = &port.calls; *link; link = &(*link)->next) if (shares.room_for(*(*link)->session)) return link;
  }
  server.crowded = true;
  return nullptr;
}

static bool may_give(const Process& server, const Session& given) {
  if (given.kind != OS_KIND_PROGRAM) return true;
  int own = 0, programs = 0;
  for (int i = 0; i < server.handle_top; ++i) {
    const Handle& handle = server.handles[i];
    const Session* const session = static_cast<const Session*>(handle.object);
    if (handle.type != Handle::ToPort || session->kind != OS_KIND_PROGRAM) continue;
    ++programs;
    own += session->client == given.client;
  }
  return 3 * own + programs < ports_of_programs;  // держать можно не больше трети свободного (modules/common/fair.hpp)
}

int port_receive(Process& process, int handle, os_request& request, const Memory& buffer, uint32_t timeout_ms) {
  const Deadline deadline(timeout_ms);
  kernel.lock();
  for (;;) {
    Port* port = nullptr;
    Call** link = nullptr;
    for (int i = 0; i < process.handle_top && !port; ++i) {
      if (process.handles[i].type != Handle::Receive || (handle && handle != i + 1)) continue;
      Port* const candidate = static_cast<Port*>(process.handles[i].object);
      link = candidate->left || candidate->event_count ? nullptr : next_call(process, *candidate);
      if (link || candidate->left || candidate->event_count) { port = candidate; request.port = i + 1; }
    }
    if (!port) {
      if (handle && !process.find(handle, Handle::Receive)) { kernel.unlock(); return OS_E_BAD_HANDLE; }
      const auto woken = process.inbox.wait(deadline);
      if (woken == WaitQueue::Woken) continue;
      kernel.unlock();
      return woken == WaitQueue::TimedOut ? OS_E_TIMEOUT : OS_E_STOPPED;
    }
    if (port->event_count) {
      const Event& event = port->events[port->event_first];
      port->event_first = (port->event_first + 1) % Port::event_limit;
      --port->event_count;
      request.client = event.client;
      request.code = event.code;
      memcpy(request.arg, event.arg, sizeof request.arg);
      kernel.unlock();
      return OS_OK;
    }
    if (port->left) {  // после событий: ушедший мог послать их перед уходом
      Session* const session = port->left;
      port->left = session->next;
      kernel.unlock();
      request.code = OS_CODE_DISCONNECT;
      fill_client(request, *session);
      destroy(session);
      return OS_OK;
    }
    Call* const call = *link;
    *link = call->next;
    if (call->passed && !may_give(process, *call->passed)) { call_finish(call, OS_E_FULL); continue; }
    int slot = 0;
    while (process.tokens[slot].call) ++slot;     // место есть: это проверила next_call()
    ++process.taken;
    call->state = Call::Taken;
    call->server = &process;
    call->token = ++process.tokens[slot].serial << 8 | (slot + 1);
    process.tokens[slot].call = call;
    call->session->known = true;
    fill_client(request, *call->session);
    request.token = call->token;
    request.code = call->code;
    memcpy(request.arg, call->arg, sizeof request.arg);
    request.in_size = call->in.size;
    request.out_size = call->out.size;
    ++call->copying;
    kernel.unlock();
    const uint32_t bytes = call->in.size < buffer.size ? call->in.size : buffer.size;
    const CopyResult copied = copy(buffer, 0, call->in, 0, bytes);
    kernel.lock();
    if (--call->copying == 0) call->changed.wake_all();
    // Порт отдаём последним, когда данные вызова уже у службы. Иначе клиент с запретным адресом получил бы свою ошибку, а ручка осталась бы у службы, и
    // о ней она не узнала бы: сотня таких вызовов заняла бы все её места.
    int given = OS_OK;
    if (copied == Copied && call->passed) {
      given = process.add_handle(Handle::ToPort, call->passed);
      if (given > 0) {
        request.passed = given;
        call->passed->known = true;  // служба закроет порт или упадёт — его хозяин узнает: OS_CODE_DISCONNECT
        call->passed = nullptr;      // теперь связь принадлежит службе
      }
    }
    if (copied == Copied && given >= 0) { kernel.unlock(); return OS_OK; }
    // Клиент дал запретный адрес — ошибка ему, а служба ждёт следующего вызова. Запретный адрес у
    // самой службы — ошибка ей; клиенту вызов возвращаем, чтобы он не ждал вечно.
    call_finish(call, copied == Copied ? given : copied == BadSource ? OS_E_BAD_ADDRESS : OS_E_IO);
    if (copied == BadTarget) { kernel.unlock(); return OS_E_BAD_ADDRESS; }
    const int32_t port_number = request.port;
    request = {};
    request.port = port_number;
  }
}

// Взять вызов по номеру так, чтобы клиент не ушёл, пока мы работаем с его памятью. Под замком.
static Call* hold(Process& process, uint32_t token) {
  const uint32_t slot = (token & 0xFF) - 1;
  if (slot >= Process::token_limit) return nullptr;
  Call* const call = process.tokens[slot].call;
  if (!call || call->token != token) return nullptr;
  ++call->copying;
  return call;
}
static void let_go(Call* call) { if (--call->copying == 0) call->changed.wake_all(); }

static int transfer(Process& process, uint32_t token, uint32_t offset, const Memory& mine, bool store) {
  kernel.lock();
  Call* const call = hold(process, token);
  kernel.unlock();
  if (!call) return OS_E_BAD_HANDLE;
  const Memory& theirs = store ? call->out : call->in;
  uint32_t bytes = offset < theirs.size ? theirs.size - offset : 0;
  if (bytes > mine.size) bytes = mine.size;
  const CopyResult copied = store ? copy(theirs, offset, mine, 0, bytes) : copy(mine, 0, theirs, offset, bytes);
  Guard guard(kernel);
  let_go(call);
  if (copied == Copied) {
    if (store && offset + bytes > call->out_done) call->out_done = offset + bytes;
    return bytes;
  }
  if ((copied == BadTarget) != store) return OS_E_BAD_ADDRESS;  // ошиблась служба
  call_finish(call, OS_E_BAD_ADDRESS);                          // ошибся клиент
  return OS_E_STOPPED;
}

int call_fetch(Process& process, uint32_t token, uint32_t offset, const Memory& to) { return transfer(process, token, offset, to, false); }
int call_store(Process& process, uint32_t token, uint32_t offset, const Memory& from) { return transfer(process, token, offset, from, true); }

int call_reply(Process& process, uint32_t token, int status, const uint32_t ret[4], const Memory& data) {
  if (data.size) {
    const int stored = call_store(process, token, 0, data);
    if (stored < 0) return stored;
  }
  Guard guard(kernel);
  Call* const call = hold(process, token);
  if (!call) return OS_E_BAD_HANDLE;  // клиент не дождался и ушёл
  --call->copying;
  if (ret) memcpy(call->ret, ret, sizeof call->ret);
  call_finish(call, status);
  return OS_OK;
}

}  // namespace os

// ---- То же для драйверов ----

using namespace os;
static Call* call_of(os_driver_call* call) { return reinterpret_cast<Call*>(call); }

static int driver_transfer(Call* call, uint32_t offset, const Memory& mine, bool store) {
  const Memory& theirs = store ? call->out : call->in;
  uint32_t bytes = offset < theirs.size ? theirs.size - offset : 0;
  if (bytes > mine.size) bytes = mine.size;
  if ((store ? copy(theirs, offset, mine, 0, bytes) : copy(mine, 0, theirs, offset, bytes)) != Copied) return OS_E_BAD_ADDRESS;
  if (store && offset + bytes > call->out_done) call->out_done = offset + bytes;
  return bytes;
}

extern "C" int os_driver_fetch(os_driver_call* call, uint32_t offset, void* to, uint32_t size) {
  return driver_transfer(call_of(call), offset, kernel_memory(to, size), false);
}
extern "C" int os_driver_store(os_driver_call* call, uint32_t offset, const void* from, uint32_t size) {
  return driver_transfer(call_of(call), offset, kernel_memory(from, size), true);
}
extern "C" void os_driver_result(os_driver_call* call, uint32_t r0, uint32_t r1, uint32_t r2, uint32_t r3) {
  uint32_t* const ret = call_of(call)->ret;
  ret[0] = r0; ret[1] = r1; ret[2] = r2; ret[3] = r3;
}
extern "C" os_driver_port* os_driver_passed(os_driver_call* call) {
  Session* const session = call_of(call)->passed;
  call_of(call)->passed = nullptr;
  return reinterpret_cast<os_driver_port*>(session);
}
extern "C" int os_driver_post(os_driver_port* port, uint32_t code, const uint32_t arg[4]) {
  return port_post(reinterpret_cast<Session*>(port), code, arg);
}
extern "C" void os_driver_release(os_driver_port* port) { session_close(reinterpret_cast<Session*>(port)); }

struct os_driver_queue { WaitQueue sleepers; uint32_t wakes = 0; };
extern "C" os_driver_queue* os_driver_queue_new() { return new (std::nothrow) os_driver_queue; }
extern "C" uint32_t os_driver_queue_mark(os_driver_queue* queue) { return __atomic_load_n(&queue->wakes, __ATOMIC_ACQUIRE); }
extern "C" int os_driver_queue_wait(os_driver_queue* queue, uint32_t mark, os_driver_call* call) {
  Guard guard(kernel);
  if (queue->wakes != mark) return OS_OK;
  const auto woken = queue->sleepers.wait(*call_of(call)->deadline);
  return woken == WaitQueue::Woken ? OS_OK : woken == WaitQueue::TimedOut ? OS_E_TIMEOUT : OS_E_STOPPED;
}
extern "C" void os_driver_queue_wake(os_driver_queue* queue) {
  const bool interrupt = xPortInIsrContext();
  if (interrupt) kernel.lock_in_interrupt(); else kernel.lock();
  ++queue->wakes;
  queue->sleepers.wake_all();
  if (interrupt) kernel.unlock_in_interrupt(); else kernel.unlock();
}
