// Служба evoinput: источник событий для службы input — клавиатура PS/2, мышь и джойстик Kempston на Evo.
//
// Клавиатура объявляется сразу: есть ли она, Evo не знает. Мышь и джойстик — когда от них пришло первое событие.
#include "decode.hpp"
#include "os.h"
#include "remote.hpp"

namespace {

using namespace evo;

class Source : public Decoder::Sink {
 public:
  int input = 0;
  void begin() { for (uint32_t& n : numbers_) n = 0; used_ = 0; number(Decoder::Keyboard); }
  void item(int device, const input_item& item) override {
    if (used_ == sizeof items_ / sizeof *items_) send();
    items_[used_] = item;
    items_[used_].device = number(device);
    ++used_;
  }
  // Всё отпущено: Evo сбросили.
  void release() { for (int i = 0; i < Decoder::Count; ++i) if (numbers_[i]) item(i, {}); }
  void send() {
    if (!used_) return;
    os_call call = {};
    call.code = INPUT_FEED;
    call.in = items_; call.in_size = used_ * sizeof *items_;
    used_ = 0;
    run(call);
  }
 private:
  // Служба input перезапустилась — устройств она уже не помнит: объявить заново.
  void run(os_call& call) {
    call.timeout_ms = OS_FOREVER;
    if (os_do_call(input, &call) == OS_E_RESTARTED) begin();
  }
  uint32_t number(int device) {
    if (numbers_[device]) return numbers_[device];
    static constexpr struct { uint8_t kind; const char* name; } known[Decoder::Count] = {
      {INPUT_KEYBOARD, "Evo keyboard"}, {INPUT_MOUSE, "Evo mouse"}, {INPUT_JOYSTICK, "Evo joystick"}};
    os_call call = {};
    call.code = INPUT_ATTACH;
    call.arg[0] = known[device].kind;
    call.arg[1] = device == Decoder::Keyboard ? INPUT_REPEATS : device == Decoder::Mouse ? INPUT_COARSE : 0;
    call.in = known[device].name; call.in_size = strlen(known[device].name);
    call.timeout_ms = OS_FOREVER;
    for (int attempt = 0; attempt < 2; ++attempt) {
      const int status = os_do_call(input, &call);
      if (status == OS_OK) return numbers_[device] = call.ret[0];
      if (status != OS_E_RESTARTED) break;
      for (uint32_t& n : numbers_) n = 0;
    }
    return 0;
  }
  uint32_t numbers_[Decoder::Count] = {}, used_ = 0;
  input_item items_[32];
};
Source source;
Decoder decoder;

}  // namespace

int main() {
  const int evo = os_open("evo");
  source.input = os_open("input");
  if (evo < 0 || source.input < 0) return 1;
  source.begin();
  static uint8_t frames[2048];
  uint32_t next = 0;
  for (;;) {
    os_call call = {};
    call.code = EVO_INPUT;
    call.arg[0] = next;
    call.out = frames; call.out_size = sizeof frames;
    call.timeout_ms = OS_FOREVER;
    const int status = os_do_call(evo, &call);
    if (status < 0 || call.ret[1]) {  // служба evo перезапустилась или часть кадров пропала: где что нажато, неизвестно
      decoder.reset();
      source.release();
      source.send();
      next = status < 0 ? 0 : next;
      if (status < 0) { if (status != OS_E_RESTARTED) os_sleep_ms(100); continue; }
    }
    next = call.ret[0];
    for (uint32_t at = 0; at + 2 <= call.out_done; ) {
      const uint32_t size = get16(frames + at);
      if (size) decoder.frame(frames + at + 2, size, source);
      else { decoder.reset(); source.release(); }
      at += 2 + size;
    }
    source.send();
  }
}
