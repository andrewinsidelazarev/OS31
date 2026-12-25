// Ядро-заменитель: на нём модули ОС работают на ПК, каждый — в своей библиотеке DLL.
//
// Договор тот же, что у настоящего ядра (abi/os_abi.h): порты, вызовы, права, перезапуск службы. Поэтому здесь
// проверяется тот же код модуля, что пойдёт на плату. Клиенты и простые службы пишутся на Python (host.py).
//
// ВРЕМЯ можно подвинуть вперёд: host_advance(). Проверке «через две секунды файл сохранится сам» не нужно ждать две
// секунды.
//
// ДИСК — память ПК (host_disk_…). Его можно испортить: не ответить, ответить ошибкой, сменить носитель. Он помнит все
// записи по порядку: по ним видно, что осталось бы на диске, выключи питание в любой миг. Диск может быть больше своей
// памяти: дальше хранятся только записанные блоки, остальные читаются нулями, — так проверяются файлы длиннее 4 ГБ.
#define HOST_KERNEL
#include "os.h"
#include <windows.h>
#include <bcrypt.h>
#pragma comment(lib, "bcrypt")
#include <algorithm>
#include <condition_variable>
#include <deque>
#include <map>
#include <memory>
#include <mutex>
#include <set>
#include <string>
#include <vector>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include "block.h"

namespace {

std::mutex kernel;
std::condition_variable changed;              // одно на всё: потоков мало
using Lock = std::unique_lock<std::mutex>;
uint64_t shift_us;                            // насколько время ОС ушло вперёд настоящего
uint32_t next_id = 1;
std::vector<std::string> journal;

struct Process;
struct Port;
struct Disk;

struct Session {
  Port* port;
  uint32_t id = next_id++;
  Process* client;                            // чьи имя и права
  int users = 1;
  bool known = false, restarted = false;
};
struct Call {
  os_call* data;
  Session* session;
  Session* passed = nullptr;
  uint32_t token = 0;
  Process* server = nullptr;
  bool done = false;
  int status = 0;
};
struct Event { uint32_t client, code, arg[4], process, kind; };
struct Port {
  std::string name;                           // пусто — безымянный
  enum { Starting, Ready, Failed } state = Starting;
  Process* owner = nullptr;
  Disk* disk = nullptr;                       // вызовы исполняет сам диск, в потоке клиента
  std::deque<Call*> calls;
  std::deque<Event> events;
  std::vector<Session*> sessions;
};
struct Handle { enum { Empty, Receive, ToPort, OfProcess } type = Empty; void* object = nullptr; };

struct Process {
  std::string name;
  uint32_t kind;
  std::set<std::string> rights, may_open, may_serve;
  Handle handles[256];                        // у программы — только 64
  uint32_t id = next_id++;
  std::map<uint32_t, Call*> tokens;
  uint32_t serial = 0;
  bool stopping = false;
  int threads = 0;
  HMODULE library = nullptr;
  long long memory = 0, blocks = 0;
  uint32_t faults = 0;                        // нарушения договора: чужие ручки, лишние замки
  // Программа, запущенная модулем через OS_SYS_SPAWN. Сама она ничего не делает: за неё говорит проверка на Python.
  std::string place, arguments, asked;        // место приложения, параметры запуска; asked — какие права ей дали
  std::vector<uint8_t> image;
  uint32_t version = 0;
  uint64_t started = 0;
  bool finished = false;
  struct os_exit exit = {};
};
std::vector<Process*> programs;               // работают сейчас
int spawn_answer;                             // чем ответить на следующий запуск вместо запуска
std::map<std::string, Port*> interfaces;
thread_local Process* current;

struct Disk {
  std::vector<uint8_t> bytes;
  std::map<uint32_t, std::vector<uint8_t>> beyond;  // блоки за концом bytes
  uint32_t block_size, blocks, flags;
  bool present = true;
  uint32_t media = 1;
  std::map<uint32_t, uint32_t> clients;       // связь → носитель, с которым она работает
  uint32_t fail_reads = 0, fail_writes = 0;   // столько ближайших вызовов закончить ошибкой
  uint32_t fail_write_after = 0;              // закончить ошибкой одну запись, эту по счёту
  int64_t bad_block = -1;                     // блок, который не читается никогда
  uint32_t delay_ms = 0;                      // настоящих миллисекунд на вызов
  uint32_t reads = 0, read_blocks = 0, writes = 0, syncs = 0, infos = 0;
  uint32_t vanish_after = 0;                  // исчезнуть после стольких вызовов
  bool logging = false;
  struct Write { uint32_t block; std::vector<uint8_t> data; };
  std::vector<Write> log;
};

uint64_t now_us() {
  LARGE_INTEGER t, f;
  QueryPerformanceCounter(&t);
  QueryPerformanceFrequency(&f);
  return static_cast<uint64_t>(t.QuadPart) * 1000000 / f.QuadPart + shift_us;
}
struct Deadline {
  uint64_t at;
  explicit Deadline(uint32_t ms) : at(ms == OS_FOREVER ? ~0ull : now_us() + ms * 1000ull) {}
  bool passed() const { return at != ~0ull && now_us() >= at; }
};
void sleep_until(Lock& lock, const Deadline& deadline) {
  if (deadline.at == ~0ull) { changed.wait_for(lock, std::chrono::seconds(1)); return; }
  const uint64_t now = now_us();
  if (now < deadline.at) changed.wait_for(lock, std::chrono::microseconds(min(deadline.at - now, 1000000ull)));
}
// Процесс снимают: его поток кончается при первом же обращении к ядру.
void leave_if_stopping(Lock& lock) {
  if (!current || !current->stopping) return;
  --current->threads;
  changed.notify_all();
  lock.unlock();
  ExitThread(0);
}

int add_handle(Process& p, int type, void* object) {
  for (int i = 0; i < (p.kind == OS_KIND_PROGRAM ? 64 : 256); ++i) if (!p.handles[i].type) { p.handles[i] = {static_cast<decltype(Handle::type)>(type), object}; return i + 1; }
  return OS_E_FULL;
}
void* find(Process& p, int handle, int type) { return handle < 1 || handle > 256 || p.handles[handle - 1].type != type ? nullptr : p.handles[handle - 1].object; }

Session* open_session(Port* port, Process* client) {
  Session* const s = new Session{port};
  s->client = client;
  port->sessions.push_back(s);
  return s;
}
void release(Session* s) {
  if (--s->users) return;
  Port* const port = s->port;
  std::erase(port->sessions, s);
  if (port->disk) port->disk->clients.erase(s->id);
  if (s->known && port->owner) port->events.push_back({s->id, OS_CODE_DISCONNECT, {}, s->client ? s->client->id : 0, s->client ? static_cast<uint32_t>(s->client->kind) : 0});
  delete s;
  changed.notify_all();
}
void finish(Call* call, int status) {
  if (call->server) call->server->tokens.erase(call->token);
  call->status = status;
  call->done = true;
  changed.notify_all();
}
void port_lost(Port* port, bool restart) {
  port->owner = nullptr;
  port->state = restart ? Port::Starting : Port::Failed;
  port->events.clear();
  for (Session* s : port->sessions) if (s->known) { s->known = false; s->restarted = true; }
  for (auto it = port->calls.begin(); it != port->calls.end(); ) {
    Call* const call = *it;
    if (restart && !call->session->restarted) { ++it; continue; }
    call->session->restarted = false;
    it = port->calls.erase(it);
    finish(call, restart ? OS_E_RESTARTED : OS_E_STOPPED);
  }
}
int close_handle(Process& p, int handle, bool restart) {
  if (handle < 1 || handle > 256 || !p.handles[handle - 1].type) return OS_E_BAD_HANDLE;
  const Handle h = p.handles[handle - 1];
  p.handles[handle - 1] = {};
  if (h.type == Handle::OfProcess) return OS_OK;
  if (h.type == Handle::ToPort) release(static_cast<Session*>(h.object));
  else port_lost(static_cast<Port*>(h.object), restart && !static_cast<Port*>(h.object)->name.empty());
  return OS_OK;
}

// ---- Диск ----

template <class F> void each_far(Disk& d, uint64_t at, uint32_t size, F&& use) {
  for (uint32_t done = 0; done < size; done += d.block_size) use(static_cast<uint32_t>((at + done) / d.block_size), done);
}

int disk_call(Disk& d, Session& s, os_call& c, Lock& lock) {
  if (d.delay_ms) { lock.unlock(); Sleep(d.delay_ms); lock.lock(); }
  if (d.vanish_after && !--d.vanish_after) d.present = false;
  if (c.code == BLOCK_INFO) {
    ++d.infos;
    if (!d.present) return OS_E_NO_MEDIA;
    d.clients[s.id] = d.media;
    c.ret[0] = d.block_size; c.ret[1] = d.blocks; c.ret[2] = d.block_size; c.ret[3] = d.flags | d.media << BLOCK_MEDIA_SHIFT;
    const char name[] = "Диск проверки";
    c.out_done = min(static_cast<uint32_t>(sizeof name - 1), c.out_size);
    memcpy(c.out, name, c.out_done);
    return OS_OK;
  }
  const auto client = d.clients.find(s.id);
  if (!d.present || client == d.clients.end() || client->second != d.media) return OS_E_NO_MEDIA;
  const uint64_t at = static_cast<uint64_t>(c.arg[0]) * d.block_size + c.arg[1];
  switch (c.code) {
    case BLOCK_READ: {
      ++d.reads; d.read_blocks += c.out_size / d.block_size;
      if (d.fail_reads) { --d.fail_reads; return OS_E_IO; }
      const uint64_t bad = static_cast<uint64_t>(d.bad_block) * d.block_size;
      if (d.bad_block >= 0 && at < bad + d.block_size && at + c.out_size > bad) return OS_E_IO;
      if (at + c.out_size > static_cast<uint64_t>(d.blocks) * d.block_size) return OS_E_BAD_VALUE;
      if (at >= d.bytes.size()) {
        each_far(d, at, c.out_size, [&](uint32_t block, uint32_t done) {
          const auto it = d.beyond.find(block);
          if (it == d.beyond.end()) memset(static_cast<uint8_t*>(c.out) + done, 0, d.block_size);
          else memcpy(static_cast<uint8_t*>(c.out) + done, it->second.data(), d.block_size);
        });
        c.out_done = c.out_size;
        return OS_OK;
      }
      if (at + c.out_size > d.bytes.size()) return OS_E_BAD_MODULE;  // поперёк границы памяти проверки не ходят
      memcpy(c.out, d.bytes.data() + at, c.out_size);
      c.out_done = c.out_size;
      return OS_OK;
    }
    case BLOCK_WRITE:
      ++d.writes;
      if (d.flags & BLOCK_FLAG_READ_ONLY) return OS_E_READ_ONLY;
      if (d.fail_writes) { --d.fail_writes; return OS_E_IO; }
      if (d.fail_write_after && !--d.fail_write_after) return OS_E_IO;
      if (at + c.in_size > static_cast<uint64_t>(d.blocks) * d.block_size || (!(d.flags & BLOCK_FLAG_ERASE) && (c.arg[1] || c.in_size % d.block_size))) return OS_E_BAD_VALUE;
      if (d.logging) d.log.push_back({c.arg[0], {static_cast<const uint8_t*>(c.in), static_cast<const uint8_t*>(c.in) + c.in_size}});
      if (at >= d.bytes.size()) {
        each_far(d, at, c.in_size, [&](uint32_t block, uint32_t done) {
          const uint8_t* const from = static_cast<const uint8_t*>(c.in) + done;
          d.beyond[block].assign(from, from + d.block_size);
        });
        return OS_OK;
      }
      if (at + c.in_size > d.bytes.size()) return OS_E_BAD_MODULE;
      memcpy(d.bytes.data() + at, c.in, c.in_size);
      return OS_OK;
    case BLOCK_ERASE:
      memset(d.bytes.data() + at - c.arg[1], 0xFF, static_cast<size_t>(c.arg[1]) * d.block_size);
      return OS_OK;
    case BLOCK_SYNC: ++d.syncs; return OS_OK;
  }
  return OS_E_NO_OPERATION;
}

int do_call(Process& p, int handle, os_call& c, Lock& lock) {
  if (c.code == OS_CODE_DISCONNECT) return OS_E_BAD_VALUE;
  Session* const s = static_cast<Session*>(find(p, handle, Handle::ToPort));
  if (!s) { ++p.faults; return OS_E_BAD_HANDLE; }
  Port* const port = s->port;
  c.out_done = 0;
  memset(c.ret, 0, sizeof c.ret);
  Call call = {&c, s};
  if (c.pass) {
    Port* const mine = static_cast<Port*>(find(p, c.pass, Handle::Receive));
    if (!mine) { ++p.faults; return OS_E_BAD_HANDLE; }
    call.passed = open_session(mine, &p);
  }
  ++s->users;
  const Deadline deadline(c.timeout_ms);
  int status = OS_OK;
  while (port->state != Port::Ready) {
    leave_if_stopping(lock);
    if (port->state == Port::Failed) { status = OS_E_STOPPED; break; }
    if (deadline.passed()) { status = OS_E_TIMEOUT; break; }
    sleep_until(lock, deadline);
  }
  if (status == OS_OK && s->restarted) { s->restarted = false; status = OS_E_RESTARTED; }
  if (status == OS_OK && port->disk) {
    s->known = true;
    status = disk_call(*port->disk, *s, c, lock);
  } else if (status == OS_OK) {
    port->calls.push_back(&call);
    changed.notify_all();
    while (!call.done) {
      if (deadline.passed() || p.stopping) {
        std::erase(port->calls, &call);
        if (call.server) call.server->tokens.erase(call.token);
        call.status = OS_E_TIMEOUT;
        break;
      }
      sleep_until(lock, deadline);
    }
    status = call.status;
  }
  if (call.passed) release(call.passed);
  release(s);
  leave_if_stopping(lock);
  return status;
}

int do_receive(Process& p, int handle, os_request& r, void* buffer, size_t size, uint32_t ms, Lock& lock) {
  const Deadline deadline(ms);
  r = {};
  for (;;) {
    leave_if_stopping(lock);
    for (int i = 0; i < 256; ++i) {
      if (p.handles[i].type != Handle::Receive || (handle && handle != i + 1)) continue;
      Port& port = *static_cast<Port*>(p.handles[i].object);
      r.port = i + 1;
      if (!port.events.empty()) {
        const Event e = port.events.front();
        port.events.pop_front();
        r.client = e.client; r.code = e.code;
        memcpy(r.arg, e.arg, sizeof r.arg);
        r.process = e.process; r.kind = e.kind;
        return OS_OK;
      }
      // Сколько вызовов без ответа можно держать — как в ядре (port.cpp): программе 16, службе 32, всем вместе OS_CALL_LIMIT.
      const auto next = std::ranges::find_if(port.calls, [&](const Call* c) {
        const Process* const client = c->session->client;
        const size_t own = std::ranges::count_if(p.tokens, [&](const auto& token) { return token.second->session->client == client; });
        return p.tokens.size() < OS_CALL_LIMIT && own < (client->kind == OS_KIND_PROGRAM ? 16 : 32);
      });
      if (next == port.calls.end()) continue;
      Call* const call = *next;
      port.calls.erase(next);
      call->server = &p;
      call->token = ++p.serial;
      p.tokens[call->token] = call;
      call->session->known = true;
      const os_call& c = *call->data;
      r.token = call->token; r.client = call->session->id; r.process = call->session->client->id; r.kind = call->session->client->kind; r.code = c.code;
      strncpy(r.from, call->session->client->name.c_str(), sizeof r.from - 1);
      memcpy(r.arg, c.arg, sizeof r.arg);
      r.in_size = c.in ? c.in_size : 0; r.out_size = c.out ? c.out_size : 0;
      if (call->passed) { r.passed = add_handle(p, Handle::ToPort, call->passed); if (r.passed > 0) { call->passed->known = true; call->passed = nullptr; } }
      memcpy(buffer, c.in, min(static_cast<size_t>(r.in_size), size));
      return OS_OK;
    }
    if (handle && !find(p, handle, Handle::Receive)) { ++p.faults; return OS_E_BAD_HANDLE; }
    if (deadline.passed()) return OS_E_TIMEOUT;
    sleep_until(lock, deadline);
  }
}
Call* held(Process& p, uint32_t token) { const auto it = p.tokens.find(token); return it == p.tokens.end() ? nullptr : it->second; }

int do_fetch(Process& p, uint32_t token, uint32_t offset, void* to, size_t size) {
  Call* const call = held(p, token);
  if (!call) return OS_E_BAD_HANDLE;
  const os_call& c = *call->data;
  const size_t whole = c.in ? c.in_size : 0, part = offset < whole ? min(size, whole - offset) : 0;
  memcpy(to, static_cast<const uint8_t*>(c.in) + offset, part);
  return static_cast<int>(part);
}
int do_store(Process& p, uint32_t token, uint32_t offset, const void* from, size_t size) {
  Call* const call = held(p, token);
  if (!call) return OS_E_BAD_HANDLE;
  os_call& c = *call->data;
  const size_t whole = c.out ? c.out_size : 0, part = offset < whole ? min(size, whole - offset) : 0;
  memcpy(static_cast<uint8_t*>(c.out) + offset, from, part);
  if (part && offset + part > c.out_done) c.out_done = static_cast<uint32_t>(offset + part);
  return static_cast<int>(part);
}
int do_reply(Process& p, uint32_t token, int status, const uint32_t* ret, const void* data, size_t size) {
  if (size && do_store(p, token, 0, data, size) < 0) return OS_E_BAD_HANDLE;
  Call* const call = held(p, token);
  if (!call) return OS_E_BAD_HANDLE;
  if (ret) memcpy(call->data->ret, ret, sizeof call->data->ret);
  finish(call, status);
  return OS_OK;
}
int do_post(Process& p, int handle, uint32_t code, const uint32_t* arg) {
  Session* const s = static_cast<Session*>(find(p, handle, Handle::ToPort));
  if (!s) { ++p.faults; return OS_E_BAD_HANDLE; }
  if (!s->port->owner) return OS_E_STOPPED;
  if (s->port->events.size() >= 32) return OS_E_FULL;
  Event e = {s->id, code};
  if (arg) memcpy(e.arg, arg, sizeof e.arg);
  s->port->events.push_back(e);
  changed.notify_all();
  return OS_OK;
}
int do_open(Process& p, const char* name) {
  if (!p.may_open.count(name) && !p.may_open.count("*")) return OS_E_DENIED;
  const auto it = interfaces.find(name);
  if (it == interfaces.end()) return OS_E_ABSENT;
  if (it->second->state == Port::Failed) return OS_E_STOPPED;
  return add_handle(p, Handle::ToPort, open_session(it->second, &p));
}
int do_serve(Process& p, const char* name) {
  const auto it = interfaces.find(name);
  if (it == interfaces.end() || (!p.may_serve.count(name) && !p.may_serve.count("*"))) return OS_E_DENIED;
  if (it->second->owner) return OS_E_EXISTS;
  it->second->owner = &p;
  it->second->state = Port::Ready;
  changed.notify_all();
  return add_handle(p, Handle::Receive, it->second);
}
int do_port(Process& p) {
  Port* const port = new Port;
  port->owner = &p;
  port->state = Port::Ready;
  return add_handle(p, Handle::Receive, port);
}

// ---- Программы ----

std::set<std::string> words(const char* text);

// Описание из файла ELF — раздел .osmodule. Разбор намеренно простой и свой: им же проверяется разбор службы programs.
bool description_of(const std::vector<uint8_t>& image, std::string& text) {
  const auto word = [&](size_t at) { uint32_t v = 0; if (at + 4 <= image.size()) memcpy(&v, &image[at], 4); return v; };
  const auto half = [&](size_t at) { uint16_t v = 0; if (at + 2 <= image.size()) memcpy(&v, &image[at], 2); return v; };
  if (image.size() < 52 || memcmp(image.data(), "\x7F" "ELF\1\1\1", 7) || half(18) != 243) return false;
  const uint64_t table = word(32);
  const uint32_t size = half(46), count = half(48), names = half(50);
  if (size != 40 || count > 256 || names >= count || table + 40ull * count > image.size()) return false;
  const uint64_t strings = word(table + 40 * names + 16), strings_size = word(table + 40 * names + 20);
  for (uint32_t i = 0; i < count; ++i) {
    const uint64_t at = table + 40 * i, name = word(at), offset = word(at + 16), length = word(at + 20);
    if (name + 10 > strings_size || strings + name + 10 > image.size() || memcmp(&image[strings + name], ".osmodule", 10)) continue;
    if (offset + length > image.size() || !length || length > 4096) return false;
    text.assign(reinterpret_cast<const char*>(&image[offset]), length);
    return true;
  }
  return false;
}

int do_spawn(Process& p, const uint8_t* image, size_t size, const char* arguments, size_t arguments_size, os_launch* launch) {
  if (!p.rights.count("spawn")) return OS_E_DENIED;
  if (arguments_size > 4096) return OS_E_TOO_BIG;
  if (launch->size < sizeof *launch) return OS_E_BAD_VALUE;
  const std::string asked(static_cast<const char*>(launch->rights), launch->rights_size);
  for (const auto& right : words(asked.c_str())) if (!p.rights.count(right)) return OS_E_DENIED;
  if (launch->place_size && p.kind != OS_KIND_SERVICE) return OS_E_DENIED;
  if (spawn_answer) { const int answer = spawn_answer; spawn_answer = 0; return answer; }
  auto program = std::make_unique<Process>();
  program->image.assign(image, image + size);
  std::string text, line;
  if (!description_of(program->image, text)) return OS_E_BAD_MODULE;
  std::set<std::string> named;
  for (size_t at = 0; at < text.size(); at += line.size() + 1) {
    line = text.substr(at, text.find('\n', at) - at);
    char key[32] = "", value[64] = "", extra[64] = "";
    sscanf(line.c_str(), "%31s %63s %63s", key, value, extra);
    const std::string word = key;
    if (word == "abi" && atoi(value) > OS_ABI_VERSION) return OS_E_NEWER;
    if (word == "name") program->name = value;
    if (word == "kind") program->kind = !strcmp(value, "program") ? OS_KIND_PROGRAM : OS_KIND_SERVICE;
    if (word == "version") { unsigned a, b, c; if (sscanf(value, "%u.%u.%u", &a, &b, &c) == 3) program->version = a << 16 | b << 8 | c; }
    if (word == "right" && words(asked.c_str()).count(value)) program->rights.insert(value);
    if (word == "needs" || word == "wants") program->may_open.insert(value);
    if (word == "needs" && !interfaces.count(value)) { snprintf(launch->missing, sizeof launch->missing, "%s %s", value, extra); return OS_E_ABSENT; }
  }
  if (program->name.empty() || !program->version) return OS_E_BAD_MODULE;
  if (program->kind != OS_KIND_PROGRAM) return OS_E_DENIED;
  for (const auto& module : interfaces) if (module.second->owner && module.second->owner->kind != OS_KIND_PROGRAM && module.second->owner->name == program->name) return OS_E_EXISTS;
  program->asked = asked;
  program->arguments.assign(arguments, arguments_size);
  program->place.assign(static_cast<const char*>(launch->place), launch->place_size);
  program->started = now_us();
  launch->process = program->id;
  programs.push_back(program.get());
  return add_handle(p, Handle::OfProcess, program.release());
}
int do_wait(Process& p, int handle, struct os_exit* exit, uint32_t ms, Lock& lock) {
  const Deadline deadline(ms);
  for (;;) {
    leave_if_stopping(lock);
    if (handle && !find(p, handle, Handle::OfProcess)) { ++p.faults; return OS_E_BAD_HANDLE; }
    for (int i = 1; i <= 256; ++i) {
      if (handle && handle != i) continue;
      const Process* const program = static_cast<Process*>(find(p, i, Handle::OfProcess));
      if (!program || !program->finished) continue;
      if (exit) *exit = program->exit;
      return handle ? static_cast<int>(OS_OK) : i;
    }
    if (deadline.passed()) return OS_E_TIMEOUT;
    sleep_until(lock, deadline);
  }
}
void end_program(Process* program, uint32_t reason, int code) {
  if (program->finished) return;
  program->finished = true;
  program->exit = {reason, code, 0, 0};
  std::erase(programs, program);
  for (int i = 1; i <= 256; ++i) if (program->handles[i - 1].type) close_handle(*program, i, false);  // его связи ядро закрывает само
  changed.notify_all();
}
int do_kill(Process& p, int handle) {
  Process* const program = static_cast<Process*>(find(p, handle, Handle::OfProcess));
  if (!program) { ++p.faults; return OS_E_BAD_HANDLE; }
  end_program(program, OS_EXIT_KILLED, 0);
  return OS_OK;
}
int do_program(Process& p, uint32_t after, os_program_info* info, char* place, size_t size) {
  if (!p.rights.count("spawn")) return OS_E_DENIED;
  const Process* found = nullptr;
  for (const Process* one : programs) if (one->id > after && (!found || one->id < found->id)) found = one;
  if (!found) return OS_E_NOT_FOUND;
  *info = {found->id, found->version, 7, 1, static_cast<uint32_t>((now_us() - found->started) / 1000000), {}};
  strncpy(info->name, found->name.c_str(), sizeof info->name - 1);
  memcpy(place, found->place.data(), min(size, found->place.size()));
  return static_cast<int>(found->place.size());
}
int do_take(Process& p, uint32_t id) {
  if (!p.rights.count("spawn") || p.kind != OS_KIND_SERVICE) return OS_E_DENIED;
  for (int i = 1; i <= 256; ++i) { const Process* const own = static_cast<Process*>(find(p, i, Handle::OfProcess)); if (own && own->id == id) return i; }
  for (Process* one : programs) if (one->id == id) return add_handle(p, Handle::OfProcess, one);
  return OS_E_NOT_FOUND;
}

struct Start { Process* process; void (*function)(void*); void* argument; volatile uint32_t* alive; };
DWORD WINAPI thread_main(void* pointer) {
  const Start start = *static_cast<Start*>(pointer);
  delete static_cast<Start*>(pointer);
  current = start.process;
  start.function(start.argument);
  Lock lock(kernel);
  if (start.alive) *start.alive = 0;
  --start.process->threads;
  changed.notify_all();
  return 0;
}
void start_thread(Process* p, void (*function)(void*), void* argument, volatile uint32_t* alive) {
  { Lock lock(kernel); ++p->threads; }
  CloseHandle(CreateThread(nullptr, 1 << 20, thread_main, new Start{p, function, argument, alive}, 0, nullptr));
}
void run_module(void* entry) {
  const int code = reinterpret_cast<int (*)()>(entry)();
  char text[100];
  snprintf(text, sizeof text, "1 модуль %s закончился с кодом %d", current->name.c_str(), code);
  Lock lock(kernel);
  journal.push_back(text);
}
std::set<std::string> words(const char* text) {
  std::set<std::string> out;
  for (const char* p = text; *p; ) { const size_t n = strcspn(p, " "); if (n) out.insert(std::string(p, n)); p += n; while (*p == ' ') ++p; }
  return out;
}

}  // namespace

// ---- Для модулей ----

#define ENTER Lock lock(kernel); leave_if_stopping(lock); Process& p = *current

extern "C" {

void os_exit(int) { Lock lock(kernel); current->stopping = true; leave_if_stopping(lock); }
void os_log(int level, const char* text) { ENTER; journal.push_back(std::to_string(level) + " " + p.name + ": " + text); }
uint64_t os_clock_us(void) { ENTER; (void)p; return now_us(); }
void os_sleep_ms(uint32_t ms) { ENTER; (void)p; const Deadline d(ms); while (!d.passed()) { leave_if_stopping(lock); sleep_until(lock, d); } }
int os_wait_word(const volatile uint32_t* word, uint32_t expected, uint32_t ms) {
  ENTER; (void)p;
  if (*word != expected) return OS_E_CHANGED;
  const Deadline d(ms);
  while (*word == expected) {  // проснуться можно и зря — так и у настоящего ядра
    leave_if_stopping(lock);
    if (d.passed()) return OS_E_TIMEOUT;
    sleep_until(lock, d);
  }
  return OS_OK;
}
int os_wake_word(const volatile uint32_t*, uint32_t) { ENTER; (void)p; changed.notify_all(); return 1; }
int os_open(const char* name) { ENTER; return do_open(p, name); }
int os_close(int handle) { ENTER; const int status = close_handle(p, handle, false); if (status < 0) ++p.faults; return status; }
int os_do_call(int handle, os_call* call) { ENTER; return do_call(p, handle, *call, lock); }
int os_serve(const char* name) { ENTER; return do_serve(p, name); }
int os_port(void) { ENTER; return do_port(p); }
int os_receive(int port, os_request* r, void* buffer, size_t size, uint32_t ms) { ENTER; return do_receive(p, port, *r, buffer, size, ms, lock); }
int os_fetch(uint32_t token, uint32_t offset, void* to, size_t size) { ENTER; return do_fetch(p, token, offset, to, size); }
int os_store(uint32_t token, uint32_t offset, const void* from, size_t size) { ENTER; return do_store(p, token, offset, from, size); }
int os_reply(uint32_t token, int status, const uint32_t ret[4], const void* data, size_t size) { ENTER; return do_reply(p, token, status, ret, data, size); }
int os_post(int handle, uint32_t code, const uint32_t arg[4]) { ENTER; return do_post(p, handle, code, arg); }
int os_right(uint32_t token, const char* name) {
  ENTER;
  Call* const call = held(p, token);
  return !call ? OS_E_BAD_HANDLE : static_cast<int>(call->session->client->rights.count(name));
}
int os_place(uint32_t token, char* to, size_t size) {
  ENTER;
  Call* const call = token ? held(p, token) : nullptr;
  if (token && !call) return OS_E_BAD_HANDLE;
  const std::string& place = token ? call->session->client->place : p.place;
  memcpy(to, place.data(), min(size, place.size()));
  return static_cast<int>(place.size());
}
int os_random(void* to, size_t size) { return BCryptGenRandom(nullptr, static_cast<PUCHAR>(to), static_cast<ULONG>(size), BCRYPT_USE_SYSTEM_PREFERRED_RNG) ? OS_E_IO : OS_OK; }
std::vector<os_module_info> modules;               // чем ответит os_module(): host_modules()
int os_module(uint32_t index, os_module_info* to) { ENTER; (void)p; if (index >= modules.size()) return OS_E_NOT_FOUND; *to = modules[index]; return OS_OK; }
int os_memory(os_memory_info* info) { *info = {4096, 6144, 4096, 4 << 20, 100 << 10}; return OS_OK; }
void os_lock(os_mutex* m) { ENTER; (void)p; while (m->state) { leave_if_stopping(lock); sleep_until(lock, Deadline(OS_FOREVER)); } m->state = 1; }
void os_unlock(os_mutex* m) { Lock lock(kernel); if (!m->state) ++current->faults; m->state = 0; changed.notify_all(); }
int os_thread_start(os_thread* thread, void (*function)(void*), void* argument, size_t, int) {
  { ENTER; (void)p; thread->alive = 1; }
  start_thread(current, function, argument, &thread->alive);
  return 1;
}
int os_join(os_thread* thread, uint32_t ms) {
  ENTER; (void)p;
  const Deadline d(ms);
  while (thread->alive) { leave_if_stopping(lock); if (d.passed()) return OS_E_TIMEOUT; sleep_until(lock, d); }
  return OS_OK;
}
void os_print(int level, const char* format, ...) {
  char text[400];
  va_list a;
  va_start(a, format);
  vsnprintf(text, sizeof text, format, a);
  va_end(a);
  os_log(level, text);
}
// Перед каждым куском памяти — его размер, метка и хозяин: статические объекты модуля освобождают память, уже когда
// библиотека выгружается, и делает это поток Python, а не поток модуля.
struct Block { size_t size; Process* owner; uint64_t mark, spare; };
constexpr uint64_t alive = 0x600DB10C600DB10C;
void* host_malloc(size_t size) {
  Block* const block = static_cast<Block*>(malloc(sizeof(Block) + size + 8));
  if (!block) return nullptr;
  *block = {size, current, alive};
  char* const memory = reinterpret_cast<char*>(block + 1);
  memset(memory, 0xA5, size);
  memcpy(memory + size, "граница", 8);        // 8 байтов после куска: их портит тот, кто пишет мимо
  if (current) {
    Lock lock(kernel);
    current->memory += static_cast<long long>(size);
    ++current->blocks;
  }
  return memory;
}
void* host_calloc(size_t count, size_t size) { void* const m = host_malloc(count * size); if (m) memset(m, 0, count * size); return m; }
void host_free(void* at) {
  if (!at) return;
  Block* const block = static_cast<Block*>(at) - 1;
  if (block->mark != alive) {
    Lock lock(kernel);
    journal.push_back("1 " + (current ? current->name : std::string("?")) + ": двойное или чужое освобождение памяти");
    if (current) ++current->faults;
    return;
  }
  if (block->owner) {
    Lock lock(kernel);
    if (memcmp(static_cast<char*>(at) + block->size, "граница", 8)) journal.push_back("1 запись за концом куска памяти");
    block->owner->memory -= static_cast<long long>(block->size);
    --block->owner->blocks;
  }
  block->mark = 0;
  memset(at, 0xDD, block->size);
  free(block);
}
void* host_realloc(void* at, size_t size) {
  void* const m = host_malloc(size);
  if (m && at) { const size_t had = (static_cast<Block*>(at) - 1)->size; memcpy(m, at, had < size ? had : size); host_free(at); }
  return m;
}
char* host_strdup(const char* text) { char* const copy = static_cast<char*>(host_malloc(strlen(text) + 1)); return copy ? strcpy(copy, text) : nullptr; }

int host_system(uint32_t number, const size_t a[5], uint32_t* high) {
  const auto word = [&](int at) { return std::string(reinterpret_cast<const char*>(a[at]), a[at + 1]); };  // имя: адрес и длина
  const auto number_at = [&](int at) { return static_cast<uint32_t>(a[at]); };
  switch (number) {
    case OS_SYS_EXIT: os_exit(static_cast<int>(a[0])); return 0;
    case OS_SYS_LOG: os_log(static_cast<int>(a[0]), word(1).c_str()); return OS_OK;
    case OS_SYS_CLOCK: { const uint64_t now = os_clock_us(); *high = static_cast<uint32_t>(now >> 32); return static_cast<int>(now); }
    case OS_SYS_SLEEP: os_sleep_ms(number_at(0)); return OS_OK;
    case OS_SYS_WAIT_WORD: return os_wait_word(reinterpret_cast<uint32_t*>(a[0]), number_at(1), number_at(2));
    case OS_SYS_WAKE_WORD: return os_wake_word(reinterpret_cast<uint32_t*>(a[0]), number_at(1));
    case OS_SYS_OPEN: return os_open(word(0).c_str());
    case OS_SYS_CLOSE: return os_close(static_cast<int>(a[0]));
    case OS_SYS_CALL: return os_do_call(static_cast<int>(a[0]), reinterpret_cast<os_call*>(a[1]));
    case OS_SYS_SERVE: return os_serve(word(0).c_str());
    case OS_SYS_PORT: return os_port();
    case OS_SYS_RECEIVE: return os_receive(static_cast<int>(a[0]), reinterpret_cast<os_request*>(a[1]), reinterpret_cast<void*>(a[2]), a[3], number_at(4));
    case OS_SYS_FETCH: return os_fetch(number_at(0), number_at(1), reinterpret_cast<void*>(a[2]), a[3]);
    case OS_SYS_STORE: return os_store(number_at(0), number_at(1), reinterpret_cast<const void*>(a[2]), a[3]);
    case OS_SYS_REPLY: return os_reply(number_at(0), static_cast<int>(a[1]), reinterpret_cast<const uint32_t*>(a[2]), reinterpret_cast<const void*>(a[3]), a[4]);
    case OS_SYS_POST: return os_post(static_cast<int>(a[0]), number_at(1), reinterpret_cast<const uint32_t*>(a[2]));
    case OS_SYS_RIGHT: return os_right(number_at(0), word(1).c_str());
    case OS_SYS_MODULE: return os_module(number_at(0), reinterpret_cast<os_module_info*>(a[1]));
    case OS_SYS_MEMORY: return os_memory(reinterpret_cast<os_memory_info*>(a[0]));
    case OS_SYS_RANDOM: return os_random(reinterpret_cast<void*>(a[0]), a[1]);
    case OS_SYS_PLACE: return os_place(number_at(0), reinterpret_cast<char*>(a[1]), a[2]);
    case OS_SYS_SPAWN: { ENTER; return do_spawn(p, reinterpret_cast<const uint8_t*>(a[0]), a[1], reinterpret_cast<const char*>(a[2]), a[3], reinterpret_cast<os_launch*>(a[4])); }
    case OS_SYS_WAIT: { ENTER; return do_wait(p, static_cast<int>(a[0]), reinterpret_cast<struct os_exit*>(a[1]), number_at(2), lock); }
    case OS_SYS_KILL: { ENTER; return do_kill(p, static_cast<int>(a[0])); }
    case OS_SYS_PROGRAM: { ENTER; return do_program(p, number_at(0), reinterpret_cast<os_program_info*>(a[1]), reinterpret_cast<char*>(a[2]), a[3]); }
    case OS_SYS_TAKE: { ENTER; return do_take(p, number_at(0)); }
  }
  return OS_E_BAD_CALL;
}

// ---- Для Python ----

HOST void host_declare(const char* name) { Lock lock(kernel); if (!interfaces.count(name)) { Port* const port = new Port; port->name = name; interfaces[name] = port; } }
HOST void host_forget() { Lock lock(kernel); interfaces.clear(); journal.clear(); programs.clear(); spawn_answer = 0; }  // новая проверка: прежние порты остаются тем, кто ещё жив
HOST Process* host_process(const char* name, uint32_t kind, const char* rights, const char* may_open, const char* may_serve) {
  return new Process{name, kind, words(rights), words(may_open), words(may_serve)};
}
HOST int host_run(Process* p, const wchar_t* file) {
  p->library = LoadLibraryW(file);
  if (!p->library) return static_cast<int>(GetLastError());
  start_thread(p, run_module, reinterpret_cast<void*>(GetProcAddress(p->library, "host_start")), nullptr);
  return 0;
}
// Снять процесс. restart — его службы запустят снова: клиенты подождут.
HOST int host_stop(Process* p, int restart) {
  Lock lock(kernel);
  p->stopping = true;
  changed.notify_all();
  const Deadline limit(20000);
  while (p->threads && !limit.passed()) sleep_until(lock, limit);
  const int left = p->threads;
  while (!p->tokens.empty()) finish(p->tokens.begin()->second, OS_E_RESTARTED);
  for (int i = 1; i <= 256; ++i) close_handle(*p, i, restart);
  lock.unlock();
  if (p->library && !left) FreeLibrary(p->library);
  return left;
}
HOST int host_open(Process* p, const char* name) { Lock lock(kernel); return do_open(*p, name); }
HOST int host_close(Process* p, int handle) { Lock lock(kernel); return close_handle(*p, handle, false); }
HOST int host_call(Process* p, int handle, os_call* call) { Lock lock(kernel); return do_call(*p, handle, *call, lock); }
HOST int host_serve(Process* p, const char* name) { Lock lock(kernel); return do_serve(*p, name); }
HOST int host_port(Process* p) { Lock lock(kernel); return do_port(*p); }
HOST int host_receive(Process* p, int port, os_request* r, void* buffer, uint32_t size, uint32_t ms) { Lock lock(kernel); return do_receive(*p, port, *r, buffer, size, ms, lock); }
HOST int host_reply(Process* p, uint32_t token, int status, const uint32_t* ret, const void* data, uint32_t size) { Lock lock(kernel); return do_reply(*p, token, status, ret, data, size); }
HOST int host_fetch(Process* p, uint32_t token, uint32_t offset, void* to, uint32_t size) { Lock lock(kernel); return do_fetch(*p, token, offset, to, size); }
HOST int host_post(Process* p, int handle, uint32_t code, const uint32_t* arg) { Lock lock(kernel); return do_post(*p, handle, code, arg); }
HOST int host_has_right(Process* p, uint32_t token, const char* name) { Lock lock(kernel); Call* const c = held(*p, token); return c ? static_cast<int>(c->session->client->rights.count(name)) : -1; }
HOST void host_modules(const os_module_info* list, uint32_t count) { Lock lock(kernel); modules.assign(list, list + count); }
HOST void host_put_place(Process* p, const char* place, uint32_t size) { Lock lock(kernel); p->place.assign(place, size); }  // как будто это приложение с диска
HOST Process* host_program(uint32_t index) { Lock lock(kernel); return index < programs.size() ? programs[index] : nullptr; }
HOST uint32_t host_program_id(Process* p) { return p->id; }
HOST uint32_t host_program_text(Process* p, int what, char* to, uint32_t room) {  // 0 — имя, 1 — место, 2 — параметры, 3 — права
  Lock lock(kernel);
  const std::string& text = what == 0 ? p->name : what == 1 ? p->place : what == 2 ? p->arguments : p->asked;
  memcpy(to, text.data(), min(static_cast<size_t>(room), text.size()));
  return static_cast<uint32_t>(text.size());
}
HOST uint32_t host_program_image(Process* p, uint8_t* to, uint32_t room) { Lock lock(kernel); memcpy(to, p->image.data(), min(static_cast<size_t>(room), p->image.size())); return static_cast<uint32_t>(p->image.size()); }
HOST void host_program_end(Process* p, uint32_t reason, int code) { Lock lock(kernel); end_program(p, reason, code); }
HOST void host_spawn_answer(int status) { Lock lock(kernel); spawn_answer = status; }
HOST void host_advance(uint32_t ms) { Lock lock(kernel); shift_us += ms * 1000ull; changed.notify_all(); }
HOST uint32_t host_faults(Process* p) { Lock lock(kernel); return p->faults; }
HOST long long host_memory(Process* p, long long* blocks) { Lock lock(kernel); *blocks = p->blocks; return p->memory; }
HOST int host_handles(Process* p) { Lock lock(kernel); int n = 0; for (const Handle& h : p->handles) n += h.type != Handle::Empty; return n; }
HOST int host_threads(Process* p) { Lock lock(kernel); return p->threads; }
HOST int host_tokens(Process* p) { Lock lock(kernel); return static_cast<int>(p->tokens.size()); }
HOST int host_journal(char* to, int room) {  // забрать одну строку
  Lock lock(kernel);
  if (journal.empty()) return 0;
  strncpy(to, journal.front().c_str(), room - 1);
  to[room - 1] = 0;
  journal.erase(journal.begin());
  return 1;
}

// Диск
HOST Disk* host_disk(uint32_t blocks, uint32_t block_size, uint32_t flags, uint32_t kept) {  // kept — блоков в памяти
  Disk* const d = new Disk;
  d->bytes.resize(static_cast<size_t>(kept) * block_size);
  d->block_size = block_size; d->blocks = blocks; d->flags = flags;
  return d;
}
HOST void host_disk_free(Disk* d) { delete d; }
HOST uint8_t* host_disk_bytes(Disk* d) { return d->bytes.data(); }
// Порт диска. name — имя интерфейса, пусто — безымянный порт процесса p, чтобы отдать его службе files.
HOST int host_disk_port(Process* p, Disk* d, const char* name) {
  Lock lock(kernel);
  Port* port;
  if (*name) {
    port = interfaces.at(name);
  } else {
    port = new Port;
  }
  port->disk = d;
  port->owner = nullptr;
  port->state = Port::Ready;
  changed.notify_all();
  return *name ? 0 : add_handle(*p, Handle::Receive, port);
}
struct DiskState { uint32_t present, media, flags, fail_reads, fail_writes, delay_ms, vanish_after, logging, fail_write_after, spare; int64_t bad_block; };
HOST void host_disk_set(Disk* d, const DiskState* s) {
  Lock lock(kernel);
  d->present = s->present; d->media = s->media; d->flags = s->flags; d->fail_reads = s->fail_reads; d->fail_writes = s->fail_writes;
  d->delay_ms = s->delay_ms; d->vanish_after = s->vanish_after; d->logging = s->logging; d->fail_write_after = s->fail_write_after; d->bad_block = s->bad_block;
}
HOST void host_disk_get(Disk* d, DiskState* s, uint32_t counts[5]) {
  Lock lock(kernel);
  *s = {d->present, d->media, d->flags, d->fail_reads, d->fail_writes, d->delay_ms, d->vanish_after, d->logging, d->fail_write_after, 0, d->bad_block};
  counts[0] = d->reads; counts[1] = d->read_blocks; counts[2] = d->writes; counts[3] = d->syncs; counts[4] = d->infos;
}
HOST uint32_t host_disk_log(Disk* d, uint32_t index, uint32_t* block, const uint8_t** data) {  // размер записи; 0 — больше нет
  Lock lock(kernel);
  if (index >= d->log.size()) return 0;
  *block = d->log[index].block;
  *data = d->log[index].data.data();
  return static_cast<uint32_t>(d->log[index].data.size());
}
HOST void host_disk_log_clear(Disk* d) { Lock lock(kernel); d->log.clear(); }

}  // extern "C"
