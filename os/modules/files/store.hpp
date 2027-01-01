// Хранилище — один диск со своим потоком. Общая часть: очередь работ, открытые файлы, передача данных.
//
// ЗАЧЕМ ПОТОК НА ДИСК. Диск IDE раскручивается полминуты, карта Evo читается в сто раз медленнее flash. Если бы всё
// делал один поток, программа, которой нужны настройки из /sys, ждала бы чужой диск. А так главный поток только
// раздаёт работы и всегда свободен.
//
// ПОРЦИИ. Чтение и запись идут кусками по 32 КБ. После куска работа, если ждут другие, снова встаёт в очередь.
// Поэтому копирование большого файла не останавливает музыку, которая читается с того же диска. Так же считается свободное место.
//
// ОЧЕРЕДЬ ИДЁТ КРУГАМИ: в каждом круге — по одной работе от каждой программы и службы. Программа, у которой ждут сразу шестнадцать
// чтений, получает за круг столько же, сколько та, что просит по одному, и никого не задерживает.
#pragma once
#include "env.hpp"
#include "files.h"
#include "guard.hpp"
#include "links.hpp"
#include "os.h"
#include "places.hpp"

namespace files {

constexpr uint32_t path_limit = 1024;             // байтов в пути
constexpr uint32_t chunk = 32768;

struct Route;                                     // путь вызова (files.cpp): как его назвал клиент и куда он ведёт

struct Wall {                                     // путь упёрся в файл: дальше он, может быть, идёт внутри архива (box.hpp)
  uint32_t length;                                // сколько букв пути занимает сам файл; 0 — ни во что не упёрлись
  uint32_t about[3];                              // размер файла, младшая и старшая половина, и когда он изменён
  int was;                                        // чем ответил диск
};

struct Job {                                      // вызов клиента, отданный хранилищу
  Job* next;
  Activity* activity;
  os_request request;                             // code, номер вызова и клиент; нет token — ответа не ждут
  uint64_t round;                                 // в каком круге очереди
  uint32_t part;                                  // какой том диска: 0 — первый
  uint32_t ticket;                                // только FILES_FORMAT_PREPARE
  uint32_t done;                                  // сколько уже передано
  uint64_t size_before, size_expected;            // для отката, если места не хватило
  bool growing;
  bool looked;                                    // ссылок на пути уже поискали
  bool walk;                                      // только поискать ссылки: у переименования пути пока ведут на разные диски
  bool copy;                                      // путь — в копии приложения; не вышло — есть само приложение
  Route* route;                                   // у вызовов с путём; память принадлежит работе
  const char* path;                               // путь внутри тома: /папка/файл
  const char* second;                             // новое имя при переименовании или текст новой ссылки
  Wall wall;                                      // у диска: во что упёрся путь
  Wall box;                                       // у Box: где в пути кончается архив; path здесь — настоящий путь целиком, вместе с томом
  size_t own;                                     // путь, куда пишут, — внутри /data: сколько его букв занимает она сама. На диске её может ещё не быть
};

constexpr int later = 1;                          // ответит хранилище
constexpr int not_yet = -1000;                    // open и get: ещё не готово, спросить снова, когда опять дойдёт очередь. Клиенту такое не отвечают
// Отдать вызов тому диску, куда теперь ведёт путь: later — отдан, иначе — ошибка. Зовут и потоки дисков.
int dispatch(Route* route);
// В path (which 0) или second (1) — ссылка с текстом target; end — где кончается её имя. Меняет путь.
int follow(Route* route, int which, const char* end, const char* target);
void go_inside(Route* route, const Job& job, int was);  // путь упёрся в файл job.wall: дальше его ищет Box
void leave_copy(Route* route);                    // копии приложения больше не верить
const char* seen(const Route* route);             // путь, каким его видит клиент
void forget(Route* route);

struct FileUser {
  uint32_t process;
  char name[OS_NAME_SIZE];
};

struct File {
  File* next;
  Activity* activity;
  uint32_t number, client, how;                   // how — FILES_FOR_...
  FileUser opened_by;
  int row;                                        // в Places
  int dead;                                       // файла больше нет: чем отвечать (OS_E_NO_MEDIA)
  bool dirty;                                     // писали после последнего сохранения
  uint64_t size;
  uint64_t valid;                                 // дальше этого места на диске не данные, а мусор: читать как нули
};

// Ответ на FILES_LIST: записи files_entry подряд.
class Listing {
 public:
  Listing(uint8_t* buffer, uint32_t room) : buffer_(buffer), room_(room) {}
  bool add(const char* name, uint32_t type, uint64_t bytes, uint32_t modified);  // false — места больше нет
  uint32_t used() const { return used_; }
  uint8_t* data() const { return buffer_; }
 private:
  uint8_t* const buffer_;
  const uint32_t room_;
  uint32_t used_ = 0;
};

class Store {
 public:
  Store(const char* name, uint32_t id, uint32_t owner, Holder holder, bool physical = false);
  bool start();                                   // запустить поток
  bool finished() const { return !thread_.alive; }  // поток закончил: хранилище можно освобождать

  // Для главного потока.
  bool post(Job* job);                            // false — работ от этого клиента в очереди уже слишком много
  void post_leave(uint32_t client);               // клиент ушёл: закрыть его файлы
  void quit();                                    // дальше работать не с чем
  virtual int part_of(const char* name, size_t length) const;  // evo → 0, evo-p2 → 1; не этот диск → -1
  uint32_t views(files_volume* to, uint32_t limit);    // что с томами сейчас; диск не трогает

  Store* next = nullptr;
  const uint32_t id, owner;                       // номер диска и клиент, который его подключил
  const Holder holder;                            // …и чья это доля дисков
  const bool physical;                            // носитель, в отличие от полки или представления архива
  const char* name() const { return name_; }

 protected:
  // Что умеет файловая система. Итог — 0 и больше или OS_E_...
  virtual void begin() = 0;                       // поток начался
  virtual void end() = 0;                         // …и заканчивается
  virtual int open(const Job& job, File*& file) = 0;
  virtual int close(File* file) = 0;              // дописать, если жив, и освободить память
  bool fast_read_ = false;  // только на время одного шага FILES_READ
  virtual int get(File& file, uint64_t at, void* to, uint32_t size) = 0;          // сколько прочитано
  virtual int put(File& file, uint64_t at, const void* from, uint32_t size) = 0;  // сколько записано
  virtual int cut(File& file, uint64_t size) = 0;
  virtual int save(File& file) = 0;
  virtual uint64_t largest() = 0;                 // какой файл ещё возможен
  virtual uint64_t largest_for(File&) { return largest(); }
  virtual int where(const Job& job, File& file, uint32_t ret[4]) = 0;
  // STAT, LIST, REMOVE, RENAME, FOLDER, SPACE, CHECK, FLUSH. more — сделана только порция: позвать ещё раз, когда дойдёт очередь.
  virtual int with_path(const Job& job, uint32_t ret[4], bool& more) = 0;
  virtual void settle() {}                        // после каждой работы: не пропал ли носитель
  virtual uint32_t idle() { return OS_FOREVER; }  // работ нет или пора заняться своим; через сколько мс позвать снова
  bool waiting() { env::Guard guard(lock_); return first_ || quitting_; }
  virtual int audit(const Job&, uint32_t*) { return OS_E_NO_OPERATION; }
  virtual void run_audit() {}
  bool audit_events(uint32_t client, const files_audit& report);
  Activity* audit_activity_ = nullptr;

  void show(const files_volume* volumes, uint32_t count);  // обновить то, что отдаёт views()
  File* files() const { return files_; }
  int send(const Job& job, Listing& listing, uint32_t ret[4], bool full = false, uint32_t next = 0);  // full — не поместилась запись next
  uint8_t* buffer() const { return buffer_; }
  virtual const char* link_at(uint32_t part, const char* path);  // куда ведёт ссылка; nullptr — это не ссылка или прочитать её не вышло (blur_)
  virtual bool inside() const { return false; }   // это Box: ссылок здесь не бывает, а ждать приходится долго
  static constexpr uint32_t volume_limit = 8;

 private:
  enum { Done, Again, Moved };                    // Moved — путь стал другим: раздать заново
  static void enter(void* self) { static_cast<Store*>(self)->run(); }
  void run();
  Job* next_job(uint32_t ms);
  void push(Job* job);
  Job* take();
  void serve(Job* job);
  int busy_info(const Job& job, const files_audit* active) const;
  int step(Job& job, uint32_t ret[4], int& status);
  int path_step(Job& job, uint32_t ret[4], int& status);
  int path_work(const Job& job, uint32_t ret[4], bool& more);
  bool make_own(const Job& job);
  int make_link(const Job& job);
  int real(const Job& job);
  bool find_link(Job& job, int which, bool last, int& status);
  bool find_links(Job& job, int& status);
  int read_step(Job& job, File& file, int& status);
  int write_step(Job& job, File& file, uint32_t ret[4], int& status);
  int resize_step(Job& job, File& file, int& status);
  int zeros(File& file, uint64_t from, uint64_t to);
  bool fill(Job& job, File& file, uint64_t to, int& status);
  File* find(const os_request& request, int& status);
  int drop(File* file);
  bool finish(Job* job, int status, const uint32_t ret[4]);  // false — клиент ответа не дождался

  char name_[32];
  os_thread thread_ = {};
  env::Mutex lock_;                               // очередь и views_
  env::Signal news_;
  Job* first_ = nullptr;                          // по кругам, внутри круга — кто раньше пришёл
  uint64_t round_ = 0;                            // какой круг идёт
  struct { Holder holder; uint64_t round; } served_[32] = {};  // чья работа и в каком круге взята последней: в том же круге второй раз нельзя
  bool quitting_ = false;
  files_volume views_[volume_limit];
  uint32_t view_count_ = 0;
  File* files_ = nullptr;
  FileUser auditor_ = {};
  uint8_t* buffer_ = nullptr;                     // chunk байтов: одна порция данных
  struct Scratch { char path[path_limit], link[link_size + 1]; }* scratch_ = nullptr;  // для поиска ссылок
  int blur_ = 0;                                  // почему link_at не прочитал файл, похожий на ссылку; 0 — прочитал
  Wall file_ = {};                                // link_at нашёл на этом месте не ссылку, а обычный файл: length — 1
};

}  // namespace files
