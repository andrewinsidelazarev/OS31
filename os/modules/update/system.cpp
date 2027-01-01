#include "system.hpp"
#include <cstdio>
#include "files.h"

namespace {

constexpr char root[] = "/sys/";
constexpr char fresh[] = ".new";                    // так зовут файл, пока он не подменил прежний

Result failed(int status) { return bad(UPDATE_E_FILE, static_cast<uint32_t>(-status)); }

// Путь из выпуска годен, если ведёт внутрь /sys/SYSTEM31: выпуск не должен уметь переписать чужие файлы на диске ОС.
bool good_path(const char* path) {
  if (strncmp(path, "SYSTEM31/", 9) || strstr(path, "..") || strstr(path, "//") || strchr(path, '\\')) return false;
  const size_t length = strlen(path);
  return path[length - 1] != '/';
}

// Завести папки, в которых лежит файл: /sys/SYSTEM31, /sys/SYSTEM31/FORMATS… Уже есть — хорошо.
Result make_folders(const char* file) {
  char path[sizeof root + OS_FILES_PATH];
  snprintf(path, sizeof path, "%s%s", root, file);
  for (char* slash = strchr(path + sizeof root, '/'); slash; slash = strchr(slash + 1, '/')) {
    *slash = 0;
    const int status = ask(files, FILES_FOLDER, {}, path, strlen(path));
    *slash = '/';
    if (status != OS_OK && status != OS_E_EXISTS) return failed(status);
  }
  return {};
}

}  // namespace

// Поместится ли часть system. Прежние файлы лежат на диске до самой подмены, поэтому свободным должно быть место для всех новых сразу. Запас —
// на папки и на то, что файл занимает целое число блоков. Не ответила служба files — пробуем: не хватит места, скажет запись.
Result SystemFiles::room(uint32_t size) {
  constexpr uint32_t spare = 256;                   // КБ
  uint32_t ret[4] = {};
  if (ask(files, FILES_SPACE, {}, "/sys", 4, nullptr, 0, ret) != OS_OK || size / 1024 + spare <= ret[1]) return {};
  return failed(OS_E_NO_SPACE);
}

void SystemFiles::begin() {
  abandon();
  state_ = Head;
  need_ = sizeof(os_files);
  have_ = files_left_ = left_ = 0;
}

void SystemFiles::next() {
  state_ = files_left_ ? Entry : Done;
  need_ = sizeof(os_files_entry);
  have_ = 0;
}

Result SystemFiles::open(const char* path) {
  if (!good_path(path) || count_ == OS_FILES_LIMIT) return bad(UPDATE_E_NOT_RELEASE);
  Result result = make_folders(path);
  if (!result.good()) return result;
  char full[sizeof root + OS_FILES_PATH + sizeof fresh];
  snprintf(full, sizeof full, "%s%s%s", root, path, fresh);
  uint32_t ret[4];
  const int status = ask(files, FILES_OPEN, {FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY}, full, strlen(full), nullptr, 0, ret);
  if (status != OS_OK) return failed(status);
  strcpy(names_[count_++], path);                   // с этой минуты рядом с прежним файлом лежит новый: его надо подменить или убрать
  number_ = ret[0];
  at_ = 0;
  return {};
}

Result SystemFiles::close() {
  const int status = ask(files, FILES_CLOSE, {number_});
  number_ = 0;
  return status == OS_OK ? Result{} : failed(status);
}

Result SystemFiles::feed(const uint8_t* data, uint32_t size) {
  while (size) {
    if (state_ == Done) return bad(UPDATE_E_NOT_RELEASE);  // после последнего файла в части что-то ещё
    if (state_ == Data) {
      const uint32_t now = size < left_ ? size : left_;
      uint32_t ret[4] = {};
      const int status = ask(files, FILES_WRITE, {number_, static_cast<uint32_t>(at_), static_cast<uint32_t>(at_ >> 32)}, data, now, nullptr, 0, ret);
      if (status != OS_OK || ret[0] != now) return failed(status != OS_OK ? status : OS_E_NO_SPACE);
      data += now;
      size -= now;
      left_ -= now;
      at_ += now;
      if (!left_) {
        const Result result = close();
        if (!result.good()) return result;
        next();
      }
      continue;
    }
    // Заголовок, запись и путь малы, но кусок из сети может разрезать и их: собираем в small_.
    const uint32_t now = size < need_ - have_ ? size : need_ - have_;
    memcpy(small_ + have_, data, now);
    have_ += now;
    data += now;
    size -= now;
    if (have_ < need_) break;
    have_ = 0;
    if (state_ == Head) {
      os_files head;
      memcpy(&head, small_, sizeof head);
      if (memcmp(head.magic, OS_FILES_MAGIC, sizeof head.magic) || head.count > OS_FILES_LIMIT) return bad(UPDATE_E_NOT_RELEASE);
      files_left_ = head.count;
      next();
    } else if (state_ == Entry) {
      os_files_entry entry;
      memcpy(&entry, small_, sizeof entry);
      if (!entry.path_size || entry.path_size > OS_FILES_PATH) return bad(UPDATE_E_NOT_RELEASE);
      left_ = entry.size;
      need_ = entry.path_size;
      state_ = Path;
    } else {
      small_[need_] = 0;
      Result result = open(reinterpret_cast<const char*>(small_));
      if (!result.good()) return result;
      --files_left_;
      state_ = Data;
      if (!left_) {                                 // пустой файл: данных не будет
        result = close();
        if (!result.good()) return result;
        next();
      }
    }
  }
  return {};
}

Result SystemFiles::end() const { return state_ == Done ? Result{} : bad(UPDATE_E_NOT_RELEASE); }

// Папка с диска ОС: оставить в ней только файлы выпуска. path — место на OS_FILES_PATH букв после корня, в нём полный путь папки.
// Не удалилось — не беда: лишний файл работе не мешает, а следующее обновление попробует ещё раз.
void SystemFiles::sweep(char* path, uint32_t total) {
  const size_t end = strlen(path);
  for (uint32_t at = 0;;) {                         // at — сколько записей папки остаётся: удалённые из счёта выпадают сами
    alignas(files_entry) uint8_t room[sizeof(files_entry) + 256];
    auto* const entry = reinterpret_cast<files_entry*>(room);
    entry->size = 0;
    if (ask(files, FILES_LIST, {at}, path, end, room, sizeof room) != OS_OK || !entry->size) break;
    const size_t name = strlen(entry->name);
    if (end + 1 + name >= sizeof root + OS_FILES_PATH) {  // таких длинных путей в выпусках не бывает
      ++at;
      continue;
    }
    path[end] = '/';
    memcpy(path + end + 1, entry->name, name + 1);
    bool needed = false;
    if ((entry->type & FILES_KIND) == FILES_IS_FOLDER) {
      sweep(path, total);                           // опустеет — удалится и сама; непустую служба files не удалит
    } else {
      for (uint32_t i = 0; i < total && !needed; ++i) needed = !strcmp(names_[i], path + sizeof root - 1);
    }
    if (needed || ask(files, FILES_REMOVE, {}, path, strlen(path)) != OS_OK) ++at;
    path[end] = 0;
  }
}

// Модуль формата переименовали или убрали из ОС — прежний остался бы на диске навсегда и отвечал бы за свой формат рядом с новым. Поэтому
// в папках, файлы которых привёз выпуск (SYSTEM31/FORMATS, SYSTEM31/APPS), остаётся только привезённое. Остальные папки не трогаем: их мог
// завести человек.
void SystemFiles::tidy(uint32_t total) {
  char path[sizeof root + OS_FILES_PATH];
  const auto folder = [](const char* name) {        // длина «SYSTEM31/FORMATS»; 0 — файл лежит выше
    const char* const second = strchr(strchr(name, '/') + 1, '/');
    return second ? static_cast<int>(second - name) : 0;
  };
  for (uint32_t i = 0; i < total; ++i) {
    const int size = folder(names_[i]);
    bool done = !size;
    for (uint32_t j = 0; j < i && !done; ++j) done = folder(names_[j]) == size && !strncmp(names_[j], names_[i], size);
    if (done) continue;
    snprintf(path, sizeof path, "%s%.*s", root, size, names_[i]);
    sweep(path, total);
  }
  // До выпуска 0.3.4 папка звалась SYSTEM — так же, как у прошивки ESP32-S3.
  snprintf(path, sizeof path, "%sSYSTEM", root);
  sweep(path, 0);
  ask(files, FILES_REMOVE, {}, path, strlen(path));
}

Result SystemFiles::commit() {
  if (!count_) return {};                           // в выпуске не было файлов для диска ОС
  const uint32_t total = count_;
  // FILES_RENAME заменяет готовый файл целиком: прежний исчезает в тот же миг, когда на его месте появляется новый.
  while (count_) {
    const char* const path = names_[count_ - 1];
    char both[2 * (sizeof root + OS_FILES_PATH + sizeof fresh)];
    const int old_size = snprintf(both, sizeof both, "%s%s%s", root, path, fresh);
    const int new_size = snprintf(both + old_size + 1, sizeof both - old_size - 1, "%s%s", root, path);
    int status = ask(files, FILES_RENAME, {}, both, old_size + 1 + new_size);
    // Файл ОС в этот миг может кто-то читать. Бросить на полпути нельзя: часть файлов уже новая. Чтение недолгое, пережидаем.
    for (int wait = 0; status == OS_E_BUSY && wait < 100; ++wait) {
      os_sleep_ms(50);
      status = ask(files, FILES_RENAME, {}, both, old_size + 1 + new_size);
    }
    if (status != OS_OK) return failed(status);
    --count_;
  }
  tidy(total);
  if (ask(files, FILES_FLUSH, {}, "/sys", 4) != OS_OK) return bad(UPDATE_E_FILE);
  return {};
}

void SystemFiles::abandon() {
  if (number_) close();
  while (count_) {
    char full[sizeof root + OS_FILES_PATH + sizeof fresh];
    snprintf(full, sizeof full, "%s%s%s", root, names_[--count_], fresh);
    ask(files, FILES_REMOVE, {}, full, strlen(full));
    // Папку могли завести мы же, ради этого файла: пустая Browser.app в «Пуске» выглядела бы программой. Непустую служба files не удалит.
    const char* const top = full + sizeof root - 1 + sizeof "SYSTEM31";
    for (char* slash = strrchr(full, '/'); slash && slash > top; slash = strrchr(full, '/')) {
      *slash = 0;
      if (ask(files, FILES_REMOVE, {}, full, strlen(full)) != OS_OK) break;
    }
  }
}
