// Звук: что программа прислала службе audio, то и должно прийти к ЦАП. Провода слушает проверочный драйвер dacwire.
#include <cstdlib>
#include "audio.h"
#include "check.hpp"
#include "os.h"

extern "C" const char enemy_begin[], enemy_end[];

namespace {

struct Frame { int32_t left, right; };
struct Short { int16_t left, right; };

int audio, wire;
uint32_t seed = 7;
uint32_t dice() { seed ^= seed << 13; seed ^= seed >> 17; return seed ^= seed << 5; }

int open_stream(uint32_t rate, uint32_t format, uint32_t ms) {
  os_call c = {};
  c.code = AUDIO_OPEN; c.arg[0] = rate; c.arg[1] = format; c.arg[2] = ms; c.timeout_ms = 5000;
  const int status = os_do_call(audio, &c);
  return status < 0 ? status : static_cast<int>(c.ret[0]);
}
uint32_t missed(uint32_t stream) {
  os_call c;
  return call(audio, AUDIO_STATE, c, stream) < 0 ? 999 : c.ret[3];
}

// Проиграть шум и сравнить его с тем, что пришло по проводам.
void check_exact(uint32_t rate, const char* rule) {
  constexpr uint32_t length = 20'000, spare = 18'000;
  static Short sent[length];
  static Frame got[length + spare];
  memset(got, 0, sizeof got);
  for (Short& frame : sent) { const uint32_t noise = dice(); frame = {static_cast<int16_t>(noise), static_cast<int16_t>(noise >> 16)}; }
  sent[0] = {1, 2};                               // начало звука узнать легко: до него — нули
  os_call c = {};
  const int stream = open_stream(rate, AUDIO_S16, 500);
  int status = stream < 0 ? stream : call(audio, AUDIO_WRITE, c, stream, got, rate / 8 * sizeof *sent);   // сначала тишина: пусть ЦАП включится
  os_sleep_ms(60);
  if (status >= 0) {
    c = {};
    c.code = 1; c.arg[0] = rate; c.arg[1] = length + spare; c.timeout_ms = 5000;
    status = os_do_call(wire, &c);
  }
  for (uint32_t done = 0; done < length && status >= 0; done += 4000) status = call(audio, AUDIO_WRITE, c, stream, sent + done, 4000 * sizeof *sent);
  if (status >= 0) status = call(audio, AUDIO_DRAIN, c, stream);
  os_sleep_ms(20);                                // звук дошёл, а слушатель на проводах забирает его кусками: последний ещё у него
  uint32_t same = 0, start = 0;
  if (status >= 0) {
    call(wire, 2, c);
    const uint32_t count = c.ret[0] < length + spare ? c.ret[0] : length + spare, real = c.ret[2] ? static_cast<uint32_t>(c.ret[1] * 100'000'000ull / c.ret[2]) : 0;   // в сотых долях герца
    call(wire, 4, c);
    for (uint32_t at = 0; at < count; at += 4000) call(wire, 3, c, at, nullptr, 0, got + at, (count - at < 4000 ? count - at : 4000) * sizeof *got);
    while (start < count && !got[start].left && !got[start].right) ++start;
    while (same < length && start + same < count && got[start + same].left == sent[same].left * 65536 && got[start + same].right == sent[same].right * 65536) ++same;
    os_print(OS_LOG_INFO, "        частота %lu,%02lu Гц", real / 100, real % 100);
    check(labs(static_cast<long>(real) - static_cast<long>(rate) * 100) < static_cast<long>(rate) / 20, "частота ЦАП верна до 0,05 %", real);
  }
  if (same != length) os_print(OS_LOG_INFO, "        сходится %lu кадров, начиная с %lu", static_cast<unsigned long>(same), static_cast<unsigned long>(start));
  check(same == length, rule, status < 0 ? status : static_cast<long>(same));
  call(audio, AUDIO_CLOSE, c, stream);
}

// Сколько работы успевают два потока с низшим приоритетом: занято ядро процессора чем-то ещё — успеют меньше.
volatile bool counting;
void count_up(void* argument) {
  uint32_t count = 0;
  while (counting) for (int i = 0; i < 1000; ++i) { count = count + 1; asm volatile("" : "+r"(count)); }
  *static_cast<uint32_t*>(argument) = count / 1000;
}
uint32_t spare(uint32_t ms) {
  uint32_t counts[2] = {};
  os_thread threads[2] = {};
  counting = true;
  for (int i = 0; i < 2; ++i) os_thread_start(&threads[i], count_up, &counts[i], 4096, 1);
  os_sleep_ms(ms);
  counting = false;
  for (os_thread& thread : threads) os_join(&thread, 1000);
  return counts[0] + counts[1];
}

// Поток с тоном: пишет, пока не велят закончить. Кадров в периоде 100, поэтому таблица одна на всё время.
struct Music { uint32_t rate; int stream; uint32_t missed; };
volatile bool playing;
void play(void* argument) {
  Music& music = *static_cast<Music*>(argument);
  static Short wave[2000];
  if (!wave[25].left) for (int i = 0; i < 2000; ++i) { const int x = i % 100; wave[i].left = wave[i].right = static_cast<int16_t>((x < 50 ? x * (50 - x) : (x - 50) * (x - 100)) * 5); }
  music.stream = open_stream(music.rate, AUDIO_S16, 500);
  os_call c;
  while (playing && music.stream > 0 && call(audio, AUDIO_WRITE, c, music.stream, wave, sizeof wave) >= 0) {}
  music.missed = missed(music.stream);
  call(audio, AUDIO_CLOSE, c, music.stream);
}

}  // namespace

void check_sound() {
  audio = os_open("audio");
  wire = os_open("dacwire");
  if (audio < 0 || wire < 0) { check(false, "звук проверить можно", audio < 0 ? audio : wire); return; }
  check_exact(48000, "звук доходит до ЦАП бит в бит");
  check_exact(44100, "и с частотой компакт-диска");
  check_exact(96000, "и с удвоенной");
  // Чего это стоит процессору.
  os_sleep_ms(2200);                              // ЦАП выключился
  const uint32_t whole = spare(500);
  Music music[4] = {{48000, 0, 0}, {44100, 0, 0}, {22050, 0, 0}, {32000, 0, 0}};
  os_thread players[4] = {};
  uint32_t left[3];
  static constexpr int counts[3] = {1, 2, 4};
  for (int turn = 0; turn < 3; ++turn) {
    playing = true;
    for (int i = 0; i < counts[turn]; ++i) os_thread_start(&players[i], play, &music[i], 16384, 4);
    os_sleep_ms(600);
    left[turn] = spare(500);
    playing = false;
    for (int i = 0; i < counts[turn]; ++i) os_join(&players[i], 3000);
  }
  const auto percent = [&](uint32_t rest) { return static_cast<long>(rest < whole ? (whole - rest) * 2000ull / whole : 0); };   // от одного ядра процессора, в десятых
  os_print(OS_LOG_INFO, "        звук занимает ядро процессора: один поток %ld.%ld %%, с пересчётом частоты %ld.%ld %%, четыре потока %ld.%ld %%", percent(left[0]) / 10, percent(left[0]) % 10,
           percent(left[1]) / 10, percent(left[1]) % 10, percent(left[2]) / 10, percent(left[2]) % 10);
  check(percent(left[2]) < 333, "четыре потока разных частот занимают меньше трети ядра процессора", percent(left[2]));
  // Музыка рядом с теми, кто занимает процессор целиком.
  int greedy[3];
  for (int& child : greedy) child = os_spawn(enemy_begin, enemy_end - enemy_begin, "burn", 4, nullptr);
  playing = true;
  os_thread_start(&players[0], play, &music[1], 16384, 4);
  os_sleep_ms(2000);
  playing = false;
  os_join(&players[0], 3000);
  for (const int child : greedy) { os_kill(child); os_wait(child, nullptr, 3000); os_close(child); }
  check(music[1].stream > 0 && music[1].missed == 0, "музыка не прерывается, когда процессор занят", music[1].stream > 0 ? static_cast<long>(music[1].missed) : music[1].stream);
  os_close(wire);
  os_close(audio);
}
