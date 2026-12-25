#include "disk.hpp"
#include <stdlib.h>
#include <string.h>
#include "env.hpp"

namespace evo {
namespace {

// Диск, который отказал трижды, вряд ли ответит и в четвёртый раз. А помеха на линии между Evo и ESP — случайность:
// данные на диске целы, и повторять стоит дольше.
constexpr int disk_tries = 3, line_tries = 10;

// Размер карты SD из CSD. У карт до 2 ГБ он сложен из трёх полей, у больших — одно число в кусках по 512 КБ.
uint32_t sd_sectors(const uint8_t* csd) {
  if (csd[0] >> 6 == 1) return (((csd[7] & 0x3Fu) << 16 | csd[8] << 8 | csd[9]) + 1) << 10;
  if (csd[0] >> 6 == 0) {
    const uint32_t size = (csd[6] & 3u) << 10 | csd[7] << 2 | csd[8] >> 6;
    const uint32_t multiplier = (csd[9] & 3u) << 1 | csd[10] >> 7;
    const uint32_t block = csd[5] & 15u;  // длина блока — 2^block байтов, от 512
    return block < 9 ? 0 : (size + 1) << (multiplier + 2 + block - 9);
  }
  return 0;
}

// Название диска: что не буква и не цифра — пробел, в конце пробелов нет. В ответе IDENTIFY буквы в каждом слове
// переставлены: swapped = 1.
void name_text(const uint8_t* from, size_t size, size_t swapped, char* to) {
  size_t end = 0;
  for (size_t i = 0; i < size; ++i) {
    const uint8_t c = from[i ^ swapped];
    to[i] = c >= 0x20 && c < 0x7F ? static_cast<char>(c) : ' ';
    if (to[i] != ' ') end = i + 1;
  }
  to[end] = 0;
}

bool disk_error(uint8_t e) { return e == EVO_E_SD_SILENT || e == EVO_E_SD_ANSWER || e == EVO_E_IDE_SILENT || e == EVO_E_IDE_ANSWER; }

}  // namespace

Disk::~Disk() { free(cache_); free(verify_); }

uint8_t Disk::fail(uint8_t error) {
  if (error != EVO_OK) { ++stats_.errors; stats_.last_error = error; }
  return error;
}

uint8_t Disk::identify(uint8_t device, Identity& identity, uint32_t session) {
  uint8_t answer[EVO_ANSWER];
  size_t size = 0;
  const uint8_t result = orders_.info(device, answer, sizeof answer, &size, session);
  if (result != EVO_OK) return result;
  identity = {};
  identity.kind = size ? answer[0] : 0;
  if (identity.kind == 1 && size == 2 + 16 + 16) {  // [1][вид адреса][CSD][CID]
    memcpy(identity.id, answer + 2 + 16, 16);
    identity.sectors = sd_sectors(answer + 2);
    identity.flush = true;
    return EVO_OK;
  }
  if (identity.kind == 2 && size == 1 + EVO_SECTOR) {  // [2][ответ IDENTIFY]
    const uint8_t* const words = answer + 1;
    memcpy(identity.id, words + 10 * 2, 20);        // слова 10–19 — серийный номер
    memcpy(identity.id + 20, words + 27 * 2, 40);   // слова 27–46 — модель
    identity.sectors = get32(words + 60 * 2);
    // Слово 83 годится, если его разряды 15–14 равны 01; разряд 12 — диск знает команду FLUSH CACHE. Прочим SYNC не
    // посылать: ответят ошибкой.
    identity.flush = (get16(words + 83 * 2) & 0xD000) == 0x5000;
    return EVO_OK;
  }
  return EVO_E_ORDER;
}

uint8_t Disk::open(uint8_t device) {
  opened_ = changed_ = suspect_ = dirty_ = false;
  for (Slot& slot : slots_) slot.count = 0;
  if (!cache_) cache_ = static_cast<uint8_t*>(malloc(slot_count * EVO_SECTORS * EVO_SECTOR));
  if (!verify_) verify_ = static_cast<uint8_t*>(malloc(EVO_SECTORS * EVO_SECTOR));
  if (!cache_ || !verify_) return fail(EVO_E_MEMORY);
  // Номер сеанса — до первого приказа: сбросят Evo посреди него — диск останется закрытым.
  const uint32_t session = orders_.session();
  if (!session) return fail(EVO_E_SESSION);
  uint8_t result = EVO_E_TIMEOUT;
  for (int attempt = 0; attempt < disk_tries || (result == EVO_E_IDE_SILENT && orders_.state().age < spin_up); ++attempt) {
    result = identify(device, identity_, session);
    if (!disk_error(result)) break;
  }
  if (result != EVO_OK) {
    // Список дисков спрашивают снова и снова. Пустой разъём — не беда, и писать о нём каждый раз незачем.
    const bool absent = result == EVO_E_NO_DEVICE || result == EVO_E_SD_SILENT || result == EVO_E_IDE_SILENT;
    if (result != told_) env::print(absent ? env::Info : env::Warning, "disk %u: %s", device, result_text(result));
    told_ = result;
    return fail(result);
  }
  told_ = EVO_OK;
  if (identity_.kind == 1) {
    name_text(identity_.id + 1, 7, 0, model_);  // CID: изготовитель (2 буквы) и название (5)
  } else {
    name_text(identity_.id + 20, 40, 1, model_);
  }
  device_ = device;
  session_ = session;
  opened_ = true;
  env::print(env::Info, "disk %u: %s \"%s\", %u MB", device, identity_.kind == 1 ? "SD" : "IDE", model_, static_cast<unsigned>(identity_.sectors >> 11));
  return EVO_OK;
}

// Перед обращением к диску: тот ли он, если прошлое сорвалось.
uint8_t Disk::guard() {
  if (!opened_ || orders_.session() != session_) return EVO_E_SESSION;
  if (changed_) return EVO_E_CHANGED;
  if (!suspect_) return EVO_OK;
  Identity now;
  const uint8_t result = identify(device_, now, session_);
  if (result != EVO_OK) return result;
  if (now.kind != identity_.kind || now.sectors != identity_.sectors || memcmp(now.id, identity_.id, sizeof now.id)) {
    changed_ = true;
    env::print(env::Warning, "disk %u was changed", device_);
    return EVO_E_CHANGED;
  }
  suspect_ = false;
  return EVO_OK;
}

bool Disk::worth_retry(uint8_t error, Tries& tries) {
  if (error == EVO_E_SUM || error == EVO_E_PULL) return ++tries.line < line_tries;
  if (disk_error(error)) suspect_ = true;  // Evo включит диск заново — а вдруг это уже другой
  else if (error != EVO_E_VERIFY) return false;
  return ++tries.disk < disk_tries;
}

uint8_t Disk::read_device(uint32_t sector, uint32_t count, uint8_t* data) {
  for (Tries tries; ; ++stats_.retries) {
    uint8_t result = guard();
    if (result == EVO_OK) result = orders_.read(device_, sector, count, data, session_);
    if (result == EVO_OK) {
      ++stats_.read_orders;
      stats_.read_sectors += count;
      return EVO_OK;
    }
    if (!worth_retry(result, tries)) return result;
  }
}

int Disk::find(uint32_t sector) const {
  for (uint32_t i = 0; i < slot_count; ++i) if (sector - slots_[i].sector < slots_[i].count) return static_cast<int>(i);  // без знака: раньше начала — тоже «нет»
  return -1;
}
uint32_t Disk::oldest() const {
  uint32_t best = 0;
  for (uint32_t i = 0; i < slot_count; ++i) {
    if (!slots_[i].count) return i;
    if (static_cast<int32_t>(slots_[i].used - slots_[best].used) < 0) best = i;
  }
  return best;
}

uint8_t Disk::read(uint32_t sector, uint32_t count, uint8_t* data) {
  if (!ready()) return fail(changed_ ? EVO_E_CHANGED : EVO_E_SESSION);
  if (!data || !inside(sector, count)) return fail(EVO_E_PARAM);
  while (count) {
    int index = find(sector);
    if (index < 0 && count >= EVO_SECTORS) {  // целый приказ — прямо к читающему
      const uint8_t result = read_device(sector, EVO_SECTORS, data);
      if (result != EVO_OK) return fail(result);
      sector += EVO_SECTORS;
      data += EVO_SECTORS * EVO_SECTOR;
      count -= EVO_SECTORS;
      continue;
    }
    if (index >= 0) {
      ++stats_.cache_hits;
    } else {
      index = static_cast<int>(oldest());
      uint32_t ahead = EVO_SECTORS;
      if (identity_.sectors && identity_.sectors - sector < ahead) ahead = identity_.sectors - sector;
      slots_[index].count = 0;
      const uint8_t result = read_device(sector, ahead, slot_data(index));
      if (result != EVO_OK) return fail(result);
      slots_[index].sector = sector;
      slots_[index].count = ahead;
    }
    Slot& slot = slots_[index];
    slot.used = ++clock_;
    const uint32_t offset = sector - slot.sector, part = count < slot.count - offset ? count : slot.count - offset;
    memcpy(data, slot_data(index) + offset * EVO_SECTOR, part * EVO_SECTOR);
    sector += part;
    data += part * EVO_SECTOR;
    count -= part;
  }
  return EVO_OK;
}

// На диске теперь эти данные, а если data = nullptr — неизвестно какие: поправить кэш.
void Disk::update(uint32_t sector, uint32_t count, const uint8_t* data) {
  for (uint32_t i = 0; i < slot_count; ++i) {
    Slot& slot = slots_[i];
    if (!slot.count || sector >= slot.sector + slot.count || slot.sector >= sector + count) continue;
    if (!data) { slot.count = 0; continue; }
    const uint32_t from = sector > slot.sector ? sector : slot.sector;
    const uint32_t to = sector + count < slot.sector + slot.count ? sector + count : slot.sector + slot.count;
    memcpy(slot_data(i) + (from - slot.sector) * EVO_SECTOR, data + (from - sector) * EVO_SECTOR, (to - from) * EVO_SECTOR);
  }
}

uint8_t Disk::write_device(uint32_t sector, uint32_t count, const uint8_t* data) {
  for (Tries tries; ; ++stats_.retries) {
    uint8_t result = guard();
    if (result == EVO_OK) {
      dirty_ = true;
      result = orders_.write(device_, sector, count, data, session_);
      if (result == EVO_OK) result = orders_.read(device_, sector, count, verify_, session_);
      if (result == EVO_OK) {
        if (!memcmp(verify_, data, count * EVO_SECTOR)) {
          ++stats_.write_orders;
          stats_.write_sectors += count;
          return EVO_OK;
        }
        result = EVO_E_VERIFY;
        ++stats_.rewrites;
      }
    }
    if (!worth_retry(result, tries)) return result;
  }
}

uint8_t Disk::write(uint32_t sector, uint32_t count, const uint8_t* data) {
  if (!ready()) return fail(changed_ ? EVO_E_CHANGED : EVO_E_SESSION);
  if (!writable_) return fail(EVO_E_READ_ONLY);
  if (!data || !inside(sector, count)) return fail(EVO_E_PARAM);
  while (count) {
    const uint32_t part = count < EVO_SECTORS ? count : EVO_SECTORS;
    const uint8_t result = write_device(sector, part, data);
    update(sector, part, result == EVO_OK ? data : nullptr);
    if (result != EVO_OK) {
      env::print(env::Error, "disk %u: sector %u not written: %s", device_, static_cast<unsigned>(sector), result_text(result));
      return fail(result);
    }
    sector += part;
    data += part * EVO_SECTOR;
    count -= part;
  }
  return EVO_OK;
}

uint8_t Disk::sync() {
  if (!ready()) return fail(changed_ ? EVO_E_CHANGED : EVO_E_SESSION);
  if (!dirty_ || !identity_.flush) return EVO_OK;
  for (Tries tries; ; ) {
    uint8_t result = guard();
    if (result == EVO_OK) result = orders_.sync(device_, session_);
    if (result == EVO_OK) { dirty_ = false; return EVO_OK; }
    if (!worth_retry(result, tries)) return fail(result);
  }
}

}  // namespace evo
