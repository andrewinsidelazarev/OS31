// Запись выпуска. Порядок такой, чтобы питание могло пропасть в любой миг: рабочую копию не трогаем вовсе, а другая
// становится годной последним действием, когда всё записанное уже прочитано обратно и сверено.
#include "install.hpp"
#include <cstdio>
#include <initializer_list>
#include "core.hpp"
#include "files.h"
#include "light.hpp"
#include "screen.h"
#include "sha256.hpp"
#include "system.hpp"
#include "trial.hpp"

namespace {

static_assert(sizeof(os_release) == 512 && sizeof(os_pack) == 48);
constexpr uint32_t piece = 32768;                 // пишем такими кусками: кратно сектору flash
alignas(4) uint8_t buffer[piece];
Light light;
SystemFiles system_files;                        // файлы для диска ОС из части system

bool is_system(const os_release_part& p) { return !strncmp(p.name, "system", sizeof p.name); }
// Что бы ни случилось по дороге, написанное рядом с прежними файлами не должно остаться лежать: убрать, если не дошли до конца.
struct Tidy { ~Tidy() { system_files.abandon(); } };

// Читает источник и по дороге считает сумму всего файла.
struct Reader {
  Source& source;
  Sha256 sum;
  uint32_t taken = 0;

  Result exactly(uint8_t* to, uint32_t size) {
    uint32_t have;
    const Result result = upto(to, size, have);
    return result.good() && have < size ? bad(UPDATE_E_SHORT) : result;
  }
  Result upto(uint8_t* to, uint32_t size, uint32_t& have) {  // сколько есть, но не больше size; меньше — источник кончился
    for (have = 0; have < size; ) {
      const int got = source.read(source.self, to + have, size - have);
      if (got < 0) return source.failure;
      if (!got) break;
      sum.add(to + have, got);
      have += got;
      taken += got;
      progress(taken);
    }
    return {};
  }
};

Result check_head(const os_release& head, uint32_t size) {
  if (memcmp(head.magic, OS_RELEASE_MAGIC, sizeof head.magic) || crc32(0, reinterpret_cast<const uint8_t*>(&head), sizeof head - 4) != head.crc) return bad(UPDATE_E_NOT_RELEASE);
  if (head.format != OS_RELEASE_FORMAT) return bad(UPDATE_E_NOT_RELEASE);
  if (strncmp(head.chip, OS_CHIP, sizeof head.chip)) return bad(UPDATE_E_OTHER_CHIP);
  if (head.layout != OS_FLASH_LAYOUT) return bad(UPDATE_E_OTHER_LAYOUT);
  slots_info info;
  if (ask(slots, SLOTS_INFO, {1}, nullptr, 0, &info, sizeof info) != OS_OK) return bad(UPDATE_E_FLASH);
  uint64_t total = sizeof head;
  bool found[2] = {};
  if (head.count > OS_RELEASE_PARTS || !memchr(head.version, 0, sizeof head.version)) return bad(UPDATE_E_NOT_RELEASE);
  for (uint32_t i = 0; i < head.count; ++i) {
    const os_release_part& p = head.part[i];
    total += p.size;
    for (int which : {SLOTS_MODULES, SLOTS_KERNEL}) {
      if (strncmp(p.name, which == SLOTS_KERNEL ? "kernel" : "modules", sizeof p.name)) continue;
      if (found[which] || !p.size || p.size > info.room[which]) return bad(UPDATE_E_NOT_RELEASE);
      found[which] = true;
    }
  }
  if (!found[0] || !found[1] || total > UINT32_MAX || (size && total != size)) return bad(UPDATE_E_NOT_RELEASE);
  return {};
}

// Версия «0.3.4» тремя числами в одном: сравнивать версии как строки нельзя — «0.10.0» вышла позже «0.9.0».
// Разбираем сами, без sscanf: он тянет в модуль команды процессора, которые на этом чипе в программах теряют данные (sdk/atomic.c).
uint32_t number_of(const char* version) {
  uint32_t part[3] = {};
  for (int i = 0; i < 3; ++i) {
    // Больше 1023 в одну часть не поместится. Такое число считаем за 1023: иначе «0.1024.0» вышло бы старее, чем «0.1.0».
    while (*version >= '0' && *version <= '9') { part[i] = part[i] * 10 + static_cast<uint32_t>(*version++ - '0'); if (part[i] > 1023) part[i] = 1023; }
    if (*version != '.') break;
    ++version;
  }
  return part[0] << 20 | part[1] << 10 | part[2];
}
// Выпуск старее той ОС, что работает сейчас? Такой не ставим: можно поставить новее или переставить ту же версию. Не узнали, какая работает, —
// не ставим тоже: сравнить не с чем, да и flash, которая не читается, писать рано.
Result check_age(const os_release& head) {
  slots_info now;
  if (ask(slots, SLOTS_INFO, {0}, nullptr, 0, &now, sizeof now) != OS_OK) return bad(UPDATE_E_FLASH);
  return number_of(head.version) < number_of(now.version) ? bad(UPDATE_E_OLDER) : Result{};
}

int part_of(const os_release_part& p) { return !strncmp(p.name, "kernel", sizeof p.name) ? SLOTS_KERNEL : !strncmp(p.name, "modules", sizeof p.name) ? SLOTS_MODULES : -1; }

Result check_written(const os_release& head) {    // прочитать flash обратно
  set_phase(UPDATE_CHECKING);
  for (uint32_t i = 0; i < head.count; ++i) {
    const os_release_part& p = head.part[i];
    const int which = part_of(p);
    if (which < 0) continue;
    Sha256 sum;
    for (uint32_t at = 0; at < p.size; ) {
      const uint32_t size = p.size - at < piece ? p.size - at : piece;
      if (ask(slots, SLOTS_READ, {static_cast<uint32_t>(which), at}, nullptr, 0, buffer, size) != OS_OK) return bad(UPDATE_E_FLASH);
      sum.add(buffer, size);
      at += size;
    }
    uint8_t got[32];
    sum.finish(got);
    if (memcmp(got, p.sha256, sizeof got)) return bad(UPDATE_E_FLASH);
  }
  return {};
}

Result change_over(const char* version, uint32_t build) {
  // Сперва записать, чего ждём от новой версии, потом велеть её запустить: иначе пробовать было бы не с чем сравнить.
  if (trial_expect(version, build) != OS_OK) return bad(UPDATE_E_FLASH);
  const int status = ask(slots, SLOTS_SWITCH, {});
  if (status == OS_OK) return {};
  trial_forget();
  return bad(status == OS_E_BAD_MODULE ? UPDATE_E_NOT_RELEASE : UPDATE_E_FLASH);
}

// ---- Ядро ОС для ПЛИС Tang ----

// Файл начинается как ядро ПЛИС: синхрослово и номер микросхемы. То ли это ядро, проверит служба экрана, когда получит его целиком.
bool is_core(const uint8_t* head, uint32_t size) {
  static constexpr uint8_t sync[] = {0xA5, 0xC3, 0x06, 0, 0, 0, 0, 0, 0x08, 0x1B};
  for (uint32_t i = 0; i + sizeof sync <= size && i < 64; ++i) if (!memcmp(head + i, sync, sizeof sync)) return true;
  return false;
}
Result send_core(Reader& reader, const uint8_t* head, uint32_t head_size, uint32_t size, const uint8_t* sha256) {
  // Сколько просить: из сети — не больше обещанного, иначе ждали бы того, чего нет; у файла размер неизвестен, читаем до конца.
  const auto want = [&](uint32_t place) { return size && size - place < piece ? size - place : piece; };
  if (size && size <= head_size) return bad(UPDATE_E_SHORT);
  uint32_t place = 0, have, whole = 0, ret[4] = {};
  memcpy(buffer, head, head_size);
  Result result = reader.upto(buffer + head_size, want(0) - head_size, have);
  have += head_size;
  int status = OS_OK;
  while (result.good() && status == OS_OK && have) {
    light.show(LIGHT_WRITTEN);
    whole = crc32(whole, buffer, have);
    status = ask(screen, SCREEN_CORE, {place, 0}, buffer, have);
    place += have;
    have = 0;
    if (status == OS_OK && want(place)) result = reader.upto(buffer, want(place), have);
  }
  if (!result.good()) return result;
  if (status == OS_OK) {
    uint8_t got[32];
    reader.sum.finish(got);
    if (size && place != size) return bad(UPDATE_E_SHORT);
    if (sha256 && memcmp(got, sha256, sizeof got)) return bad(UPDATE_E_SPOILED);
    result = save_disks();                        // пока в Tang другое ядро, её карты нет
    if (result.good()) result = still_protected();
    if (!result.good()) return result;
    set_phase(UPDATE_CORE);
    status = ask(screen, SCREEN_CORE, {place, 1}, nullptr, 0, nullptr, 0, ret);
  }
  if (status == OS_E_BUSY) return {OS_E_BUSY};
  if (status == OS_E_BAD_VALUE || status == OS_E_TOO_BIG) return bad(UPDATE_E_NOT_CORE);
  core_written(whole, status == OS_OK);
  if (status != OS_OK) return bad(UPDATE_E_CORE, status == OS_E_IO ? ret[0] : 0);
  result.core = true;
  result.more = ret[0];                           // SCREEN_CORE_UNTRIED: записано, но ещё не проверено
  return result;
}
Result install_core(Reader& reader, const uint8_t* head, uint32_t head_size, uint32_t size, const uint8_t* sha256) {
  set_phase(UPDATE_LOADING, size);
  carry_name(OS_TITLE " core", size);
  os_print(OS_LOG_INFO, "installing an OS core for Tang");
  const Result result = send_core(reader, head, head_size, size, sha256);
  if (!result.good()) ask(screen, SCREEN_CORE, {0, 0});  // присланное не пригодилось: пусть экран его забудет
  return result;
}

}  // namespace

Result install(Source& source, uint32_t size, const uint8_t* sha256) {
  static os_release head;
  light.begin();
  Reader reader{source, {}};
  Result result = reader.exactly(reinterpret_cast<uint8_t*>(&head), sizeof head);
  if (result.good() && is_core(reinterpret_cast<const uint8_t*>(&head), sizeof head)) return install_core(reader, reinterpret_cast<const uint8_t*>(&head), sizeof head, size, sha256);
  if (result.good()) result = check_head(head, size);
  if (result.good()) result = check_age(head);
  if (!result.good()) return result;
  // Нет места — сказать сразу, а не через две минуты, когда всё уже прислали и записали.
  for (uint32_t i = 0; i < head.count && result.good(); ++i) if (is_system(head.part[i])) result = SystemFiles::room(head.part[i].size);
  if (!result.good()) return result;
  uint32_t total = sizeof head;
  for (uint32_t i = 0; i < head.count; ++i) total += head.part[i].size;
  set_phase(UPDATE_LOADING, total);
  char title[48];
  snprintf(title, sizeof title, OS_TITLE " %s", head.version);
  carry_name(title, total);
  os_print(OS_LOG_INFO, "installing version %s, build %08X, %u KB", head.version, static_cast<unsigned>(head.build), static_cast<unsigned>(total / 1024));
  result = still_protected();
  if (!result.good()) return result;
  if (ask(slots, SLOTS_PREPARE, {}) != OS_OK) return bad(UPDATE_E_FLASH);
  system_files.begin();
  const Tidy tidy;
  for (uint32_t i = 0; i < head.count; ++i) {
    const int which = part_of(head.part[i]);      // меньше нуля — не для flash: файлы для диска ОС или часть, которой эта ОС ещё не знает
    const bool system = is_system(head.part[i]);
    Sha256 sum;
    for (uint32_t at = 0, left = head.part[i].size; left; ) {
      const uint32_t now = left < piece ? left : piece;
      result = reader.exactly(buffer, now);
      if (!result.good()) return result;
      sum.add(buffer, now);
      light.show(LIGHT_WRITTEN);
      if (which >= 0 && ask(slots, SLOTS_WRITE, {static_cast<uint32_t>(which), at}, buffer, now) != OS_OK) return bad(UPDATE_E_FLASH);
      if (system) {
        result = system_files.feed(buffer, now);
        if (!result.good()) return result;
      }
      at += now;
      left -= now;
    }
    uint8_t got[32];
    sum.finish(got);
    if (memcmp(got, head.part[i].sha256, sizeof got)) return bad(UPDATE_E_SPOILED);
    if (system) {
      result = system_files.end();
      if (!result.good()) return result;
    }
  }
  if (sha256) {
    uint8_t got[32];
    reader.sum.finish(got);
    if (memcmp(got, sha256, sizeof got)) return bad(UPDATE_E_SPOILED);
  }
  result = check_written(head);
  // После SLOTS_SWITCH отказ от сброса уже не отменит переключение. Диски проверяем до подмены файлов и копии ОС.
  if (result.good()) result = save_disks();
  if (result.good()) result = still_protected();
  // Файлы на диске ОС подменяем последними перед самым переключением: до этой строки на диске всё как было.
  if (result.good()) result = system_files.commit();
  return result.good() ? change_over(head.version, head.build) : result;
}

Result install_file(const char* path) {
  struct File { uint32_t number; uint64_t at; Source* source; } file = {};
  uint32_t ret[4];
  int status = ask(files, FILES_OPEN, {FILES_FOR_READ}, path, strlen(path), nullptr, 0, ret);
  if (status != OS_OK) return bad(UPDATE_E_FILE, static_cast<uint32_t>(-status));
  file.number = ret[0];
  Source source = {[](void* self, uint8_t* to, uint32_t size) -> int {
    File& f = *static_cast<File*>(self);
    uint32_t got;
    const int status = ask(files, FILES_READ, {f.number, static_cast<uint32_t>(f.at), static_cast<uint32_t>(f.at >> 32)}, nullptr, 0, to, size, nullptr, &got);
    if (status != OS_OK) { f.source->failure = bad(UPDATE_E_FILE, static_cast<uint32_t>(-status)); return -1; }
    f.at += got;
    return static_cast<int>(got);
  }, &file, {}};
  file.source = &source;
  const Result result = install(source, 0, nullptr);
  ask(files, FILES_CLOSE, {file.number});
  return result;
}

Result go_back() {
  slots_info info;
  if (ask(slots, SLOTS_INFO, {1}, nullptr, 0, &info, sizeof info) != OS_OK) return bad(UPDATE_E_FLASH);
  if (info.state != SLOTS_GOOD) return {OS_E_NOT_FOUND};
  Result saved = save_disks();
  if (saved.good()) saved = still_protected();
  return saved.good() ? change_over(info.version, info.build) : saved;
}
