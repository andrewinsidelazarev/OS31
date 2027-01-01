// Диск с томами FAT12, FAT16, FAT32 и exFAT.
//
// НОСИТЕЛЬ МОГУТ СМЕНИТЬ. Устройство само замечает это и отвечает OS_E_NO_MEDIA (abi/block.h). Тогда тома
// закрываются, открытые файлы умирают, а следующее обращение по пути читает диск заново. Если к диску не
// обращались две секунды, перед работой с путём его спрашивают, тот ли он.
//
// СОХРАНЕНИЕ. FatFs держит в памяти последний сектор файла и сведения о его размере. Чтобы выключение питания не
// отняло записанное, изменённые файлы сохраняются сами — не позже чем через две секунды.
//
// ЗАПИСЬ НЕ УДАЛАСЬ. FatFs продолжала бы держать у себя недописанный сектор и отвергала бы всё остальное. Поэтому том
// закрывается, как при смене носителя, только файлы отвечают OS_E_IO, и открывается заново.
//
// СВОБОДНОЕ МЕСТО. Даже на чистом FAT32 счётчик FSInfo может отставать. Один раз проходим таблицу FAT, а у exFAT —
// карту занятости: на большой карте это мегабайты. Счёт идёт порциями по 32 КБ, между ними диск работает для других. Что они за это
// время заняли или освободили в уже пройденной части, поправляет сама FatFs (count_next и count_free в FATFS — наша добавка).
// До конца счёта первая запись оставляет в FSInfo «неизвестно». Уточняем число в простое или по FILES_FLUSH.
//
// ПАПКИ И ТАБЛИЦЫ FatFs читает по одному сектору. Чтобы это не доходило до диска, между ними стоит кэш — cache.hpp.
#pragma once
#include "block_client.hpp"
#include "fatfs_port.hpp"
#include "ff.h"
#include "store.hpp"

namespace files {

class FatDisk : public Store {
 public:
  FatDisk(const char* name, uint32_t id, uint32_t owner, Holder holder, int port, bool later) : Store(name, id, owner, holder, true), disk_(port), cache_(disk_, holder), later_(later) {}

 private:
  struct Volume {
    FATFS fs;
    int number;            // номер тома в FatFs
    uint32_t start;        // первый блок на диске
    uint32_t count;        // граница раздела, даже если BPB сообщает другую длину
  };
  struct FatFile : File {
    FIL fil;
    Volume* volume;
    uint32_t place[2];     // где на диске запись о файле в папке: по ней узнаём, что это тот же файл
    DWORD* map;            // из каких кусков состоит: для быстрых переходов и FILES_WHERE
    uint32_t no_map_until; // мс: на карту не хватило памяти, раньше не пробовать; 0 — такого не было
  };

  void begin() override;
  void end() override;
  int open(const Job& job, File*& file) override;
  int close(File* file) override;
  int get(File& file, uint64_t at, void* to, uint32_t size) override;
  int put(File& file, uint64_t at, const void* from, uint32_t size) override;
  int cut(File& file, uint64_t size) override;
  int save(File& file) override;
  uint64_t largest() override { return 0xFFFFFFFF; }
  uint64_t largest_for(File& file) override { return static_cast<FatFile&>(file).volume->fs.fs_type == FS_EXFAT ? 1ull << 62 : largest(); }
  int where(const Job& job, File& file, uint32_t ret[4]) override;
  int with_path(const Job& job, uint32_t ret[4], bool& more) override;
  void settle() override;
  friend class Audit;
  int audit(const Job& job, uint32_t* ret) override;
  void run_audit() override;
  files_audit report_ = {};
  uint32_t audit_part_ = 0, audit_owner_ = 0, audit_token_ = 0;
  bool cancel_audit_ = false;
  struct FormatPlan {
    uint32_t ticket, owner, part, since, writes, system;
    uint32_t start, count, type_offset;
    char label[12];
    uint8_t mbr[72], boot[120];  // подпись диска и таблица разделов, заголовок тома
  } plan_ = {};
  int prepare_format(const Job& job, uint32_t* ret);
  int format_layout(const Volume& v, FormatPlan& plan);
  int run_format(Volume& v);
  int update_type();
  static void formatting(void* context, uint32_t sector);
  uint32_t idle() override;

  // Носитель и тома
  void look(bool ask);
  void mount_all();
  bool mount(uint32_t start, uint32_t count);
  void unmount_all(int error);
  void publish();
  Volume* volume(uint32_t part, int& status);
  static int read_blocks(void* self, uint32_t block, uint32_t count, void* to);

  // Операции с путём
  int path_once(const Job& job, uint32_t ret[4], bool& more);
  int open_once(const Job& job, File*& file);
  const char* full(const Volume& v, const char* path, int which = 0);
  int stat(const char* path, uint32_t ret[4]);
  int list(const Job& job, Volume& v, uint32_t ret[4]);
  int set(const Volume& v, const char* path, const os_request& r);
  int remove(const char* path);
  int rename(Volume& v, const char* from, const char* to);
  bool into_itself(Volume& v, const char* folder, const char* to);
  int save_all();
  int count_free(Volume& v, bool& more);
  int finish_count(Volume& v, bool& more);

  void place_of(const FIL& fil, uint32_t place[2]) const;
  FatFile* same(const Volume& v, const uint32_t place[2]) const;
  FatFile* open_as(const Volume& v, const char* path);
  bool busy(const Volume& v, const char* path) { return open_as(v, path); }
  bool make_map(FatFile& file);
  int seek(FatFile& file, uint64_t at);
  int status_of(FRESULT result) const;
  void forget_cursor();

  BlockClient disk_;
  SectorCache cache_;
  const bool later_;
  uint32_t state_ = FILES_VOLUME_UNKNOWN;
  BlockClient::Info media_ = {};
  Volume* volumes_[volume_limit] = {};
  uint32_t volume_count_ = 0;
  files_volume shown_[volume_limit];
  uint32_t dirty_since_ = 0;
  bool dirty_ = false;

  // Где остановился прошлый FILES_LIST: большая папка читается дальше, а не с начала.
  struct { char* path; Volume* volume; FF_DIR folder; uint32_t index; bool has_item; } cursor_ = {};
  FILINFO listed_;         // последняя запись, прочитанная из этой папки
  FILINFO item_;           // для всего остального
  FIL probe_;              // для вопроса «открыт ли этот файл»: FIL велик, на стеке ему не место
  char names_[2][path_limit + 8];
};

}  // namespace files
