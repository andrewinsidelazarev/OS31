// Карта microSD и мост к ней в ядре Tang — на ПК. По ту сторону линии LINK стоит всё, что есть на плате: регистры и буферы моста
// (tang/shared/rtl/fb_sdspi.sv) и карта в режиме SPI, байт за байтом. Модель строгая: занятая карта ничего не слышит, суммы сверяет,
// посреди серии понимает только «стоп», чужих команд не прощает.
//
// Карта — та же, на которой проверен драйвер прошивки ESP32-S3; мост — с адресами ядра ОС.
#include <stdint.h>
#include <string.h>
#include <algorithm>
#include <chrono>
#include <deque>
#include <map>
#include <mutex>
#include <string>
#include <utility>
#include <vector>

namespace {

uint16_t crc16(const uint8_t* d, size_t n) {
  uint16_t crc = 0;
  while (n--) {
    crc ^= *d++ << 8;
    for (int i = 0; i < 8; ++i) crc = crc & 0x8000 ? crc << 1 ^ 0x1021 : crc << 1;
  }
  return crc;
}
uint8_t crc7(const uint8_t* d, size_t n) {
  uint8_t crc = 0;
  while (n--) for (uint8_t b = *d++, i = 0; i < 8; ++i, b <<= 1) crc = crc << 1 ^ ((b ^ crc) & 0x80 ? 0x12 : 0);
  return crc | 1;
}

// Время модели, нс: идёт с каждым байтом SPI и с каждым обменом LINK.
uint64_t now_ns;
constexpr uint64_t link_ns = 40'000;

// Всё, что настраивает и о чём спрашивает проверка, — числа с именами.
std::map<std::string, int64_t> set;
int64_t& of(const char* name) { return set[name]; }
// Счётчик до помехи: 0 — сейчас, меньше нуля — помехи нет.
bool due(const char* name) { int64_t& n = of(name); return n >= 0 && n-- == 0; }

struct Card {
  uint32_t sectors = 0;
  bool sdhc = true;                              // false — старая карта: CMD8 не знает, адрес в байтах
  std::vector<uint8_t> image;
  std::deque<uint8_t> q;                         // что карта сейчас отдаёт
  uint8_t cmd[6] = {};
  int cn = 0, acmd41 = 0, wstate = 0, wn = 0;    // wstate: 1 — ждёт блок, 2 — принимает; 3 и 4 — то же в серии; 5 — ждёт CMD12
  uint32_t wblk = 0, sblk = 0;
  uint8_t wbuf[514] = {}, r2 = 0;
  bool idle = true, app = false, cs = false, streaming = false, ending = false, crc_on = false, native = true;
  uint64_t busy_until = 0;
  std::vector<uint32_t> written;                 // куда карта записала — по порядку
  std::vector<std::pair<uint32_t, std::vector<uint8_t>>> undo;  // принятое, но не дописанное: без питания оно пропадает

  uint8_t* at(uint32_t b) { return &image[size_t{b} * 512]; }
  void push(uint8_t b) { q.push_back(b); }

  void reboot() {
    while (!undo.empty()) { memcpy(at(undo.back().first), undo.back().second.data(), 512); undo.pop_back(); }
    q.clear();
    cn = wstate = 0;
    r2 = 0;
    streaming = ending = app = crc_on = false;
    busy_until = 0;
    of("dead_at") = -1;
    idle = native = true;
  }
  void hold(bool stop) {                         // карта пишет свою flash
    uint64_t ns = 13'000;
    if (stop ? of("long_stop") != 0 : of("accepted") == of("long_at")) { ns = of("long_ns"); if (stop) of("long_stop") = 0; }
    if (!stop && of("accepted") == of("dead_at")) ns = UINT64_MAX / 2;
    if (of("gap")) push(0xFF);
    busy_until = now_ns + ns;
  }
  void push_data(const uint8_t* d, uint32_t block) {
    push(0xFE);
    const uint16_t crc = crc16(d, 512);
    uint8_t copy[512];
    memcpy(copy, d, 512);
    if (of("corrupt_block") == block && of("corrupt_times") > 0) { --of("corrupt_times"); copy[200] ^= 4; }
    if (due("corrupt_after")) copy[100] ^= 0x40;
    for (const uint8_t b : copy) push(b);
    push(crc >> 8);
    push(crc & 0xFF);
  }
  void push_block(uint32_t b) {                  // следующий блок серии
    for (int k = 0; k < 40; ++k) push(0xFF);
    if (b >= sectors) { push(0x08); ending = true; return; }
    push_data(at(b), b);
  }
  void push_register(const uint8_t* d) {
    push(0x00);
    for (int k = 0; k < 4; ++k) push(0xFF);
    push(0xFE);
    const uint16_t crc = crc16(d, 16);
    const bool spoil = of("bad_registers") > 0 && of("divider") < of("slow_enough");
    for (int k = 0; k < 16; ++k) push(d[k] ^ (spoil && k == 3));
    push(crc >> 8);
    push(crc & 0xFF);
  }
  bool take() {                                  // блок принят целиком
    if (due("garble_block")) wbuf[77] ^= 0x20;
    const bool bad = uint16_t(wbuf[512] << 8 | wbuf[513]) != crc16(wbuf, 512);
    if (bad && crc_on) ++of("crc_rejects");
    if (bad && !crc_on) ++of("bad_taken");
    if ((bad && crc_on) || due("refuse_block") || wblk >= sectors) { push(0xEB); return false; }
    if (of("wear_fault") && !--of("wear_fault")) {
      r2 = 0x04;                                 // не записалось внутри карты: узнать об этом можно только по CMD13
    } else {
      undo.emplace_back(wblk, std::vector<uint8_t>(at(wblk), at(wblk) + 512));
      memcpy(at(wblk), wbuf, 512);
    }
    written.push_back(wblk);
    ++of("accepted");
    push(0xE5);
    hold(false);
    return true;
  }
  uint8_t pop() {
    if (q.empty() && streaming) push_block(sblk++);
    if (q.empty()) return 0xFF;
    const uint8_t b = q.front();
    q.pop_front();
    if (ending && q.empty()) { ending = streaming = false; ++of("past_end"); }
    return b;
  }
  void command() {
    const uint8_t index = cmd[0] & 0x3F;
    const uint32_t arg = uint32_t{cmd[1]} << 24 | cmd[2] << 16 | cmd[3] << 8 | cmd[4];
    const bool intact = crc7(cmd, 5) == cmd[5];
    if (native && (index != 0 || !intact)) return;  // только что включена: до CMD0 она не в режиме SPI
    const uint8_t r1 = idle;
    if ((index == 0 || index == 8) && !intact) { push(0xFF); push(0x08 | r1); return; }
    if (idle && (index == 12 || (index >= 16 && index <= 25))) { push(0xFF); push(0x05); return; }
    if (streaming && index != 12) { ++of("deaf"); return; }
    if (wstate == 5) { if (index != 12) return; wstate = 0; }
    if (!intact && crc_on && index != 12) { push(0xFF); push(0x08 | r1); app = false; ++of("crc_rejects"); return; }
    if (index == 12) {                           // чего карта не отдала — пропадает; потом байт мусора
      if (streaming) ++of("stops");
      ending = streaming = false;
      q.clear();
      push(0x3C);
    }
    push(0xFF);
    if (std::exchange(app, false) && index == 41) {
      if (++acmd41 >= of("acmd41")) idle = false;
      push(idle);
      return;
    }
    const uint32_t block = sdhc ? arg : arg / 512;
    const bool good = block < sectors && (sdhc || arg % 512 == 0);
    switch (index) {
      case 0: idle = true; native = crc_on = false; acmd41 = 0; push(1); break;
      case 59: if (of("no_crc")) { push(4 | r1); break; } crc_on = arg & 1; push(r1); break;
      case 13: push(0); push(r2); r2 = 0; break;
      case 10: {
        uint8_t cid[16] = {0x27, 'P', 'H', 'S', 'D', '1', '6', 'G', 0x30};
        for (int k = 0; k < 4; ++k) cid[9 + k] = uint8_t(of("serial") >> (24 - 8 * k));
        push_register(cid);
        break;
      }
      case 8: if (!sdhc) { push(5); break; } push(r1); push(0); push(0); push(arg >> 8 & 15); push(arg & 0xFF); break;
      case 55: app = true; push(r1); break;
      case 58: push(r1); push(sdhc ? 0xC0 : 0x80); push(0xFF); push(0x80); push(0); break;
      case 16: push(r1); break;
      case 9: {
        uint8_t csd[16] = {};
        if (sdhc) {
          const uint32_t c = sectors / 1024 - 1;
          csd[0] = 0x40; csd[5] = 0x59; csd[7] = c >> 16 & 0x3F; csd[8] = c >> 8 & 0xFF; csd[9] = c & 0xFF;
        } else {
          const uint32_t c = sectors / 512 - 1;  // блок 512, множитель 7
          csd[5] = 9; csd[6] = c >> 10 & 3; csd[7] = c >> 2 & 0xFF; csd[8] = (c & 3) << 6; csd[9] = 3; csd[10] = 0x80;
        }
        push_register(csd);
        break;
      }
      case 17:
        ++of("cmd17");
        push(0);
        for (int k = 0; k < 40; ++k) push(0xFF);
        if (good) push_data(at(block), block); else push(0x08);
        break;
      case 18: ++of("cmd18"); push(0); streaming = true; sblk = block; break;
      case 12: push(sblk > sectors ? 0x40 : 0); sblk = 0; for (int k = 0; k < 6; ++k) push(0); break;  // и «занята»
      case 24: ++of("cmd24"); push(0); wstate = 1; wblk = block; break;
      case 25: ++of("cmd25"); push(0); wstate = 3; wblk = block; break;
      default: push(4 | r1); break;
    }
  }
  void got(uint8_t b) {
    if (wstate == 1) { if (b == 0xFE) { wstate = 2; wn = 0; } return; }
    if (wstate == 3) {
      if (b == 0xFC) { wstate = 4; wn = 0; }
      if (b == 0xFD) { wstate = 0; push(0xFF); hold(true); }
      return;
    }
    if (wstate == 2 || wstate == 4) {
      wbuf[wn++] = b;
      if (wn < 514) return;
      if (wstate == 2) { wstate = 0; take(); return; }
      wstate = 3;
      if (take()) ++wblk; else if (of("stop_by_command")) wstate = 5;  // одним картам после ошибки мало маркера «стоп»
      return;
    }
    if (cn == 0) { if ((b & 0xC0) == 0x40) { cmd[0] = b; cn = 1; } return; }
    cmd[cn++] = b;
    if (cn < 6) return;
    cn = 0;
    if (due("garble_command")) cmd[3] ^= 0x10;   // бит адреса
    command();
  }
  uint8_t exchange(uint8_t in) {
    if (!of("present") || !cs) return 0xFF;
    if (q.empty() && now_ns < busy_until) { of("talked_busy") += in != 0xFF; return 0; }
    if (wstate == 0 && q.empty()) undo.clear();  // свободна и вне серии — всё дописала
    const uint8_t out = pop();
    got(in);
    return out;
  }
} card;

// Долгую занятость карты мост ждёт и по настоящим часам: сколько терпеть, служба решает по ним.
// Приказ мосту «идёт» от записи до второго взгляда на STAT; первый застаёт мост занятым. Исполняется он при втором — с тем, что к тому
// времени лежит в буфере: кадр, записанный поверх передаваемого, испортил бы блок. Место приёма портится сразу: читать его рано.
struct Bridge {
  uint32_t div = 92, ptr = 0, length = 514, tx[512] = {}, rx[512] = {}, pending = 0;
  bool cs = false, late = false, going = false, seen = false;
  uint8_t last = 0xFF;
  std::chrono::steady_clock::time_point ready;

  uint64_t byte_ns() const { return 8ULL * 2 * (div + 1) * 100'000 / 6075; }
  uint8_t swap(uint8_t b) { card.cs = cs; now_ns += byte_ns(); return card.exchange(b); }
  void store(uint32_t i, uint8_t b) {
    uint32_t& w = rx[(ptr + i / 4) & 511];
    if (i % 4 == 0) w = 0xFFFFFFFF;
    const int shift = 24 - 8 * int(i % 4);
    w = (w & ~(0xFFu << shift)) | uint32_t{b} << shift;
  }
  // Сколько байтов приказ BUSY прождёт занятую карту.
  uint64_t patience() const {
    if ((pending >> 20 & 7) != 4 || !cs || !of("present") || !card.q.empty() || now_ns >= card.busy_until) return 0;
    return std::min<uint64_t>((card.busy_until - now_ns) / byte_ns(), (pending & 0xFFFFF) - 1);
  }
  void begin(uint32_t order) {
    pending = order;
    going = true;
    seen = false;
    ready = std::chrono::steady_clock::now() + std::chrono::nanoseconds(patience() * byte_ns());
  }
  void run() {
    const uint32_t op = pending >> 20 & 7, n = pending & 0xFFFFF;
    late = false;
    now_ns += patience() * byte_ns();            // долгую занятость — не по байту
    for (uint32_t i = 0; i < n; ++i) {
      const uint8_t out = op == 0 ? uint8_t(tx[(ptr + i / 4) & 511] >> (24 - 8 * (i % 4))) : 0xFF;
      last = swap(out);
      if (op < 2) { store(i, last); continue; }
      if (op == 4 ? last != 0xFF : last == 0xFF) continue;
      if (op == 3 && last == 0xFE) for (uint32_t k = 0; k < length; ++k) store(k, swap(0xFF));
      return;
    }
    late = op >= 2;
  }
} bridge;

std::mutex lock;

}  // namespace

#define API extern "C" __declspec(dllexport)

API void model_new(uint32_t sectors, int sdhc) {
  std::lock_guard hold(lock);
  card = {};
  bridge = {};
  card.sectors = sectors;
  card.sdhc = sdhc;
  card.image.assign(size_t{sectors} * 512, 0);
  now_ns = 0;
  set.clear();
  for (const char* name : {"long_at", "dead_at", "corrupt_block", "corrupt_after", "garble_block", "garble_command", "refuse_block", "lose_order", "lose_data", "hurry", "noise_after", "refuse_link"}) of(name) = -1;
  of("present") = of("core") = 1;
  of("acmd41") = 2;
  of("serial") = 0x12345678;
}
API uint8_t* model_image() { return card.image.data(); }
API void model_set(const char* name, int64_t value) { std::lock_guard hold(lock); of(name) = value; }
API int64_t model_get(const char* name) { std::lock_guard hold(lock); return of(name); }
API void model_reboot() { std::lock_guard hold(lock); card.reboot(); }
// Ядро в Tang загрузили заново: регистры и буферы моста пусты, а карта осталась, где была.
API void model_reload() { std::lock_guard hold(lock); bridge = {}; }
API uint32_t model_written(uint32_t* to, uint32_t room) {
  std::lock_guard hold(lock);
  for (uint32_t i = 0; i < room && i < card.written.size(); ++i) to[i] = card.written[i];
  return static_cast<uint32_t>(card.written.size());
}
// В каком состоянии карта: 1 — вне серий и ничего не ждёт.
API int model_quiet() { std::lock_guard hold(lock); return card.wstate == 0 && !card.streaming; }
API int64_t model_time_us() { std::lock_guard hold(lock); return now_ns / 1000; }

API int model_read(uint32_t address, uint32_t* out, uint32_t count) {
  std::lock_guard hold(lock);
  now_ns += link_ns;
  ++of("link");
  if (due("refuse_link")) return 0;
  for (uint32_t i = 0; i < count; ++i) {
    const uint32_t at = address / 4 + i;
    out[i] = 0;
    if (at == 0) out[i] = 0x56444334;
    else if (at == 1) out[i] = of("core") ? 0x1001000A : 0x01010146;
    else if (!of("core")) out[i] = 0x01000000;   // другое ядро: по этим адресам у него своё
    else if (at == 0x18) out[i] = 6075u << 16 | bridge.cs << 8 | bridge.div;
    else if (at == 0x19) out[i] = bridge.length << 16 | bridge.ptr;
    else if (at == 0x1A) {
      if (bridge.going && (std::chrono::steady_clock::now() < bridge.ready || (!bridge.seen && !due("hurry")))) { bridge.seen = true; out[i] = 0x5D01u << 16 | bridge.last << 8 | bridge.late << 1 | 1; continue; }
      if (bridge.going) { bridge.going = false; bridge.run(); }
      out[i] = 0x5D01u << 16 | bridge.last << 8 | bridge.late << 1;
    }
    else if (at >= 0x800 && at < 0xA00) out[i] = bridge.rx[at - 0x800];
  }
  if (due("noise_after")) { out[of("link") % count] ^= 1u << of("link") % 32; of("noise_after") = of("noise_every") - 1; }  // линия испортила слово
  return 1;
}
API int model_write(uint32_t address, const uint32_t* in, uint32_t count) {
  std::lock_guard hold(lock);
  now_ns += link_ns;
  ++of("link");
  if (due("refuse_link")) return 0;
  if (!of("core")) { ++of("foreign"); return 1; }  // запись в чужое ядро
  const uint32_t first = address / 4;
  if (first >= 0x800 && first < 0xA00 && due("lose_data")) return 1;
  for (uint32_t i = 0; i < count; ++i) {
    const uint32_t at = first + i, w = in[i];
    if (at >= 0x800 && at < 0xA00) bridge.tx[at - 0x800] = w;
    else if (at == 0x18) { of("ctrl_busy") += bridge.going; bridge.div = w & 0xFF; bridge.cs = w >> 8 & 1; of("divider") = bridge.div; }
    else if (at == 0x19) { if (!bridge.going && !due("lose_order")) { bridge.ptr = w & 511; bridge.length = w >> 16 & 0x7FF; } }
    else if (at == 0x1A) {
      if (bridge.going || due("lose_order")) continue;
      bridge.begin(w);
      if ((w >> 20 & 7) == 3) for (uint32_t k = 0; k < (bridge.length + 3) / 4; ++k) bridge.rx[(bridge.ptr + k) & 511] = 0xDEADBEEF;
    } else ++of("strange");
  }
  return 1;
}
