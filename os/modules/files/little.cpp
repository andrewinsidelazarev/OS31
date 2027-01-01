#include "little.hpp"
#include <stdlib.h>
#include <string.h>

namespace files {
namespace {

int error_of(int code) {  // ошибка LittleFS → ошибка ОС
  switch (code) {
    case LFS_ERR_NOENT: return OS_E_NOT_FOUND;
    case LFS_ERR_EXIST: case LFS_ERR_NOTEMPTY: return OS_E_EXISTS;
    case LFS_ERR_NOTDIR: case LFS_ERR_ISDIR: case LFS_ERR_INVAL: case LFS_ERR_BADF: case LFS_ERR_NAMETOOLONG: return OS_E_BAD_VALUE;
    case LFS_ERR_NOSPC: return OS_E_NO_SPACE;
    case LFS_ERR_FBIG: return OS_E_TOO_BIG;
    case LFS_ERR_NOMEM: return OS_E_NO_MEMORY;
    default: return code < 0 ? static_cast<int>(OS_E_IO) : code;
  }
}

// ---- Диск под LittleFS ----

BlockClient& disk_of(const lfs_config* config) { return *static_cast<BlockClient*>(config->context); }
int lfs_status(int status) { return status < 0 ? LFS_ERR_IO : LFS_ERR_OK; }
int disk_read(const lfs_config* c, lfs_block_t at, lfs_off_t offset, void* to, lfs_size_t size) { return lfs_status(disk_of(c).read(at, offset, to, size)); }
int disk_write(const lfs_config* c, lfs_block_t at, lfs_off_t offset, const void* from, lfs_size_t size) { return lfs_status(disk_of(c).write(at, offset, from, size)); }
int disk_erase(const lfs_config* c, lfs_block_t at) { return lfs_status(disk_of(c).erase(at, 1)); }
int disk_sync(const lfs_config* c) { return lfs_status(disk_of(c).sync()); }

}  // namespace

bool Little::mount() {
  BlockClient::Info info;
  if (disk_.info(info) < 0) return false;
  config_.context = &disk_;
  config_.read = disk_read; config_.prog = disk_write; config_.erase = disk_erase; config_.sync = disk_sync;
  config_.read_size = 128; config_.prog_size = 128; config_.cache_size = 1024; config_.lookahead_size = 512;
  config_.block_size = info.block_size; config_.block_count = info.blocks;
  config_.block_cycles = 500;  // после стольких перезаписей блок меняется на другой: flash изнашивается ровно
  const int fault = lfs_mount(&fs_, &config_);
  if (fault == LFS_ERR_OK) return true;
  // Отформатировать можно только пустой диск. Если файлы на нём были, а он не читается, это решает
  // пользователь: служба молча ничего не стирает. Не хватило памяти или не ответил сам диск — это тоже не «пустой». Начало диска записано
  // дважды, в двух первых блоках, и один из них бывает стёрт: смотрим оба.
  bool empty = fault == LFS_ERR_CORRUPT;
  uint32_t words[64];
  for (uint32_t at = 0; empty && at < 2 * info.block_size; at += sizeof words) {
    if (disk_.read(at / info.block_size, at % info.block_size, words, sizeof words) < 0) return false;
    for (const uint32_t word : words) empty = empty && word == 0xFFFFFFFF;
  }
  if (!empty) { env::print(env::Error, "volume /%s cannot be read: %d", name(), fault); return false; }
  env::print(env::Info, "volume /%s is empty, creating a file system", name());
  return lfs_format(&fs_, &config_) == LFS_ERR_OK && lfs_mount(&fs_, &config_) == LFS_ERR_OK;
}

void Little::begin() {
  mounted_ = mount();
  files_volume view = {};
  view.state = mounted_ ? FILES_VOLUME_READY : FILES_VOLUME_STRANGE;
  view.system = FILES_LITTLEFS;
  view.kbytes = config_.block_count * (config_.block_size / 1024);
  strcpy(view.name, name());
  strcpy(view.device, disk_.device());
  show(&view, 1);
}
void Little::end() { if (mounted_) lfs_unmount(&fs_); disk_.close(); }

// Файл читают сколько угодно клиентов или пишет один. Файл узнаём по пути: других имён у него здесь нет.
int Little::open(const Job& job, File*& out) {
  if (!mounted_) return OS_E_IO;
  const uint32_t how = job.request.arg[0];
  const bool write = how & FILES_FOR_WRITE;
  for (const File* f = files(); f; f = f->next) {
    if (!strcmp(static_cast<const LittleFile*>(f)->path, job.path) && (write || f->how & FILES_FOR_WRITE)) return OS_E_BUSY;
  }
  LittleFile* const file = static_cast<LittleFile*>(calloc(1, sizeof(LittleFile)));
  if (!file) return OS_E_NO_MEMORY;
  file->path = strdup(job.path);
  if (!file->path) { free(file); return OS_E_NO_MEMORY; }
  int flags = write ? LFS_O_RDWR : LFS_O_RDONLY;
  if (how & (FILES_CREATE | FILES_NEW)) flags |= LFS_O_CREAT;
  if (how & FILES_NEW) flags |= LFS_O_EXCL;
  if (how & FILES_EMPTY) flags |= LFS_O_TRUNC;
  const int result = lfs_file_open(&fs_, &file->file, job.path, flags);
  if (result < 0) { free(file->path); free(file); return error_of(result); }
  file->valid = file->size = static_cast<uint32_t>(lfs_file_size(&fs_, &file->file));
  out = file;
  return OS_OK;
}
int Little::close(File* file) {
  const int result = error_of(lfs_file_close(&fs_, &static_cast<LittleFile*>(file)->file));
  free(static_cast<LittleFile*>(file)->path);
  free(file);
  return result;
}
int Little::get(File& file, uint64_t at, void* to, uint32_t size) {
  lfs_file_t* const f = &static_cast<LittleFile&>(file).file;
  const int sought = lfs_file_seek(&fs_, f, static_cast<lfs_soff_t>(at), LFS_SEEK_SET);
  return error_of(sought < 0 ? sought : lfs_file_read(&fs_, f, to, size));
}
int Little::put(File& file, uint64_t at, const void* from, uint32_t size) {
  lfs_file_t* const f = &static_cast<LittleFile&>(file).file;
  const int sought = lfs_file_seek(&fs_, f, static_cast<lfs_soff_t>(at), LFS_SEEK_SET);
  return error_of(sought < 0 ? sought : lfs_file_write(&fs_, f, from, size));
}
int Little::cut(File& file, uint64_t size) { return error_of(lfs_file_truncate(&fs_, &static_cast<LittleFile&>(file).file, static_cast<lfs_off_t>(size))); }
int Little::save(File& file) {
  file.dirty = false;
  return error_of(lfs_file_sync(&fs_, &static_cast<LittleFile&>(file).file));
}
int Little::where(const Job&, File&, uint32_t*) { return OS_E_NO_OPERATION; }  // файл здесь разбросан по кускам блоков

int Little::list(const Job& job, uint32_t ret[4]) {
  lfs_dir_t folder;
  int result = lfs_dir_open(&fs_, &folder, job.path);
  if (result < 0) return error_of(result);
  const os_request& r = job.request;
  Listing listing(buffer(), r.out_size < chunk ? r.out_size : chunk);
  lfs_info info;
  uint32_t index = 0;
  bool full = false;
  while ((result = lfs_dir_read(&fs_, &folder, &info)) > 0) {
    if (!strcmp(info.name, ".") || !strcmp(info.name, "..") || index++ < r.arg[0]) continue;
    const bool is_folder = info.type == LFS_TYPE_DIR;
    if (listing.add(info.name, is_folder ? FILES_IS_FOLDER : FILES_IS_FILE, is_folder ? 0 : info.size, 0)) continue;
    full = true;       // остальное — следующим вызовом
    break;
  }
  lfs_dir_close(&fs_, &folder);
  return result < 0 ? error_of(result) : send(job, listing, ret, full, full ? index - 1 : 0);
}

bool Little::busy(const char* path) const {
  for (const File* f = files(); f; f = f->next) if (!strcmp(static_cast<const LittleFile*>(f)->path, path)) return true;
  return false;
}

// Переименовать. У папки внутри могут быть открытые файлы: LittleFS это не мешает, а мы помним их пути — они станут
// другими. Память под новые пути берём заранее: после переименования отступать поздно.
int Little::rename(const char* from, const char* to) {
  if (busy(from) || busy(to)) return OS_E_BUSY;
  const size_t length = strlen(from);
  const auto inside = [&](const LittleFile& file) { return !strncmp(file.path, from, length) && file.path[length] == '/'; };
  struct Path { Path* next; LittleFile* file; char* text; };
  Path* paths = nullptr;
  int status = OS_OK;
  for (File* f = files(); f && status == OS_OK; f = f->next) {
    LittleFile* const file = static_cast<LittleFile*>(f);
    if (!inside(*file)) continue;
    Path* const path = static_cast<Path*>(malloc(sizeof(Path)));
    char* const text = static_cast<char*>(malloc(strlen(to) + strlen(file->path + length) + 1));
    if (path && text) {
      strcpy(text, to);
      strcat(text, file->path + length);
      *path = {paths, file, text};
      paths = path;
    } else {
      free(path);
      free(text);
      status = OS_E_NO_MEMORY;
    }
  }
  if (status == OS_OK) status = error_of(lfs_rename(&fs_, from, to));
  while (Path* const path = paths) {
    paths = path->next;
    if (status == OS_OK) { char* const old = path->file->path; path->file->path = path->text; path->text = old; }
    free(path->text);
    free(path);
  }
  return status;
}

int Little::with_path(const Job& job, uint32_t ret[4], bool&) {
  if (!mounted_) return OS_E_IO;
  switch (job.request.code) {
    case FILES_STAT: {
      lfs_info info;
      const int result = lfs_stat(&fs_, job.path, &info);
      if (result < 0) return error_of(result);
      ret[0] = info.type == LFS_TYPE_DIR ? FILES_IS_FOLDER : FILES_IS_FILE;
      ret[1] = info.type == LFS_TYPE_DIR ? 0 : info.size;
      return OS_OK;
    }
    case FILES_LIST: return list(job, ret);
    case FILES_REMOVE: return busy(job.path) ? static_cast<int>(OS_E_BUSY) : error_of(lfs_remove(&fs_, job.path));
    case FILES_RENAME: return rename(job.path, job.second);
    case FILES_FOLDER: return error_of(lfs_mkdir(&fs_, job.path));
    case FILES_SPACE: {
      const int used = lfs_fs_size(&fs_);
      if (used < 0) return error_of(used);
      const uint32_t kb = config_.block_size / 1024;
      ret[0] = config_.block_count * kb;
      ret[1] = (config_.block_count - static_cast<uint32_t>(used)) * kb;
      return OS_OK;
    }
    case FILES_FLUSH: {
      int result = OS_OK;
      for (File* f = files(); f; f = f->next) if (f->dirty) { const int saved = save(*f); if (saved < 0) result = saved; }
      return result;
    }
    case FILES_CHECK: return OS_OK;
  }
  return OS_E_NO_OPERATION;
}

}  // namespace files
