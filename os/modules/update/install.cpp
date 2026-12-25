// Запись выпуска. Порядок такой, чтобы питание могло пропасть в любой миг: рабочую копию не трогаем вовсе, а другая
// становится годной последним действием, когда всё записанное уже прочитано обратно и сверено.
#include "install.hpp"
#include <initializer_list>
#include "files.h"
#include "light.hpp"
#include "sha256.hpp"
#include "trial.hpp"

namespace {

static_assert(sizeof(os_release) == 512 && sizeof(os_pack) == 48);
constexpr uint32_t piece = 32768;                 // пишем такими кусками: кратно сектору flash
alignas(4) uint8_t buffer[piece];
Light light;

uint32_t crc32(const uint8_t* data, uint32_t size) {
  uint32_t crc = ~0u;
  while (size--) {
    crc ^= *data++;
    for (int i = 0; i < 8; ++i) crc = crc >> 1 ^ (crc & 1 ? 0xEDB88320u : 0);
  }
  return ~crc;
}

// Читает источник и по дороге считает сумму всего файла.
struct Reader {
  Source& source;
  Sha256 sum;
  uint32_t taken = 0;

  Result exactly(uint8_t* to, uint32_t size) {
    for (uint32_t have = 0; have < size; ) {
      const int got = source.read(source.self, to + have, size - have);
      if (got < 0) return source.failure;
      if (!got) return bad(UPDATE_E_SHORT);
      sum.add(to + have, got);
      have += got;
      taken += got;
      progress(taken);
    }
    return {};
  }
};

Result check_head(const os_release& head, uint32_t size) {
  if (memcmp(head.magic, OS_RELEASE_MAGIC, sizeof head.magic) || crc32(reinterpret_cast<const uint8_t*>(&head), sizeof head - 4) != head.crc) return bad(UPDATE_E_NOT_RELEASE);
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

}  // namespace

Result install(Source& source, uint32_t size, const uint8_t* sha256) {
  static os_release head;
  light.begin();
  Reader reader{source, {}};
  Result result = reader.exactly(reinterpret_cast<uint8_t*>(&head), sizeof head);
  if (result.good()) result = check_head(head, size);
  if (!result.good()) return result;
  uint32_t total = sizeof head;
  for (uint32_t i = 0; i < head.count; ++i) total += head.part[i].size;
  set_phase(UPDATE_LOADING, total);
  os_print(OS_LOG_INFO, "installing version %s, build %08X, %u KB", head.version, static_cast<unsigned>(head.build), static_cast<unsigned>(total / 1024));
  if (ask(slots, SLOTS_PREPARE, {}) != OS_OK) return bad(UPDATE_E_FLASH);
  for (uint32_t i = 0; i < head.count; ++i) {
    const int which = part_of(head.part[i]);      // меньше нуля — часть, которой эта ОС ещё не знает: пропустить
    Sha256 sum;
    for (uint32_t at = 0, left = head.part[i].size; left; ) {
      const uint32_t now = left < piece ? left : piece;
      result = reader.exactly(buffer, now);
      if (!result.good()) return result;
      sum.add(buffer, now);
      light.show(LIGHT_WRITTEN);
      if (which >= 0 && ask(slots, SLOTS_WRITE, {static_cast<uint32_t>(which), at}, buffer, now) != OS_OK) return bad(UPDATE_E_FLASH);
      at += now;
      left -= now;
    }
    uint8_t got[32];
    sum.finish(got);
    if (memcmp(got, head.part[i].sha256, sizeof got)) return bad(UPDATE_E_SPOILED);
  }
  if (sha256) {
    uint8_t got[32];
    reader.sum.finish(got);
    if (memcmp(got, sha256, sizeof got)) return bad(UPDATE_E_SPOILED);
  }
  result = check_written(head);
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
  return change_over(info.version, info.build);
}
