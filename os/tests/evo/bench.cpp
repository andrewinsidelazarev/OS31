// Код служб evodisk, evosound и evoinput как библиотека для ПК.
//
// Это не копия и не модель: компилируются те же файлы, что идут в модули ОС. Подменено только окружение (env.hpp): время
// и ожидание — функции стенда (bench.py). Приказы Evo они отдают службе evo — она в соседней библиотеке, link/, — а на том
// конце провода — настоящая программа OS.SPG в эмуляторе Z80.
//
// Поток на стенде один: пока служба ждёт ответа Evo, стенд двигает время Evo.
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <memory>
#include "decode.hpp"
#include "disk.hpp"
#include "env.hpp"
#include "gs.hpp"
#include "module.hpp"
#include "music.hpp"
#include "orders.hpp"

#define API extern "C" __declspec(dllexport)

struct Callbacks {
  uint32_t (*millis)();
  void (*wait)(uint32_t ms, int signal);                 // signal — вернуться раньше, если позвали raised
  void (*raised)();
  void (*log)(int level, const char* text);
  void* wire[7];                                         // кадры и контроллер SPI: их зовёт служба evo
  void (*item)(int device, const input_item* item);     // evoinput говорит службе input: что нажато и куда сдвинуто
};
static Callbacks call;
// Служба evo: её функции, link/src/lib.rs. Первый параметр — она сама.
struct Link {
  void* self;
  int (*order)(void*, uint8_t code, const uint8_t* data, uint32_t size, uint8_t* answer, uint32_t capacity, uint32_t* got, uint32_t session);
  int (*read)(void*, uint8_t device, uint32_t sector, uint32_t count, uint8_t* data, uint32_t session);
  int (*write)(void*, uint8_t device, uint32_t sector, uint32_t count, const uint8_t* data, uint32_t session);
  int (*store)(void*, uint8_t device, uint32_t sector, uint32_t count, const uint8_t* data, uint32_t session);
  void (*state)(void*, uint32_t* out);
};
static Link evo_service;

// ---- окружение ----

static int locks;                                        // взято замков: ждать с замком в руках нельзя
static void die(const char* text) { fprintf(stderr, "стенд: %s\n", text); abort(); }

namespace env {
uint32_t millis() { return call.millis(); }
void sleep(uint32_t ms) { if (locks) die("сон под замком"); call.wait(ms, 0); }
void print(int level, const char* format, ...) {
  char text[512];
  va_list arguments;
  va_start(arguments, format);
  vsnprintf(text, sizeof text, format, arguments);
  va_end(arguments);
  call.log(level, text);
}
void Mutex::lock() { if (state_++) die("замок берут второй раз"); ++locks; }
void Mutex::unlock() { if (--state_) die("замок отдают, не взяв"); --locks; }
void Signal::raise() { ++raised_; call.raised(); }
void Signal::wait(uint32_t ms) {
  if (locks) die("ожидание под замком");
  if (raised_ == seen_) call.wait(ms, 1);
  seen_ = raised_;
}
}  // namespace env

// ---- части служб, соединённые так же, как в ОС ----

using namespace evo;

struct Service : Orders {                                // то же, что Remote в ОС: приказы исполняет служба evo
  uint8_t order(uint8_t code, const uint8_t* data, size_t size, uint8_t* answer, size_t capacity, size_t* answered, uint32_t session) override {
    if (locks) die("приказ под замком");
    uint32_t got = 0;
    const int result = evo_service.order(evo_service.self, code, data, static_cast<uint32_t>(size), answer, static_cast<uint32_t>(capacity), &got, session);
    if (answered) *answered = got;
    return static_cast<uint8_t>(result);
  }
  uint8_t read(uint8_t device, uint32_t sector, uint32_t count, uint8_t* data, uint32_t session) override {
    if (locks) die("чтение под замком");
    return static_cast<uint8_t>(evo_service.read(evo_service.self, device, sector, count, data, session));
  }
  uint8_t write(uint8_t device, uint32_t sector, uint32_t count, const uint8_t* data, uint32_t session) override {
    if (locks) die("запись под замком");
    return static_cast<uint8_t>(evo_service.write(evo_service.self, device, sector, count, data, session));
  }
  uint8_t store(uint8_t device, uint32_t sector, uint32_t count, const uint8_t* data, uint32_t session) override {
    if (locks) die("запись под замком");
    return static_cast<uint8_t>(evo_service.store(evo_service.self, device, sector, count, data, session));
  }
  State state() override {
    uint32_t s[4];
    evo_service.state(evo_service.self, s);
    return {s[0], static_cast<uint8_t>(s[1]), static_cast<uint16_t>(s[2]), s[3]};
  }
};
struct Bench : Decoder::Sink {                           // Sink — то же, что делает служба evoinput
  Service agent;
  Disk disk{agent};
  Music music{agent};
  Module module{agent};
  Song* song = &music;                                   // выбирает music_open, как SOUND_OPEN
  Decoder decoder;
  bool known[Decoder::Count] = {};                       // об этих устройствах уже говорили

  void on_session() { decoder.reset(); for (int i = 0; i < Decoder::Count; ++i) if (known[i]) item(i, {}); }
  void on_input(const uint8_t* data, size_t size) { decoder.frame(data, size, *this); }
  void item(int device, const input_item& item) override { known[device] = true; call.item(device, &item); }
};
static std::unique_ptr<Bench>& g = *new std::unique_ptr<Bench>;  // жив до самого конца программы

API void bench_new(const Callbacks* calls, const Link* link) {
  g.reset();
  call = *calls;
  evo_service = *link;
  locks = 0;
  g.reset(new Bench);
}

// ---- что служба evo рассказывает службе evoinput ----
API void bench_input(const uint8_t* data, uint32_t size) { g->on_input(data, size); }
API void bench_session() { g->on_session(); }

// ---- диск ----
API int disk_open(uint8_t device) { return g->disk.open(device); }
API int disk_check() { return g->disk.check(); }
API int disk_get(uint32_t sector, uint32_t count, uint8_t* data) { return g->disk.read(sector, count, data); }
API int disk_fast_read(uint32_t sector, uint32_t count, uint8_t* data) { return g->disk.read(sector, count, data, false, true); }
API int disk_direct(uint32_t sector, uint32_t count, uint8_t* data) { return g->disk.read(sector, count, data, true); }
API int disk_smart(block_smart* report) { return g->disk.smart(*report); }
API int disk_put(uint32_t sector, uint32_t count, const uint8_t* data) { return g->disk.write(sector, count, data); }
API int disk_sync() { return g->disk.sync(); }
API void disk_writable(int on) { g->disk.set_writable(on != 0); }
API uint32_t disk_sectors() { return g->disk.sectors(); }
API const char* disk_model() { return g->disk.model(); }
API int disk_ready() { return g->disk.ready(); }
API int disk_has_cache() { return g->disk.has_cache(); }
API void disk_stats(uint32_t* out) { memcpy(out, &g->disk.stats(), sizeof(Disk::Stats)); }

// ---- ячейки часов и NVRAM ----
API int cells_get(const uint8_t* cells, int count, uint8_t* out) { return g->agent.cells_get(cells, count, out); }
API int cells_set(const uint8_t* pairs, int count) { return g->agent.cells_set(pairs, count); }

// ---- звук ----
API int cards_find(uint8_t* out) {
  Cards found = {};
  const int result = find_cards(g->agent, found);
  out[0] = found.cards; out[1] = found.ay_count; out[2] = found.gs_pages; out[3] = found.blind; out[4] = found.old;
  return result;
}
API int music_open(int cards, uint32_t rate, uint32_t period) {
  g->song->stop();
  g->song = cards == EVO_CARD_GS ? static_cast<Song*>(&g->module) : &g->music;
  return g->song->open(static_cast<uint8_t>(cards), rate, period);
}
API int music_memory(uint32_t address, const uint8_t* data, uint32_t size) { return g->music.memory(address, data, size); }
// Сколько записей принято; остальные — в следующий раз.
API uint32_t music_put(const sound_item* items, uint32_t count) {
  uint32_t taken = 0;
  while (taken < count && g->song->put(items[taken])) ++taken;
  g->song->fill(false);
  return taken;
}
API void music_level(uint32_t percent) { g->music.level(percent); g->module.level(percent); }
API int music_play() { return g->song->play(); }
API int music_pause() { return g->song->pause(); }
API int music_flush() { return g->song->flush(); }
API void music_stop() { g->song->stop(); }
API int music_pump() { return g->song->pump(); }
API void music_view(uint32_t* out) { memcpy(out, &g->song->view(), sizeof(Song::View)); out[4] = g->song->room(); }
