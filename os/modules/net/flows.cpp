// Передачи: что рассказали программы и что видно по сокетам.
//
// ЗАЧЕМ ДВА ИСТОЧНИКА. Имя файла и сколько его осталось, знает только сама программа — она и рассказывает (NET_FLOW). Но человек должен видеть и ту,
// которая промолчала: байты в её соединениях служба считает сама и показывает, кто это, куда и с какой скоростью.
#include <cstring>
#include "flows.hpp"
#include "os.h"

extern "C" uint32_t sys_now();

namespace {

constexpr uint32_t limit = 32;
constexpr uint32_t keep_ended = 5000;     // законченную показываем ещё столько, мс: виджет успеет её увидеть
constexpr uint32_t silent = 15000;        // столько программа молчит о своей передаче — значит, забыла о ней
constexpr uint32_t measure = 500;         // скорость меряем не чаще
constexpr uint32_t quiet = 3000;          // сокет молчит столько — передачи нет
constexpr uint32_t noticeable = 64 * 1024;  // меньшие передачи новостью не бывают

struct Flow {
  net_flow tale;
  uint32_t client, begun, told, looked;
  uint64_t seen;
} flows[limit];
uint32_t next_number = 1;

uint32_t burst, burst_since, burst_told;  // сколько прошло с последней новости и когда она была
bool fresh;

void copy_text(char* to, const char* from, size_t size) {
  size_t at = 0;
  for (; at + 1 < size && from[at]; ++at) to[at] = from[at];
  to[at] = 0;
}
uint64_t whole(const uint32_t two[2]) { return static_cast<uint64_t>(two[1]) << 32 | two[0]; }

// Скорость — по байтам между двумя взглядами; половина прежней сглаживает рывки.
uint32_t speed_of(uint32_t before, uint64_t bytes, uint32_t ms) {
  const uint64_t now = bytes * 1000 / (ms ? ms : 1);
  const uint64_t mixed = before ? (before + now) / 2 : now;
  return mixed > 0xFFFFFFFFu ? 0xFFFFFFFFu : static_cast<uint32_t>(mixed);
}
bool ended(const net_flow& f) { return f.state != NET_FLOW_RUNS && f.state != NET_FLOW_STREAM; }
// Пора ли о ней забыть. Замолчала череда файлов — она кончилась; замолчала обычная передача — программа о ней больше не расскажет.
bool old(Flow& f) {
  const uint32_t rest = sys_now() - f.told;
  if (ended(f.tale)) return rest > keep_ended;
  if (!f.tale.pause) return rest > silent;
  if (rest > f.tale.pause * 1000u) {
    f.tale.state = NET_FLOW_DONE;
    f.told = sys_now();
  }
  return false;
}

}  // namespace

void flows_name(Counter& counter, const char* client) { copy_text(counter.client, client, sizeof counter.client); }

void flows_count(Counter& counter, bool comes, uint32_t bytes) {
  const uint32_t now = sys_now();
  if (counter.since && now - counter.last > quiet) counter.since = 0;     // молчал — значит, это уже другая передача
  if (!counter.since) {
    counter.since = counter.looked = now ? now : 1;
    counter.came = counter.went = counter.seen = 0;
    counter.speed = 0;
  }
  counter.last = now;
  (comes ? counter.came : counter.went) += bytes;
  if (now - burst_since > quiet) burst = 0;
  burst_since = now;
  burst += bytes;
  // Чаще раза в две секунды говорить незачем: за числами подписчик дальше приходит сам.
  if (burst >= noticeable && now - burst_told >= 2000) { burst = 0; burst_told = now; fresh = true; }
}

int flows_tell(uint32_t client, const char* name, const net_flow& flow) {
  if ((flow.way != NET_COMES && flow.way != NET_GOES) || flow.state > NET_FLOW_FAILED) return OS_E_BAD_VALUE;
  Flow* mine = nullptr;
  for (Flow& f : flows) if (f.tale.number && old(f)) f = {};
  if (flow.number) {
    for (Flow& f : flows) if (f.tale.number == flow.number && f.client == client) mine = &f;
    if (!mine && flow.state != NET_FLOW_RUNS && flow.state != NET_FLOW_STREAM) return OS_E_NOT_FOUND;
  }
  if (flow.state == NET_FLOW_GONE) { if (mine) *mine = {}; return static_cast<int>(flow.number); }
  const uint32_t now = sys_now();
  if (!mine) {
    for (Flow& f : flows) if (!f.tale.number) { mine = &f; break; }
    if (!mine) return OS_E_FULL;
    *mine = {};
    mine->client = client;
    mine->begun = mine->looked = now;
    mine->tale.number = next_number;
    next_number = next_number % 0x7FFFFFFF + 1;
    fresh = true;
  }
  const uint32_t number = mine->tale.number, speed = mine->tale.speed;
  mine->tale = flow;
  mine->tale.number = number;
  mine->tale.speed = speed;
  mine->tale.name[sizeof mine->tale.name - 1] = mine->tale.host[sizeof mine->tale.host - 1] = 0;
  copy_text(mine->tale.client, name, sizeof mine->tale.client);
  mine->told = now;
  if (const uint32_t ms = now - mine->looked; ms >= measure) {
    const uint64_t bytes = whole(flow.done);
    mine->tale.speed = speed_of(speed, bytes > mine->seen ? bytes - mine->seen : 0, ms);
    mine->seen = bytes;
    mine->looked = now;
  }
  if (ended(mine->tale)) fresh = true;
  return static_cast<int>(number);
}

void flows_forget(uint32_t client) {
  for (Flow& f : flows) if (f.tale.number && f.client == client && !ended(f.tale)) {
    f.tale.state = NET_FLOW_BROKEN;
    f.told = sys_now();
    fresh = true;
  }
}

bool flows_explained(const char* client) {
  for (Flow& f : flows) if (f.tale.number && !strncmp(f.tale.client, client, sizeof f.tale.client) && !old(f)) return true;
  return false;
}

bool flows_at(uint32_t index, net_flow& flow) {
  for (Flow& f : flows) {
    if (!f.tale.number) continue;
    if (old(f)) { f = {}; continue; }
    if (index--) continue;
    flow = f.tale;
    flow.ms = sys_now() - f.begun;
    return true;
  }
  return false;
}

bool flows_guess(Counter& counter, uint32_t socket, const net_address& peer, net_flow& flow) {
  const uint32_t now = sys_now(), ms = now - counter.looked;
  if (!counter.since || now - counter.last > quiet) return false;
  if (ms >= measure) {
    const uint64_t all = counter.came + counter.went;
    counter.speed = speed_of(counter.speed, all - counter.seen, ms);
    counter.seen = all;
    counter.looked = now;
  }
  flow = {};
  flow.number = 0x80000000u | socket;
  flow.way = counter.came >= counter.went ? NET_COMES : NET_GOES;
  const uint64_t bytes = flow.way == NET_COMES ? counter.came : counter.went;
  flow.done[0] = static_cast<uint32_t>(bytes);
  flow.done[1] = static_cast<uint32_t>(bytes >> 32);
  flow.speed = counter.speed;
  flow.ms = now - counter.since;
  flow.peer = peer;
  copy_text(flow.client, counter.client, sizeof flow.client);
  copy_text(flow.host, counter.host, sizeof flow.host);
  return true;
}

bool flows_news() {
  const bool yes = fresh;
  fresh = false;
  return yes;
}
