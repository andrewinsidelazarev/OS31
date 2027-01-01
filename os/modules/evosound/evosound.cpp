// Служба evosound: музыка на звуковых картах Evo. Договор — в abi/evo_sound.h.
//
// Поток процессора здесь один. Пока музыка открыта, он не спит дольше pump_time: подливает Evo записей и смотрит, что сыграно.
#include "evo_sound.h"
#include "env.hpp"
#include "module.hpp"
#include "music.hpp"
#include "os.h"
#include "remote.hpp"

namespace {

using namespace evo;

constexpr uint32_t pump_time = 100;  // мс
constexpr uint32_t put_time = 200;   // мс: дольше этого одна SOUND_PUT службу не занимает — ждут и другие вызовы

Remote orders;
Music music(orders);
Module module(orders);
Song* song = &music;                 // что открыто последним

uint32_t owner;                      // чья сейчас музыка: номер связи клиента, 0 — ничья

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
  if (status == OS_E_IO) ret[0] = song->view().error;
  os_reply(waiting.token, status, ret, nullptr, 0);
  waiting = {};
}

// SOUND_PUT без ожидания: взять, что помещается сейчас. Ответ — сколько записей взято.
uint32_t put_now(const os_request& r) {
  uint32_t taken = 0;
  const uint32_t count = r.in_size / sizeof(sound_item), start = env::millis();
  while (taken < count && env::millis() - start < put_time) {
    const uint32_t part = count - taken < 256 ? count - taken : 256;
    if (os_fetch(r.token, taken * sizeof(sound_item), items, part * sizeof(sound_item)) < 0) break;
    uint32_t put = 0;
    while (put < part && song->put(items[put])) ++put;
    taken += put;
    song->fill(false);
    if (put < part) break;
  }
  return taken;
}

// Взять у задержанной SOUND_PUT столько, сколько помещается. true — взяла бы и ещё, но вышло время.
bool feed() {
  const uint32_t start = env::millis();
  while (waiting.token) {
    if (env::millis() - start >= put_time) return true;
    const uint32_t state = song->view().state;
    if (state != SOUND_IS_PLAYING && state != SOUND_IS_PAUSED) { end_waiting(state == SOUND_IS_FAILED ? OS_E_IO : OS_E_BAD_VALUE); break; }
    if (waiting.done == waiting.size) { end_waiting(OS_OK); break; }
    const uint32_t left = waiting.size - waiting.done, part = left < sizeof items ? left : sizeof items;
    const int got = os_fetch(waiting.token, waiting.done, items, part);
    if (got < 0) { waiting = {}; break; }  // клиент больше не ждёт
    uint32_t taken = 0;
    while (taken < part / sizeof(sound_item) && song->put(items[taken])) ++taken;
    waiting.done += taken * sizeof(sound_item);
    song->fill(false);
    if (taken < part / sizeof(sound_item) && !song->room()) break;  // места нет: дальше — в следующий раз
  }
  return false;
}

void set_level(uint32_t percent) {
  music.level(percent);
  module.level(percent);
}
// keep — хозяин тот же, и громкость прежняя.
void close_sound(bool keep = false) {
  end_waiting(OS_E_STOPPED);
  song->stop();
  owner = 0;
  if (!keep) set_level(100);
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
  ret[0] = cards.cards; ret[1] = cards.ay_count; ret[2] = cards.gs_pages; ret[3] = cards.blind | cards.old << 8;
  return OS_OK;
}

int state(uint32_t ret[4]) {
  const Song::View& v = song->view();
  ret[0] = v.state | v.error << 16; ret[1] = v.position; ret[2] = v.missed; ret[3] = song->room();
  return OS_OK;
}

constexpr int answer_later = 1;

int handle(const os_request& r, uint32_t ret[4]) {
  if (r.code == SOUND_CARDS) return find(ret);
  if (r.code == SOUND_STATE) return state(ret);
  if (r.code < SOUND_OPEN || r.code > SOUND_FLUSH) return OS_E_NO_OPERATION;
  if (owner && owner != r.client) return OS_E_FULL;
  if (r.code == SOUND_OPEN) {
    close_sound(owner == r.client);
    song = r.arg[0] == EVO_CARD_GS ? static_cast<Song*>(&module) : &music;
    const uint8_t result = song->open(static_cast<uint8_t>(r.arg[0]), r.arg[1], r.arg[2]);
    if (result == EVO_OK) owner = r.client;
    return status_of(result, ret);
  }
  if (!owner) return OS_E_BAD_VALUE;        // сначала открыть
  if (r.code == SOUND_CLOSE) { close_sound(); return OS_OK; }
  if (r.code == SOUND_LEVEL) {
    if (r.arg[0] > 100) return OS_E_BAD_VALUE;
    set_level(r.arg[0]);
    return OS_OK;
  }
  if (song->view().state == SOUND_IS_FAILED) { ret[0] = song->view().error; return OS_E_IO; }
  switch (r.code) {
    case SOUND_PLAY: return status_of(song->play(), ret);
    case SOUND_PAUSE: return status_of(song->pause(), ret);
    case SOUND_FLUSH: end_waiting(OS_E_STOPPED); return status_of(song->flush(), ret);
    case SOUND_MEMORY: {
      if (song != &music) return OS_E_BAD_VALUE;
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
      if (r.arg[0]) {
        ret[0] = put_now(r);
        if (song->view().state != SOUND_IS_FAILED) return OS_OK;
        ret[0] = song->view().error;
        return OS_E_IO;
      }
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
  bool hurry = false;                       // SOUND_PUT ждёт только нас
  for (;;) {
    const uint32_t state = song->view().state;
    const bool active = state == SOUND_IS_PLAYING || state == SOUND_IS_PAUSED;
    const uint32_t since = env::millis() - pumped;
    os_request r;
    if (os_receive(port, &r, nullptr, 0, !active ? OS_FOREVER : since < pump_time && !hurry ? pump_time - since : 0) == OS_OK) {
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
      song->pump();
      pumped = env::millis();
    }
    hurry = feed();
  }
}
