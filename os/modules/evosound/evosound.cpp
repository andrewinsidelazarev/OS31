// Служба evosound: музыка на звуковых картах Evo. Договор — в abi/evo_sound.h.
//
// Поток один. Пока музыка открыта, он не спит дольше pump_time: подливает Evo записей и смотрит, что сыграно.
#include "evo_sound.h"
#include "env.hpp"
#include "gs.hpp"
#include "music.hpp"
#include "os.h"
#include "remote.hpp"

namespace {

using namespace evo;

constexpr uint32_t pump_time = 100;  // мс; у Evo запас на секунды

Remote orders;
Music music(orders);
GeneralSound gs(orders);

uint32_t owner;                      // чья сейчас музыка: номер связи клиента, 0 — ничья
bool module_open;                    // General Sound, а не поток
uint32_t module_state, module_error, module_session;

Cards cards;
uint32_t cards_session;              // сеанс, в котором карты искали; 0 — не искали

// SOUND_PUT, которой пока не хватило места: ответ на неё задержан.
struct Put { uint32_t token, size, done; } waiting;
sound_item items[256];

int status_of(uint8_t result, uint32_t ret[4]) {
  if (result == EVO_OK) return OS_OK;
  if (result == EVO_E_PARAM) return OS_E_BAD_VALUE;
  ret[0] = result;
  return OS_E_IO;
}

void end_waiting(int status) {
  if (!waiting.token) return;
  uint32_t ret[4] = {};
  if (status == OS_E_IO) ret[0] = music.view().error;
  os_reply(waiting.token, status, ret, nullptr, 0);
  waiting = {};
}

// Взять у задержанной SOUND_PUT столько, сколько помещается.
void feed() {
  while (waiting.token) {
    const uint32_t state = music.view().state;
    if (state != SOUND_IS_PLAYING && state != SOUND_IS_PAUSED) { end_waiting(state == SOUND_IS_FAILED ? OS_E_IO : OS_E_BAD_VALUE); return; }
    if (waiting.done == waiting.size) { end_waiting(OS_OK); return; }
    const uint32_t left = waiting.size - waiting.done, part = left < sizeof items ? left : sizeof items;
    const int got = os_fetch(waiting.token, waiting.done, items, part);
    if (got < 0) { waiting = {}; return; }  // клиент больше не ждёт
    uint32_t taken = 0;
    while (taken < part / sizeof(sound_item) && music.put(items[taken])) ++taken;
    waiting.done += taken * sizeof(sound_item);
    music.fill(false);
    if (taken < part / sizeof(sound_item) && !music.room()) return;  // места нет: дальше — в следующий раз
  }
}

void close_sound() {
  end_waiting(OS_E_STOPPED);
  if (module_open && module_state != SOUND_IS_CLOSED && orders.session() == module_session) gs.stop();
  music.stop();
  module_open = false;
  module_state = SOUND_IS_CLOSED;
  module_error = 0;
  owner = 0;
}

// Итог действия с General Sound: удалось — новое состояние, нет — отказ.
int module_step(uint8_t result, uint32_t state, uint32_t ret[4]) {
  module_state = result == EVO_OK ? state : static_cast<uint32_t>(SOUND_IS_FAILED);
  module_error = result;
  return status_of(result, ret);
}
bool module_alive() {
  if (module_state == SOUND_IS_FAILED || module_state == SOUND_IS_CLOSED) return false;
  if (orders.session() == module_session) return true;
  module_state = SOUND_IS_FAILED;
  module_error = EVO_E_SESSION;
  return false;
}
int module_data(const os_request& r, uint32_t ret[4]) {
  static uint8_t data[4096];
  for (uint32_t done = 0; done < r.in_size; ) {
    const uint32_t part = r.in_size - done < sizeof data ? r.in_size - done : sizeof data;
    const int got = os_fetch(r.token, done, data, part);
    if (got < 0) return got;
    const uint8_t result = gs.feed(data, part);
    if (result != EVO_OK) return module_step(result, 0, ret);
    done += part;
  }
  return OS_OK;
}

int find(uint32_t ret[4]) {
  const uint32_t session = orders.session();
  if (!session) { ret[0] = EVO_E_SESSION; return OS_E_IO; }
  if (session != cards_session) {
    if (owner) return OS_E_FULL;            // искать карты можно, только пока ничего не играет
    const uint8_t result = find_cards(orders, cards);
    if (result != EVO_OK) return status_of(result, ret);
    cards_session = session;
  }
  ret[0] = cards.cards; ret[1] = cards.ay_count; ret[2] = cards.gs_pages;
  return OS_OK;
}

int state(uint32_t ret[4]) {
  if (!module_open) {
    const Music::View& v = music.view();
    ret[0] = v.state | v.error << 16; ret[1] = v.position; ret[2] = v.missed; ret[3] = music.room();
    return OS_OK;
  }
  if (module_state == SOUND_IS_PLAYING && module_alive()) {
    uint8_t position = 0, row = 0;
    const uint8_t result = gs.where(position, row);
    if (result != EVO_OK) { module_state = SOUND_IS_FAILED; module_error = result; }
    ret[1] = position * 64u + row;
  }
  ret[0] = module_state | module_error << 16;
  return OS_OK;
}

constexpr int answer_later = 1;

int handle(const os_request& r, uint32_t ret[4]) {
  if (r.code == SOUND_CARDS) return find(ret);
  if (r.code == SOUND_STATE) return state(ret);
  if (r.code < SOUND_OPEN || r.code > SOUND_GS_START) return OS_E_NO_OPERATION;
  if (owner && owner != r.client) return OS_E_FULL;
  switch (r.code) {
    case SOUND_OPEN: {
      close_sound();
      const uint8_t result = music.open(static_cast<uint8_t>(r.arg[0]), r.arg[1], r.arg[2]);
      if (result == EVO_OK) owner = r.client;
      return status_of(result, ret);
    }
    case SOUND_GS_OPEN:
      close_sound();
      module_session = orders.session();
      if (!module_session) { ret[0] = EVO_E_SESSION; return OS_E_IO; }
      owner = r.client;
      module_open = true;
      return module_step(gs.begin(), SOUND_IS_PAUSED, ret);
  }
  if (!owner) return OS_E_BAD_VALUE;        // сначала открыть
  if (r.code == SOUND_CLOSE) { close_sound(); return OS_OK; }
  if (module_open) {
    if (!module_alive()) { ret[0] = module_error; return OS_E_IO; }
    switch (r.code) {
      case SOUND_GS_DATA: return module_data(r, ret);
      case SOUND_GS_START: return module_step(gs.finish(), SOUND_IS_PLAYING, ret);
      case SOUND_PLAY: return module_state == SOUND_IS_PLAYING ? static_cast<int>(OS_OK) : module_step(gs.resume(), SOUND_IS_PLAYING, ret);
      case SOUND_PAUSE: return module_state == SOUND_IS_PAUSED ? static_cast<int>(OS_OK) : module_step(gs.pause(), SOUND_IS_PAUSED, ret);
    }
    return OS_E_BAD_VALUE;
  }
  if (music.view().state == SOUND_IS_FAILED) { ret[0] = music.view().error; return OS_E_IO; }
  switch (r.code) {
    case SOUND_PLAY: return status_of(music.play(), ret);
    case SOUND_PAUSE: return status_of(music.pause(), ret);
    case SOUND_MEMORY: {
      static uint8_t data[4096];
      for (uint32_t done = 0; done < r.in_size; ) {
        const uint32_t part = r.in_size - done < sizeof data ? r.in_size - done : sizeof data;
        const int got = os_fetch(r.token, done, data, part);
        if (got < 0) return got;
        const uint8_t result = music.memory(r.arg[0] + done, data, part);
        if (result != EVO_OK) return status_of(result, ret);
        done += part;
      }
      return OS_OK;
    }
    case SOUND_PUT:
      if (!r.in_size || r.in_size % sizeof(sound_item)) return OS_E_BAD_VALUE;
      if (waiting.token) return OS_E_FULL;
      waiting = {r.token, r.in_size, 0};
      return answer_later;
  }
  return OS_E_BAD_VALUE;
}

}  // namespace

int main() {
  const int port = os_serve("evo.sound");
  if (!orders.open() || port < 0) return 1;
  uint32_t pumped = 0;
  for (;;) {
    const uint32_t state = music.view().state;
    const bool active = state == SOUND_IS_PLAYING || state == SOUND_IS_PAUSED;
    const uint32_t since = env::millis() - pumped;
    os_request r;
    if (os_receive(port, &r, nullptr, 0, !active ? OS_FOREVER : since < pump_time ? pump_time - since : 0) == OS_OK) {
      if (r.code == OS_CODE_DISCONNECT) {
        if (r.client == owner) { waiting = {}; close_sound(); }
        continue;
      }
      if (r.passed > 0) os_close(r.passed);
      uint32_t ret[4] = {};
      const int status = handle(r, ret);
      if (status != answer_later) os_reply(r.token, status, ret, nullptr, 0);
    }
    if (active && env::millis() - pumped >= pump_time) {
      music.pump();
      pumped = env::millis();
    }
    feed();
  }
}
