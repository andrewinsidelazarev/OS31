#include "fat.hpp"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <bit>
#include "calendar.hpp"
#include "diskio.h"
#include "fatfs_more.h"
#include "partitions.hpp"

namespace files {
namespace {

constexpr uint32_t trust = 2000;          // мс: столько после удачного обращения носитель не проверяем
constexpr uint32_t save_after = 2000;     // мс: дольше записанное в памяти не лежит
constexpr uint32_t cache_after = 30000;   // мс: столько без дела — и память кэша возвращается
constexpr uint32_t map_limit = 1 << 17;   // чисел в карте файла: 65 тысяч кусков

uint32_t type_of(BYTE attributes) {
  return (attributes & AM_DIR ? FILES_IS_FOLDER : FILES_IS_FILE) | (attributes & AM_RDO ? FILES_READ_ONLY : 0u) |
         (attributes & AM_HID ? FILES_HIDDEN : 0u) | (attributes & AM_SYS ? FILES_SYSTEM : 0u);
}
const char* system_name(uint32_t system) {
  static const char* const names[] = {"?", "LittleFS", "FAT12", "FAT16", "FAT32", "exFAT"};
  return names[system];
}
uint32_t get16(const uint8_t* p) { return p[0] | p[1] << 8; }
uint32_t get32(const uint8_t* p) { return get16(p) | get16(p + 2) << 16; }

}  // namespace

int FatDisk::status_of(FRESULT result) const {
  switch (result) {
    case FR_OK: return OS_OK;
    case FR_NO_FILE: case FR_NO_PATH: return OS_E_NOT_FOUND;
    case FR_EXIST: return OS_E_EXISTS;
    case FR_INVALID_NAME: case FR_INVALID_PARAMETER: return OS_E_BAD_VALUE;
    case FR_DENIED: return OS_E_NO_SPACE;                  // остальные случаи «нельзя» проверены раньше
    case FR_WRITE_PROTECTED: return OS_E_READ_ONLY;
    case FR_NOT_ENOUGH_CORE: return OS_E_NO_MEMORY;
    default: return disk_.lost() ? OS_E_NO_MEDIA : OS_E_IO;
  }
}

// ---- Носитель ----

void FatDisk::begin() {
  calendar_open();
  // Пустой вопрос: на SYNC до BLOCK_INFO устройство отвечает сразу, а диск не трогает. Зато теперь его модуль знает
  // нас как клиента и, если служба files упадёт, узнает об этом и подключит диск снова.
  disk_.sync();
  if (!later_) look(true);
}
void FatDisk::end() {
  unmount_all(OS_E_NO_MEDIA);
  disk_.close();
}

int FatDisk::read_blocks(void* self, uint32_t block, uint32_t count, void* to) {
  FatDisk& disk = *static_cast<FatDisk*>(self);
  return disk.disk_.read(block, 0, to, count * disk.media_.block_size);
}

// Тот ли носитель, и если другой — прочитать его. ask — спросить, даже если только что с ним работали.
void FatDisk::look(bool ask) {
  const bool known = state_ != FILES_VOLUME_UNKNOWN;
  if (known && !ask && !disk_.lost() && env::millis() - disk_.used_at() < trust) return;
  const bool was_lost = disk_.lost();
  BlockClient::Info now;
  const int status = disk_.info(now);
  if (status < 0) {
    unmount_all(OS_E_NO_MEDIA);
    if (state_ != FILES_VOLUME_EMPTY) env::print(env::Info, "disk %s: no media", name());
    state_ = FILES_VOLUME_EMPTY;
    publish();
    return;
  }
  const bool same = known && !was_lost && state_ != FILES_VOLUME_EMPTY && now.media == media_.media && now.blocks == media_.blocks && now.block_size == media_.block_size;
  const bool rights_changed = (now.flags ^ media_.flags) & BLOCK_FLAG_READ_ONLY;
  media_ = now;
  if (same && state_ == FILES_VOLUME_READY && !rights_changed) return;
  if (same && state_ == FILES_VOLUME_STRANGE && !ask) return;
  if (same && state_ == FILES_VOLUME_READY) save_all();     // запись открыли или закрыли: том надо открыть заново
  unmount_all(OS_E_NO_MEDIA);
  mount_all();
  publish();
}

void FatDisk::mount_all() {
  state_ = FILES_VOLUME_STRANGE;
  cache_.begin(media_.block_size);
  if (media_.block_size < FF_MIN_SS || media_.block_size > FF_MAX_SS || media_.block_size & (media_.block_size - 1)) return;
  Partition found[volume_limit * 2];
  uint8_t* const work = static_cast<uint8_t*>(malloc(2 * media_.block_size));
  if (!work) return;
  const Disk disk = {this, read_blocks, media_.block_size, media_.blocks};
  const int count = find_partitions(disk, found, volume_limit * 2, work);
  free(work);
  for (int hidden = 0; hidden < 2 && !volume_count_; ++hidden) {
    for (int i = 0; i < count && volume_count_ < volume_limit && !disk_.lost(); ++i) if (found[i].hidden == static_cast<bool>(hidden)) mount(found[i].start, found[i].count);
  }
  if (count < 0 || disk_.lost()) {
    unmount_all(OS_E_NO_MEDIA);
    state_ = FILES_VOLUME_EMPTY;
  } else if (volume_count_) {
    state_ = FILES_VOLUME_READY;
  }
  if (state_ == FILES_VOLUME_READY) return;
  env::print(env::Warning, "disk %s: %s", name(), state_ == FILES_VOLUME_EMPTY ? "cannot be read" : "neither FAT nor exFAT");
}

bool FatDisk::mount(uint32_t start, uint32_t count) {
  Volume* const v = static_cast<Volume*>(calloc(1, sizeof(Volume)));
  if (!v) return false;
  const uint32_t to_end = media_.blocks ? media_.blocks - start : 0xFFFFFFFF - start;
  const bool may_write = !(media_.flags & BLOCK_FLAG_READ_ONLY);
  v->start = start;
  v->count = count < to_end ? count : to_end;
  v->number = slice_take({&disk_, start, to_end, may_write ? count : 0, media_.block_size, &cache_, v->fs.win});
  if (v->number < 0) {
    env::print(env::Warning, "disk %s: %d volumes are already open, no more possible", name(), FF_VOLUMES);
    free(v);
    return false;
  }
  const char drive[3] = {static_cast<char>('0' + v->number), ':', 0};
  const FRESULT result = f_mount(&v->fs, drive, 1);
  if (result != FR_OK || v->fs.volbase) {
    f_mount(nullptr, drive, 0);
    slice_free(v->number);
    free(v);
    return false;
  }
  const FATFS& fs = v->fs;
  const uint32_t block = media_.block_size, clusters = fs.n_fatent - 2;
  const uint64_t blocks = fs.database + static_cast<uint64_t>(clusters) * fs.csize;
  bool read_only = !may_write;
  if (blocks > count) {  // том длиннее раздела: писать нельзя — за концом чужое
    slice_at(v->number).writable = 0;
    read_only = true;
  }
  files_volume& view = shown_[volume_count_] = {};
  view.system = fs.fs_type == FS_FAT12 ? FILES_FAT12 : fs.fs_type == FS_FAT16 ? FILES_FAT16 : fs.fs_type == FS_FAT32 ? FILES_FAT32 : FILES_EXFAT;
  // Для журнала. Даже при чистом флаге не доверяем числу в FSInfo (FF_FS_NOFSINFO).
  bool unfinished = false;
  if (uint8_t* const sector = static_cast<uint8_t*>(malloc(block))) {
    if (view.system == FILES_EXFAT) unfinished = disk_.read(start, 0, sector, block) == OS_OK && sector[106] & 2;
    else if (view.system != FILES_FAT12 && disk_.read(start + fs.fatbase, 0, sector, block) == OS_OK) {
      unfinished = view.system == FILES_FAT32 ? !(get32(sector + 4) & 0x08000000) : !(get16(sector + 2) & 0x8000);
    }
    free(sector);
  }
  view.flags = (read_only ? FILES_VOLUME_READ_ONLY : 0u) | (media_.flags & BLOCK_FLAG_REMOVABLE ? FILES_VOLUME_REMOVABLE : 0u) | (media_.flags & BLOCK_FLAG_SLOW ? FILES_VOLUME_SLOW : 0u);
  view.kbytes = static_cast<uint32_t>(static_cast<uint64_t>(clusters) * fs.csize * block / 1024);
  if (volume_count_) snprintf(view.name, sizeof view.name, "%s-p%u", name(), static_cast<unsigned>(volume_count_ + 1));
  else strcpy(view.name, name());
  if (f_getlabel(drive, view.label, nullptr) != FR_OK) view.label[0] = 0;
  strcpy(view.device, disk_.device());
  volumes_[volume_count_++] = v;
  env::print(env::Info, "volume /%s: %s, %u MB%s%s%s%s", view.name, system_name(view.system), static_cast<unsigned>(view.kbytes / 1024), view.label[0] ? ", " : "", view.label,
             read_only ? ", read only" : "", unfinished ? ", not closed last time" : "");
  return true;
}

// Закрыть тома. Открытые файлы остаются в списке: клиенты закроют их сами, а до того получат error.
void FatDisk::unmount_all(int error) {
  plan_.ticket = 0;
  forget_cursor();
  for (File* f = files(); f; f = f->next) if (!f->dead) {
    f->dead = error;
    end_activity(f->activity);
    free(static_cast<FatFile*>(f)->map);
    static_cast<FatFile*>(f)->map = nullptr;
    Places::map(f->row, 0);
  }
  for (uint32_t i = 0; i < volume_count_; ++i) {
    const char drive[3] = {static_cast<char>('0' + volumes_[i]->number), ':', 0};
    f_mount(nullptr, drive, 0);
    slice_free(volumes_[i]->number);
    free(volumes_[i]);
  }
  volume_count_ = 0;
  dirty_ = false;
  cache_.clear();
}

void FatDisk::publish() {
  if (!volume_count_) {
    shown_[0] = {};
    strcpy(shown_[0].name, name());
    strcpy(shown_[0].device, disk_.device());
  }
  const uint32_t count = volume_count_ ? volume_count_ : 1;
  for (uint32_t i = 0; i < count; ++i) shown_[i].state = state_;
  show(shown_, count);
}

void FatDisk::settle() {
  if (state_ != FILES_VOLUME_READY || !(disk_.lost() || disk_.write_failed())) return;
  const bool lost = disk_.lost();
  env::print(env::Warning, "disk %s: %s", name(), lost ? "media changed or removed" : "write failed, reopening the volume");
  unmount_all(lost ? OS_E_NO_MEDIA : OS_E_IO);
  state_ = lost ? FILES_VOLUME_EMPTY : FILES_VOLUME_UNKNOWN;
  publish();
}

uint32_t FatDisk::idle() {
  uint32_t next = OS_FOREVER;
  if (dirty_) {
    const uint32_t passed = env::millis() - dirty_since_;
    if (passed < save_after) return save_after - passed;
    save_all();
    settle();
  }
  if (!cache_.empty()) {
    const uint32_t passed = env::millis() - cache_.used_at();
    if (passed >= cache_after) cache_.clear();
    else {
      const uint32_t check = cache_.trim();
      next = check < cache_after - passed ? check : cache_after - passed;
    }
  }
  // Не начинаем обход при монтировании или чтении. Только если на диск уже ушло «неизвестно».
  // Одна порция за раз, с паузой перед началом, чтобы не отнимать полосу у копирования.
  for (uint32_t i = 0; i < volume_count_; ++i) {
    Volume& v = *volumes_[i];
    if (!v.fs.fsi_pending || v.fs.wflag || !buffer()) continue;
    const uint32_t quiet = env::millis() - disk_.used_at();
    if (!v.fs.count_next && quiet < save_after) {
      if (next > save_after - quiet) next = save_after - quiet;
      continue;
    }
    if (waiting()) break;
    bool more = false;
    if (finish_count(v, more) < 0) {
      settle();
      return save_after;
    }
    return 0;
  }
  return next;
}
int FatDisk::save_all() {
  int result = OS_OK;
  dirty_ = false;
  for (File* f = files(); f; f = f->next) if (f->dirty && !f->dead) {
    const int saved = save(*f);
    if (saved < 0) result = saved;
  }
  return result;
}

FatDisk::Volume* FatDisk::volume(uint32_t part, int& status) {
  status = state_ == FILES_VOLUME_EMPTY ? OS_E_NO_MEDIA : OS_E_NOT_FOUND;
  return part < volume_count_ ? volumes_[part] : nullptr;
}

// ---- Файлы ----

const char* FatDisk::full(const Volume& v, const char* path, int which) {  // путь для FatFs: «3:/папка/файл»
  snprintf(names_[which], sizeof names_[which], "%d:%s", v.number, path);
  return names_[which];
}

void FatDisk::place_of(const FIL& fil, uint32_t place[2]) const {
  const FATFS& fs = *fil.obj.fs;
  if (fs.fs_type == FS_EXFAT) { place[0] = fil.obj.c_scl; place[1] = fil.obj.c_ofs; return; }
  place[0] = fil.dir_sect;
  place[1] = static_cast<uint32_t>(fil.dir_ptr - fs.win);
}
FatDisk::FatFile* FatDisk::same(const Volume& v, const uint32_t place[2]) const {
  for (File* f = files(); f; f = f->next) {
    FatFile* const file = static_cast<FatFile*>(f);
    if (!file->dead && file->volume == &v && file->place[0] == place[0] && file->place[1] == place[1]) return file;
  }
  return nullptr;
}
// Кто открыл этот файл. По имени этого не узнать: у файла их два, длинное и 8.3, и большие буквы равны малым.
FatDisk::FatFile* FatDisk::open_as(const Volume& v, const char* path) {
  if (!files() || f_open(&probe_, path, FA_READ) != FR_OK) return nullptr;
  uint32_t place[2];
  place_of(probe_, place);
  f_close(&probe_);
  return same(v, place);
}

int FatDisk::open(const Job& job, File*& out) {
  look(false);
  int status = open_once(job, out);
  // Носитель сменили, а узнали об этом только сейчас: на новом файл тоже может быть. Для записи повторять нельзя —
  // просили о файле на прежнем.
  if (status == OS_E_NO_MEDIA && !(job.request.arg[0] & FILES_FOR_WRITE) && state_ == FILES_VOLUME_READY) {
    settle();
    look(true);
    status = open_once(job, out);
  }
  return status;
}

int FatDisk::open_once(const Job& job, File*& out) {
  const uint32_t how = job.request.arg[0];
  const bool write = how & FILES_FOR_WRITE;
  int status;
  Volume* const v = volume(job.part, status);
  if (!v) return status;
  const char* const path = full(*v, job.path);
  // Создавать файл FatFs просим сразу, а не после неудачной попытки открыть: каждая попытка — проход по всей папке.
  const BYTE mode = static_cast<BYTE>(write ? FA_READ | FA_WRITE | (how & FILES_NEW ? FA_CREATE_NEW : how & FILES_CREATE ? FA_OPEN_ALWAYS : 0) : FA_READ);
  FatFile* const file = static_cast<FatFile*>(calloc(1, sizeof(FatFile)));
  if (!file) return OS_E_NO_MEMORY;
  const FRESULT result = f_open(&file->fil, path, mode);
  // NO_FILE — нет такого файла, но так FatFs отвечает и о папке. DENIED — папка, файл «только для чтения» или нет места для нового.
  if ((result == FR_NO_FILE || result == FR_DENIED) && f_stat(path, &item_) == FR_OK) {
    free(file);
    return item_.fattrib & AM_DIR ? OS_E_BAD_VALUE : OS_E_READ_ONLY;
  }
  const bool created = result == FR_OK && file->fil.flag & 0x40;  // 0x40 — FA_MODIFIED: сразу после открытия он есть только у нового
  if (created || (result != FR_OK && mode & (FA_CREATE_NEW | FA_OPEN_ALWAYS))) forget_cursor();
  status = status_of(result);
  if (status == OS_OK) {
    file->volume = v;
    place_of(file->fil, file->place);
    const FatFile* const other = same(*v, file->place);
    if (other && (write || other->how & FILES_FOR_WRITE)) status = OS_E_BUSY;
    else {
      FSIZE_t valid = 0;
      if (how & FILES_EMPTY && f_size(&file->fil)) {
        file->dirty = true;
        status = status_of(f_truncate(&file->fil));
      } else {
        status = status_of(fat_valid_size(&file->fil, &valid));
      }
      file->size = f_size(&file->fil);
      file->valid = valid;
    }
    if (status < 0) f_close(&file->fil);
  }
  if (status < 0) { free(file); return status; }
  if (created) file->dirty = true;
  if (file->dirty && !dirty_) { dirty_ = true; dirty_since_ = env::millis(); }
  out = file;
  return OS_OK;
}

int FatDisk::close(File* f) {
  FatFile* const file = static_cast<FatFile*>(f);
  const int status = file->dead ? file->dead : status_of(f_close(&file->fil));
  free(file->map);
  free(file);
  return status;
}

// Карта файла: какие куски диска он занимает. С ней переход в любое место не требует чтения FAT.
bool FatDisk::make_map(FatFile& file) {
  if (file.map) return true;
  for (uint32_t size = 64; size <= map_limit; ) {
    DWORD* const map = Places::map(file.row, size * sizeof(DWORD)) ? static_cast<DWORD*>(malloc(size * sizeof(DWORD))) : nullptr;
    if (!map) break;
    map[0] = size;
    file.fil.cltbl = map;
    const FRESULT result = f_lseek(&file.fil, CREATE_LINKMAP);
    if (result == FR_OK) { file.map = map; return true; }
    size = map[0] > size ? map[0] : map_limit + 1;  // FatFs говорит, сколько нужно
    file.fil.cltbl = nullptr;
    free(map);
    if (result != FR_NOT_ENOUGH_CORE) break;
  }
  Places::map(file.row, 0);
  file.no_map_until = env::millis() + 2000 | 1;
  return false;
}

int FatDisk::seek(FatFile& file, uint64_t at) {
  FIL& fil = file.fil;
  if (fil.err) {
    // Прошлое чтение сорвалось, и FatFs больше не даёт пользоваться файлом. Диск мог и опомниться: начать с начала
    // файла, забыв то, что могло остаться прочитанным наполовину.
    fil.err = 0;
    fil.fptr = 0;
    if (!(fil.flag & 0x80)) fil.sect = 0;           // 0x80 — FA_DIRTY: в памяти данные, которых ещё нет на диске
  }
  if (f_tell(&fil) == at) return OS_OK;
  // Читают не подряд: нужна карта. Не вышло — FatFs пойдёт по таблице, а ещё одна попытка — через две секунды: каждая проходит весь файл.
  if (!(file.how & FILES_FOR_WRITE) && (!file.no_map_until || static_cast<int32_t>(env::millis() - file.no_map_until) > 0)) make_map(file);
  return status_of(f_lseek(&fil, at));
}

int FatDisk::get(File& f, uint64_t at, void* to, uint32_t size) {
  FatFile& file = static_cast<FatFile&>(f);
  const int sought = seek(file, at);
  if (sought < 0) return sought;
  UINT got = 0;
  if (fast_read_) disk_.fast_read(to, size);
  const FRESULT result = f_read(&file.fil, to, size, &got);
  if (fast_read_) disk_.fast_read(nullptr, 0);
  return result == FR_OK ? static_cast<int>(got) : status_of(result);
}
int FatDisk::put(File& f, uint64_t at, const void* from, uint32_t size) {
  FatFile& file = static_cast<FatFile&>(f);
  if (!dirty_) { dirty_ = true; dirty_since_ = env::millis(); }
  const int sought = seek(file, at);
  if (sought < 0) return sought;
  UINT written = 0;
  const FRESULT result = f_write(&file.fil, from, size, &written);
  return result == FR_OK ? static_cast<int>(written) : status_of(result);
}
int FatDisk::cut(File& f, uint64_t size) {
  FatFile& file = static_cast<FatFile&>(f);
  if (!dirty_) { dirty_ = true; dirty_since_ = env::millis(); }
  const int sought = seek(file, size);
  return sought < 0 ? sought : status_of(f_truncate(&file.fil));
}
int FatDisk::save(File& file) {
  file.dirty = false;
  return status_of(f_sync(&static_cast<FatFile&>(file).fil));
}

int FatDisk::where(const Job& job, File& f, uint32_t ret[4]) {
  FatFile& file = static_cast<FatFile&>(f);
  FATFS& fs = file.volume->fs;
  const uint32_t block = media_.block_size, room = job.request.out_size < chunk ? job.request.out_size / sizeof(files_piece) : chunk / sizeof(files_piece);
  ret[1] = block;
  if (!file.size) return OS_OK;
  if (!make_map(file)) return status_of(static_cast<FRESULT>(file.fil.err ? file.fil.err : FR_NOT_ENOUGH_CORE));
  files_piece* const pieces = reinterpret_cast<files_piece*>(buffer());
  uint64_t left = (file.size + block - 1) / block;
  uint32_t index = 0, used = 0;
  for (const DWORD* m = file.map + 1; *m && left; m += 2, ++index) {
    const uint64_t whole = static_cast<uint64_t>(m[0]) * fs.csize;
    const uint32_t count = static_cast<uint32_t>(whole < left ? whole : left);
    left -= count;
    if (index < job.request.arg[1]) continue;
    if (used == room) {
      if (!used) return OS_E_TOO_BIG;
      ret[0] = index;
      break;
    }
    const LBA_t first = fat_cluster_block(&fs, m[1]);
    if (!first) return OS_E_IO;
    pieces[used++] = {file.volume->start + first, count};
  }
  const int stored = used ? os_store(job.request.token, 0, pieces, used * sizeof *pieces) : static_cast<int>(OS_OK);
  return stored < 0 ? stored : static_cast<int>(OS_OK);
}

// ---- Операции с путём ----

int FatDisk::with_path(const Job& job, uint32_t ret[4], bool& more) {
  const uint32_t code = job.request.code;
  look(code == FILES_CHECK);
  if (code == FILES_CHECK) return OS_OK;           // что вышло, покажет FILES_VOLUME
  int status = path_once(job, ret, more);
  if (status == OS_E_NO_MEDIA && state_ == FILES_VOLUME_READY && (code == FILES_STAT || code == FILES_LIST || code == FILES_SPACE)) {
    settle();
    look(true);
    status = path_once(job, ret, more);
  }
  return status;
}

int FatDisk::path_once(const Job& job, uint32_t ret[4], bool& more) {
  int status;
  Volume* const v = volume(job.part, status);
  if (!v) return status;
  const char* const path = full(*v, job.path);
  switch (job.request.code) {
    case FILES_STAT: return stat(path, ret);
    case FILES_LIST: return list(job, *v, ret);
    case FILES_REMOVE:
      forget_cursor();
      return busy(*v, path) ? static_cast<int>(OS_E_BUSY) : remove(path);
    case FILES_RENAME:
      forget_cursor();
      return rename(*v, job.path, job.second);
    case FILES_FOLDER:
      forget_cursor();
      return status_of(f_mkdir(path));
    case FILES_SET:
      forget_cursor();
      return set(*v, path, job.request);
    case FILES_SPACE: {
      status = count_free(*v, more);
      if (status < 0 || more) return status;
      ret[0] = shown_[job.part].kbytes;
      ret[1] = static_cast<uint32_t>(static_cast<uint64_t>(v->fs.free_clst) * v->fs.csize * media_.block_size / 1024);
      return OS_OK;
    }
    case FILES_FLUSH: {
      status = save_all();
      if (status < 0) return status;
      if (v->fs.wflag) return OS_E_IO;
      return v->fs.fsi_pending ? finish_count(*v, more) : disk_.sync();
    }
  }
  return OS_E_NO_OPERATION;
}

// Не вызываем после одного FILES_SPACE. Право уточнить FSInfo даёт запись на этот же том.
int FatDisk::finish_count(Volume& v, bool& more) {
  const int status = count_free(v, more);
  if (status < 0 || more) return status;
  return status_of(fat_save_count(&v.fs));
}

// Сосчитать свободные кластеры: одну порцию таблицы. Дошли до конца — итог в fs.free_clst, и дальше FatFs ведёт его сама.
int FatDisk::count_free(Volume& v, bool& more) {
  FATFS& fs = v.fs;
  const uint32_t total = fs.n_fatent - 2, block = media_.block_size;
  if (fs.free_clst <= total) return OS_OK;
  if (fs.fs_type == FS_FAT12) {                   // таблица не длиннее 6 КБ
    const char drive[3] = {static_cast<char>('0' + v.number), ':', 0};
    DWORD clusters;
    FATFS* same;
    return status_of(f_getfree(drive, &clusters, &same));
  }
  // В таблице FAT на кластер — слово, ноль в нём — кластер свободен. У exFAT — бит, и первый из них — от кластера 2.
  const bool exfat = fs.fs_type == FS_EXFAT;
  const uint32_t bits = exfat ? 1 : fs.fs_type == FS_FAT16 ? 16 : 32, base = exfat ? 2 : 0;
  if (!fs.count_next) { fs.count_next = base; fs.count_free = 0; }
  const uint32_t from = fs.count_next - base, left = fs.n_fatent - fs.count_next, portion = chunk * 8 / bits;
  const uint32_t count = left < portion ? left : portion, words = count * bits / 32;
  const uint32_t sector = (exfat ? fs.bitbase : fs.fatbase) + from / 8 * bits / block, sectors = (count * bits + block * 8 - 1) / (block * 8);
  if (disk_read(static_cast<BYTE>(v.number), buffer(), sector, sectors) != RES_OK) return status_of(FR_DISK_ERR);
  if (fs.winsect - sector < sectors) memcpy(buffer() + (fs.winsect - sector) * block, fs.win, block);  // в памяти FatFs он может быть новее
  const uint32_t* const word = reinterpret_cast<const uint32_t*>(buffer());
  uint32_t free = 0;
  if (exfat) {
    for (uint32_t i = 0; i < words; ++i) free += std::popcount(~word[i]);
    if (const uint32_t rest = count % 32) free += std::popcount(~word[words] & (1u << rest) - 1);
  } else if (bits == 32) {
    for (uint32_t i = 0; i < count; ++i) free += !(word[i] & 0x0FFFFFFF);
  } else {
    const uint16_t* const half = reinterpret_cast<const uint16_t*>(buffer());
    for (uint32_t i = 0; i < count; ++i) free += !half[i];
  }
  fs.count_free += free;
  fs.count_next += count;
  if ((more = fs.count_next < fs.n_fatent)) return OS_OK;
  fs.free_clst = fs.count_free;
  fs.fsi_flag |= 1;                               // записать число на диск вместе с ближайшим изменением
  fs.count_next = 0;
  return OS_OK;
}

int FatDisk::stat(const char* path, uint32_t ret[4]) {
  if (!path[3]) { ret[0] = FILES_IS_FOLDER; return OS_OK; }  // «3:/» — сам том
  const FRESULT result = f_stat(path, &item_);
  if (result != FR_OK) return status_of(result);
  ret[0] = type_of(item_.fattrib);
  ret[1] = static_cast<uint32_t>(item_.fsize);
  ret[2] = static_cast<uint32_t>(static_cast<uint64_t>(item_.fsize) >> 32);
  ret[3] = calendar_utc(item_.fdate, item_.ftime);
  return OS_OK;
}

// Время и признаки. Если файл сейчас пишут, сначала сохранить записанное: иначе при закрытии FatFs поставит своё время.
int FatDisk::set(const Volume& v, const char* path, const os_request& r) {
  if (File* const file = files() ? open_as(v, path) : nullptr) {
    const int saved = file->dirty ? save(*file) : static_cast<int>(OS_OK);
    if (saved < 0) return saved;
  }
  FRESULT result = FR_OK;
  if (r.arg[0] & FILES_SET_TIME) {
    const uint32_t stamp = calendar_local(r.arg[1]);
    item_.fdate = static_cast<WORD>(stamp >> 16);
    item_.ftime = static_cast<WORD>(stamp);
    result = f_utime(path, &item_);
  }
  if (result == FR_OK && r.arg[0] & FILES_SET_MARKS) {
    const uint32_t marks = r.arg[2];
    const BYTE attributes = static_cast<BYTE>((marks & FILES_READ_ONLY ? AM_RDO : 0) | (marks & FILES_HIDDEN ? AM_HID : 0) | (marks & FILES_SYSTEM ? AM_SYS : 0));
    result = f_chmod(path, attributes, AM_RDO | AM_HID | AM_SYS);
  }
  return status_of(result);
}

void FatDisk::forget_cursor() {
  free(cursor_.path);
  cursor_ = {};
}
int FatDisk::list(const Job& job, Volume& v, uint32_t ret[4]) {
  const os_request& r = job.request;
  if (!cursor_.path || cursor_.volume != &v || cursor_.index != r.arg[0] || strcmp(cursor_.path, job.path)) {
    forget_cursor();
    const FRESULT result = f_opendir(&cursor_.folder, full(v, job.path));
    if (result == FR_NO_PATH && f_stat(full(v, job.path), &item_) == FR_OK) return OS_E_BAD_VALUE;  // это файл
    if (result != FR_OK) return status_of(result);
    cursor_.path = strdup(job.path);
    cursor_.volume = &v;
    if (!cursor_.path) return OS_E_NO_MEMORY;
  }
  Listing listing(buffer(), r.out_size < chunk ? r.out_size : chunk);
  for (;; ++cursor_.index, cursor_.has_item = false) {
    FILINFO& item = listed_;
    if (!cursor_.has_item) {
      const FRESULT result = f_readdir(&cursor_.folder, &item);
      if (result != FR_OK) { forget_cursor(); return status_of(result); }
      if (!item.fname[0]) { forget_cursor(); return send(job, listing, ret); }
      cursor_.has_item = true;
    }
    if (cursor_.index < r.arg[0]) continue;
    const bool folder = item.fattrib & AM_DIR;
    if (!listing.add(item.fname, type_of(item.fattrib), folder ? 0 : item.fsize, calendar_utc(item.fdate, item.ftime))) break;
  }
  return send(job, listing, ret, true, cursor_.index);    // остальное, начиная с этой записи, — следующим вызовом
}

int FatDisk::remove(const char* path) {
  const FRESULT known = f_stat(path, &item_);
  if (known != FR_OK) return status_of(known);
  if (item_.fattrib & AM_RDO) return OS_E_READ_ONLY;
  const FRESULT result = f_unlink(path);
  return result == FR_DENIED ? static_cast<int>(OS_E_EXISTS) : status_of(result);  // папка не пуста
}

// Лежит ли место to внутри папки folder. Папки сравниваются по первому кластеру: имя у папки не одно.
bool FatDisk::into_itself(Volume& v, const char* folder, const char* to) {
  FF_DIR dir;
  if (f_opendir(&dir, full(v, folder)) != FR_OK) return false;  // это файл
  const DWORD own = dir.obj.sclust;
  f_closedir(&dir);
  char* const path = strdup(to);
  if (!path) return true;
  bool inside = false;
  while (char* const slash = strrchr(path, '/')) {
    *slash = 0;
    if (!path[0] || inside) break;
    if (f_opendir(&dir, full(v, path)) == FR_OK) {
      inside = dir.obj.sclust == own;
      f_closedir(&dir);
    }
  }
  free(path);
  return inside;
}

// Переименовать; готовый файл с новым именем заменяется. FatFs заменять не умеет, поэтому прежний сперва получает
// временное имя. Выключат питание посреди дела — содержимое обоих файлов цело: прежний может остаться под временным
// именем, а новый — сразу под двумя, старым и новым (FatFs сперва пишет новую запись, потом стирает старую).
int FatDisk::rename(Volume& v, const char* from, const char* to) {
  if (into_itself(v, from, to)) return OS_E_BAD_VALUE;
  const char* const old_path = full(v, from, 0);
  if (busy(v, old_path)) return OS_E_BUSY;
  const FRESULT known = f_stat(old_path, &item_);
  if (known != FR_OK) return status_of(known);
  const bool folder = item_.fattrib & AM_DIR;
  FRESULT result = f_rename(old_path, full(v, to, 1));
  if (result != FR_EXIST) return status_of(result);
  const char* const new_path = names_[1];
  if (busy(v, new_path)) return OS_E_BUSY;
  if (f_stat(new_path, &item_) != FR_OK || item_.fattrib & AM_DIR || folder) return OS_E_EXISTS;
  if (item_.fattrib & AM_RDO) return OS_E_READ_ONLY;
  const size_t place = static_cast<size_t>(strrchr(new_path, '/') - new_path) + 1;
  char* const spare = static_cast<char*>(malloc(place + 16));
  if (!spare) return OS_E_NO_MEMORY;
  memcpy(spare, new_path, place);
  for (unsigned i = 0; i < 1000; ++i) {
    snprintf(spare + place, 16, "~old%03u.tmp", i);
    result = f_rename(new_path, spare);
    if (result != FR_EXIST) break;
  }
  if (result == FR_OK) {
    result = f_rename(old_path, new_path);
    if (result == FR_OK) result = f_unlink(spare);
    else f_rename(spare, new_path);
  }
  free(spare);
  return status_of(result);
}

}  // namespace files
