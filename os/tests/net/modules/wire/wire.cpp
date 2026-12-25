// Мост для проверки сети на плате: адаптер link.wire, у которого вместо провода — кабель USB, а вместо сети — её
// модель на ПК (world.py).
//
//   ПК → плата: [B7][длина LE16][кадр][сумма]
//   плата → ПК: то же, но по три бита в байте, числами F8…FF. По этому же кабелю идёт журнал ОС, а в тексте UTF-8 таких
//   байтов не бывает: ПК отделяет одно от другого.
#include "link.h"
#include "os.h"
#include "serial.h"

namespace {

constexpr uint8_t mark = 0xB7;
constexpr uint32_t queue_limit = 256 * 1024;
constexpr uint8_t mac[6] = {0x02, 0x55, 0x53, 0x42, 0, 1};

int line, watcher;
os_mutex lock;
uint8_t queue[queue_limit];                      // принятые кадры, записями как в пачке
uint32_t queued, lost;

int talk(uint32_t code, const void* in, uint32_t in_size, void* out, uint32_t out_size, uint32_t* got) {
  os_call c = {};
  c.code = code;
  c.in = in; c.in_size = in_size;
  c.out = out; c.out_size = out_size;
  c.timeout_ms = OS_FOREVER;
  const int status = os_do_call(line, &c);
  if (got) *got = status == OS_OK ? c.out_done : 0;
  return status;
}

uint32_t record_size(uint32_t frame) { return frame + 2 + 3 & ~3u; }

void keep(const uint8_t* frame, uint32_t size) {
  os_lock(&lock);
  const bool first = !queued;
  if (queued + record_size(size) <= sizeof queue) {
    queue[queued] = static_cast<uint8_t>(size);
    queue[queued + 1] = static_cast<uint8_t>(size >> 8);
    memcpy(queue + queued + 2, frame, size);
    queued += record_size(size);
  } else {
    ++lost;
  }
  os_unlock(&lock);
  if (first && watcher) os_post(watcher, LINK_FRAMES, nullptr);
}

void listen(void*) {
  static uint8_t part[4096], frame[LINK_FRAME + 1];
  uint32_t place = 0, size = 0;                   // place: 0 — ждём начала, 1–2 — длина, дальше — кадр и сумма
  uint8_t sum = 0;
  for (;;) {
    uint32_t got;
    talk(SERIAL_READ, nullptr, 0, part, sizeof part, &got);
    for (uint32_t i = 0; i < got; ++i) {
      const uint8_t c = part[i];
      if (!place) { place = c == mark; continue; }
      if (place == 1) { size = c; place = 2; continue; }
      if (place == 2) {
        size |= c << 8;
        sum = 0;
        place = size >= 14 && size <= LINK_FRAME ? 3 : 0;
        continue;
      }
      const uint32_t at = place - 3;
      if (at < size) { frame[at] = c; sum += c; ++place; continue; }
      if (c == sum) keep(frame, size); else ++lost;
      place = 0;
    }
  }
}

void send(const uint8_t* frame, uint32_t size) {
  static uint8_t bytes[LINK_FRAME + 4], coded[(LINK_FRAME + 4) * 8 / 3 + 3];
  uint8_t sum = 0;
  bytes[0] = mark; bytes[1] = static_cast<uint8_t>(size); bytes[2] = static_cast<uint8_t>(size >> 8);
  for (uint32_t i = 0; i < size; ++i) { bytes[3 + i] = frame[i]; sum += frame[i]; }
  bytes[3 + size] = sum;
  uint32_t bits = 0, count = 0, ready = 0;
  for (uint32_t i = 0; i < size + 4; ++i) {
    bits = bits << 8 | bytes[i];
    for (count += 8; count >= 3; count -= 3) coded[ready++] = 0xF8 | (bits >> (count - 3) & 7);
  }
  if (count) coded[ready++] = 0xF8 | (bits << (3 - count) & 7);  // последняя тройка дополнена нулями
  for (uint32_t at = 0; at < ready; at += SERIAL_BLOCK) talk(SERIAL_WRITE, coded + at, ready - at < SERIAL_BLOCK ? ready - at : SERIAL_BLOCK, nullptr, 0, nullptr);
}

int serve(const os_request& r, const uint8_t* batch, uint32_t ret[4]) {
  switch (r.code) {
    case LINK_WATCH: watcher = r.passed; return OS_OK;
    case LINK_INFO:
      ret[0] = LINK_UP; ret[1] = lost;
      return os_store(r.token, 0, mac, sizeof mac);
    case LINK_SEND:
      for (uint32_t at = 0; at + 2 < r.in_size; ++ret[0]) {
        const uint32_t size = batch[at] | batch[at + 1] << 8;
        if (size > LINK_FRAME || at + 2 + size > r.in_size) return OS_E_BAD_VALUE;
        send(batch + at + 2, size);
        at += record_size(size);
      }
      return OS_OK;
    case LINK_TAKE: {
      os_lock(&lock);
      uint32_t size = 0;
      while (size < queued) {
        const uint32_t next = size + record_size(queue[size] | queue[size + 1] << 8);
        if (next > r.out_size) break;
        size = next;
        ++ret[0];
      }
      const int status = size ? os_store(r.token, 0, queue, size) : static_cast<int>(OS_OK);
      queued -= size;
      memmove(queue, queue + size, queued);
      os_unlock(&lock);
      return status;
    }
  }
  return OS_E_NO_OPERATION;
}

}  // namespace

int main() {
  line = os_open("serial.usb");
  const int port = os_serve("link.wire");
  static os_thread listener;
  if (line < 0 || port < 0 || os_thread_start(&listener, listen, nullptr, 8192, 8) < 0) return 1;
  alignas(4) static uint8_t batch[LINK_BATCH];
  for (;;) {
    os_request r;
    if (os_receive(port, &r, batch, sizeof batch, OS_FOREVER) < 0 || !r.token) continue;
    uint32_t ret[4] = {};
    const int status = serve(r, batch, ret);
    os_reply(r.token, status < 0 ? status : OS_OK, ret, nullptr, 0);
  }
}
