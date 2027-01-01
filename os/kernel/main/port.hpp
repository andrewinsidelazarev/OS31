// Обмен между модулями: порты, связи и вызовы.
//
// Порт — место, куда приходят вызовы и события. У интерфейса («files», «settings») порт постоянный: он
// переживает падение и перезапуск службы, поэтому клиенты свою связь с ним не теряют. Обслуживает порт либо
// процесс (служба), либо функция драйвера.
// Связь (Session) — то, на что указывает ручка клиента. По номеру связи служба узнаёт клиента.
#pragma once
#include "memory.hpp"
#include "os_driver.h"

namespace os {

class Process;
struct Session;
struct Port;
struct Module;

struct Call {
  enum State { Queued, Taken, Done };
  Call* next = nullptr;
  Session* session = nullptr;
  uint32_t code = 0, arg[4] = {};
  Memory in, out;                // память клиента
  Session* passed = nullptr;     // связь с портом, который клиент отдаёт службе
  State state = Queued;
  int status = OS_OK;
  uint32_t ret[4] = {}, out_done = 0;
  int copying = 0;               // служба сейчас копирует память клиента: уходить ему нельзя
  Process* server = nullptr;     // кто принял вызов
  uint32_t token = 0;            // под каким номером
  const Deadline* deadline = nullptr;  // до какого времени клиент согласен ждать
  WaitQueue changed;
};

struct Event { uint32_t client, code, arg[4]; bool from_program; };

struct Port {
  enum State { Idle, Starting, Ready, Failed };  // Idle — модуль не запущен, но запустится, когда понадобится
  static constexpr int event_limit = 32, program_event_limit = 16;  // программам в очереди службы — половина мест
  char name[OS_NAME_SIZE] = {};  // пусто — безымянный порт процесса
  Module* module = nullptr;      // чей это интерфейс
  bool for_programs = false;     // драйвер, открытый и программам
  State state = Idle;
  Process* owner = nullptr;      // служба, принимающая вызовы
  os_driver_handler handler = nullptr;  // или функция драйвера
  void* context = nullptr;
  Call* calls = nullptr;         // очередь вызовов
  Session* sessions = nullptr;   // все связи с этим портом
  Session* left = nullptr;       // клиенты ушли, а служба об этом ещё не знает
  Event* events = nullptr;
  int event_first = 0, event_count = 0;
  bool receiving = false;        // у процесса есть ручка на приём
  WaitQueue ready;
};

struct Session {
  Session* next = nullptr;
  Port* port = nullptr;
  uint32_t id = 0;
  int users = 1;                 // ручка и идущие сейчас вызовы
  bool known = false;            // служба уже видела этого клиента и могла завести для него состояние
  bool told = false;             // ответ на принятый вызов уже сказал клиенту о перезапуске: второй раз не нужно
  bool restarted = false;        // с тех пор она перезапустилась: клиенту об этом скажет следующий вызов
  char from[OS_NAME_SIZE] = {};
  uint32_t kind = 0;
  uint32_t process = 0;          // номер процесса клиента
  Module* client = nullptr;      // описание клиента: проверить права и сосчитать, сколько мест он занял
};

// Все функции ниже берут замок ядра сами, если не сказано иное.
Session* session_open(Port* port, const Process& client);  // под замком; nullptr — нет памяти
void session_release(Session* session);  // под замком: на одного пользователя меньше; последний закрывает связь
void session_close(Session* session);    // то же, замок берёт сама
int port_call(Session* session, Call& call, uint32_t timeout_ms);  // под замком; пока ждёт, отпускает его
int port_post(Session* session, uint32_t code, const uint32_t arg[4]);
int port_tell(Port* port, uint32_t code, const uint32_t arg[4]);  // под замком: событие от самого ядра
int port_receive(Process& process, int handle, os_request& request, const Memory& buffer, uint32_t timeout_ms);
int call_fetch(Process& process, uint32_t token, uint32_t offset, const Memory& to);
int call_store(Process& process, uint32_t token, uint32_t offset, const Memory& from);
int call_reply(Process& process, uint32_t token, int status, const uint32_t ret[4], const Memory& data);
void port_delete(Port* port);          // под замком: безымянный порт больше не нужен
void port_server_lost(Port* port, Port::State next);  // под замком: службы не стало, порт ждёт нового запуска
void port_fail(Port* port);            // под замком: интерфейс больше не заработает — отпустить всех
void call_finish(Call* call, int status);  // под замком

}  // namespace os
