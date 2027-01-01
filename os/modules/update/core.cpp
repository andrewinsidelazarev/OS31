// Как узнать, то ли ядро в Tang.
//
// Читать слот целиком долго, и можно это, только пока Tang в TS-Config. Поэтому служба экрана при запуске берёт из слота образцы
// (SCREEN_SLOT), а мы берём такие же из своего файла. Разошёлся хоть один — ядра разные.
//
// Образцы совпали — это ещё не всё: ядра, у которых разнится, скажем, одна таблица, могли бы совпасть во всех образцах. Поэтому, записав
// ядро, служба запоминает его полную сумму в настройке update.tang.in: «образцы сумма». Пока образцы те же, в слоте лежит ровно этот файл.
//
// Предлагаем ядро один раз. Человек отказался или сам прислал другое — его выбор лежит в update.tang.kept: «образцы сумма», где образцы — что
// было в слоте, а сумма — какое ядро предлагали. Придёт с новой ОС новое ядро или в слоте окажется что-то третье — предложим снова.
#include "core.hpp"
#include <cstdio>
#include <cstdlib>
#include "files.h"
#include "screen.h"

namespace {

constexpr char in_key[] = "update.tang.in", kept_key[] = "update.tang.kept";
constexpr uint32_t room = 4096;                   // столько читаем за раз; образцы начинаются на границах таких кусков
static_assert(SCREEN_SLOT_STEP % room == 0 && SCREEN_SLOT_PIECE <= room);

os_mutex guard;
CoreFacts facts;
struct Own {                                      // файл этой ОС: меняет его только обновление, поэтому читаем один раз
  bool known;
  uint32_t size, sum, sample[SCREEN_SLOT_PLACES];
} own;

bool read_own() {
  if (own.known) return true;
  uint32_t ret[4];
  if (ask(files, FILES_OPEN, {FILES_FOR_READ}, core_file, sizeof core_file - 1, nullptr, 0, ret) != OS_OK) return false;
  const uint32_t number = ret[0];
  Own now = {};
  static uint8_t piece[room];
  bool good = true;
  for (uint32_t got = room; got == room; now.size += got) {
    good = ask(files, FILES_READ, {number, now.size}, nullptr, 0, piece, room, nullptr, &got) == OS_OK;
    if (!good) break;
    now.sum = crc32(now.sum, piece, got);
    const uint32_t place = now.size / SCREEN_SLOT_STEP;
    if (now.size % SCREEN_SLOT_STEP == 0 && place < SCREEN_SLOT_PLACES && got >= SCREEN_SLOT_PIECE) now.sample[place] = crc32(0, piece, SCREEN_SLOT_PIECE);
  }
  ask(files, FILES_CLOSE, {number});
  now.known = good && now.size;
  own = now;
  return own.known;
}

struct Slot { uint32_t sample[SCREEN_SLOT_PLACES], sum; };
bool read_slot(Slot& slot) {
  uint32_t got;
  if (ask(screen, SCREEN_SLOT, {}, nullptr, 0, slot.sample, sizeof slot.sample, nullptr, &got) != OS_OK || got != sizeof slot.sample) return false;
  slot.sum = crc32(0, reinterpret_cast<const uint8_t*>(slot.sample), sizeof slot.sample);
  return true;
}

// Настройка из двух чисел: образцы слота и сумма файла.
void put_pair(const char* key, uint32_t slot, uint32_t file) {
  char text[20], now[20];
  snprintf(text, sizeof text, "%08X %08X", static_cast<unsigned>(slot), static_cast<unsigned>(file));
  if (!get_setting(key, now, sizeof now) || strcmp(now, text)) put_setting(key, text);
}
// Сумма файла, если настройка — об этих образцах.
bool get_pair(const char* key, uint32_t slot, uint32_t& file) {
  char text[20], *end;
  if (!get_setting(key, text, sizeof text) || strtoul(text, &end, 16) != slot) return false;
  file = strtoul(end, nullptr, 16);
  return true;
}

bool same(const Slot& slot) {
  uint32_t file;
  if (get_pair(in_key, slot.sum, file)) return file == own.sum;
  // Дальше конца файла в слоте может лежать хвост прежнего ядра: он никому не мешает, и смотреть на него незачем.
  for (uint32_t i = 0; i < SCREEN_SLOT_PLACES && i * SCREEN_SLOT_STEP + SCREEN_SLOT_PIECE <= own.size; ++i) if (slot.sample[i] != own.sample[i]) return false;
  return true;
}

struct Locked { Locked() { os_lock(&guard); } ~Locked() { os_unlock(&guard); } };

}  // namespace

CoreFacts core_facts() {
  const Locked locked;
  Slot slot;
  uint32_t offered;
  facts.state = !read_own() || !read_slot(slot) ? UPDATE_TANG_UNKNOWN
                : same(slot)                    ? UPDATE_TANG_SAME
                : get_pair(kept_key, slot.sum, offered) && offered == own.sum ? UPDATE_TANG_KEPT : UPDATE_TANG_OTHER;
  return facts;
}

void core_keep() {
  const Locked locked;
  Slot slot;
  if (read_own() && read_slot(slot)) put_pair(kept_key, slot.sum, own.sum);
}

void core_written(uint32_t sum, bool good) {
  const Locked locked;
  ++facts.written;
  facts.good = good;
  Slot slot;
  if (!good || !read_slot(slot)) return;          // не вышло — в слоте прежнее, и всё, что мы о нём помним, верно
  put_pair(in_key, slot.sum, sum);
  // Прислали не то ядро, что пришло с ОС, — значит, так и хотели.
  if (read_own() && sum != own.sum) put_pair(kept_key, slot.sum, own.sum);
}
