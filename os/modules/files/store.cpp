#include "store.hpp"
#include <stdlib.h>
#include <string.h>

namespace files {
namespace {

// Номера файлов не повторяются, пока не пройдут 16 миллионов. Первый — случайный: иначе после перезапуска службы старый
// номер, который клиент ещё помнит, мог бы подойти к чужому файлу.
uint32_t last_number = static_cast<uint32_t>(os_clock_us());

uint64_t place(const os_request& r) { return static_cast<uint64_t>(r.arg[2]) << 32 | r.arg[1]; }
template <class A, class B> uint32_t least(A a, B b) { return static_cast<uint32_t>(static_cast<uint64_t>(a) < b ? a : b); }

FileUser user_of(const os_request& r) {
  FileUser user = {};
  user.process = r.process;
  strncpy(user.name, r.from, sizeof user.name - 1);
  return user;
}

}  // namespace

bool Listing::add(const char* name, uint32_t type, uint64_t bytes, uint32_t modified) {
  const uint32_t size = static_cast<uint32_t>(sizeof(files_entry) + strlen(name) + 1 + 3) & ~3u;
  if (used_ + size > room_) return false;
  files_entry* const entry = reinterpret_cast<files_entry*>(buffer_ + used_);
  memset(entry, 0, size);
  entry->size = static_cast<uint16_t>(size);
  entry->type = static_cast<uint16_t>(type);
  entry->bytes[0] = static_cast<uint32_t>(bytes);
  entry->bytes[1] = static_cast<uint32_t>(bytes >> 32);
  entry->modified = modified;
  strcpy(entry->name, name);
  used_ += size;
  return true;
}

// ---- Со стороны главного потока ----

Store::Store(const char* name, uint32_t id, uint32_t owner, Holder holder, bool physical) : id(id), owner(owner), holder(holder), physical(physical) {
  strncpy(name_, name, sizeof name_ - 1);
  name_[sizeof name_ - 1] = 0;
  memset(views_, 0, sizeof views_);
  strcpy(views_[0].name, name_);
  view_count_ = 1;                                // том уже виден, хотя диск ещё не читали
}
bool Store::start() { return os_thread_start(&thread_, enter, this, 16384, 6) >= 0; }

// Работа встаёт в следующий круг после того, где у её хозяина уже есть место, а внутри круга — последней.
void Store::push(Job* job) {
  const Holder he = holder_of(job->request);
  job->round = round_;
  for (const auto& row : served_) if (row.holder == he && row.round >= job->round) job->round = row.round + 1;
  for (const Job* j = first_; j; j = j->next) if (holder_of(j->request) == he && j->round >= job->round) job->round = j->round + 1;
  Job** link = &first_;
  while (*link && (*link)->round <= job->round) link = &(*link)->next;
  job->next = *link;
  *link = job;
}
Job* Store::take() {
  Job* const job = first_;
  if (!job) return nullptr;
  first_ = job->next;
  round_ = job->round;
  const Holder he = holder_of(job->request);
  auto* row = served_;                            // своя запись или самая старая
  for (auto& other : served_) {
    if (other.holder == he) { row = &other; break; }
    if (other.round < row->round) row = &other;
  }
  *row = {he, round_};
  return job;
}
// Больше 16 вызовов программы и 32 вызовов службы ядро не даст, но брошенные клиентом оно не считает, а работы от них ждут в очереди.
bool Store::post(Job* job) {
  constexpr int limit = 64;
  {
    env::Guard guard(lock_);
    int his = 0;
    for (const Job* j = first_; j; j = j->next) his += holder_of(j->request) == holder_of(job->request);
    if (his >= limit) return false;
    push(job);
  }
  news_.raise();
  return true;
}
void Store::post_leave(uint32_t client) {          // без очереди: файл, который он писал, может быть уже нужен другому
  Job* job = static_cast<Job*>(calloc(1, sizeof(Job)));
  // Не хватило памяти — подождём, её скоро кто-нибудь вернёт. Забыть об уходе нельзя: файлы ушедшего остались бы заняты навсегда.
  for (int i = 0; !job && i < 200; ++i) {
    env::sleep(10);
    job = static_cast<Job*>(calloc(1, sizeof(Job)));
  }
  if (!job) return;
  job->request.code = OS_CODE_DISCONNECT;
  job->request.client = client;
  {
    env::Guard guard(lock_);
    job->round = round_;
    job->next = first_;
    first_ = job;
  }
  news_.raise();
}
void Store::quit() {
  { env::Guard guard(lock_); quitting_ = true; }
  news_.raise();
}

int Store::part_of(const char* name, size_t length) const {
  const size_t own = strlen(name_);
  if (length < own || memcmp(name, name_, own)) return -1;
  if (length == own) return 0;
  if (length < own + 3 || length > own + 4 || name[own] != '-' || name[own + 1] != 'p') return -1;
  uint32_t number = 0;
  for (size_t i = own + 2; i < length; ++i) {
    if (name[i] < '0' || name[i] > '9') return -1;
    number = number * 10 + name[i] - '0';
  }
  return name[own + 2] != '0' && number > 1 ? static_cast<int>(number - 1) : -1;  // первый том — без номера
}
uint32_t Store::views(files_volume* to, uint32_t limit) {
  env::Guard guard(lock_);
  const uint32_t n = view_count_ < limit ? view_count_ : limit;
  memcpy(to, views_, n * sizeof *to);
  return n;
}
void Store::show(const files_volume* volumes, uint32_t n) {
  env::Guard guard(lock_);
  memcpy(views_, volumes, n * sizeof *volumes);
  view_count_ = n;
}

// ---- Поток диска ----

Job* Store::next_job(uint32_t ms) {
  for (int attempt = 0; ; ++attempt) {
    {
      env::Guard guard(lock_);
      if (quitting_) return nullptr;
      if (Job* const job = take()) return job;
    }
    if (attempt || !ms) return nullptr;
    news_.wait(ms);
  }
}

void Store::run() {
  buffer_ = static_cast<uint8_t*>(malloc(chunk));
  scratch_ = static_cast<Scratch*>(malloc(sizeof(Scratch)));
  begin();
  for (;;) {
    Job* const job = next_job(idle());
    if (job) { serve(job); continue; }
    env::Guard guard(lock_);
    if (quitting_) break;
  }
  while (files_) drop(files_);
  end();
  while (Job* const job = first_) {               // новых не будет: главный поток это хранилище уже забыл
    first_ = job->next;
    const uint32_t ret[4] = {};
    finish(job, OS_E_NO_MEDIA, ret);
  }
  free(scratch_);
  free(buffer_);
}

bool Store::finish(Job* job, int status, const uint32_t ret[4]) {
  end_activity(job->activity);
  bool answered_client = true;
  if (job->request.token) {
    answered_client = os_reply(job->request.token, status, ret, nullptr, 0) == OS_OK;
  }
  if (job->route) forget(job->route);
  free(job);
  return answered_client;
}

// У диска один поток на все разделы. Только этот поток видит открытые файлы и отчёт
// текущей проверки. По завершении проверки её отчёт доступен владельцу, но диск уже свободен.
int Store::busy_info(const Job& job, const files_audit* active) const {
  if (job.part >= view_count_) return OS_E_NOT_FOUND;
  files_busy info = {};
  const FileUser* user;
  if (active) {
    user = &auditor_;
    const uint32_t flags = active->flags;
    info.operation = flags & FILES_AUDIT_FORMAT ? FILES_BUSY_FORMAT :
                     flags & FILES_AUDIT_SURFACE ? FILES_BUSY_SURFACE :
                     flags & FILES_AUDIT_REPAIR ? FILES_BUSY_REPAIR : FILES_BUSY_CHECK;
    info.permille = active->permille;
  } else {
    if (job.request.arg[0] != FILES_BUSY_INCLUDE_OPEN || !files_) return OS_E_NOT_FOUND;
    user = &files_->opened_by;
    info.operation = files_->how & FILES_FOR_WRITE ? FILES_BUSY_WRITE : FILES_BUSY_READ;
  }
  info.process = user->process;
  memcpy(info.name, user->name, sizeof info.name);
  const int sent = os_store(job.request.token, 0, &info, sizeof info);
  return sent < 0 ? sent : static_cast<int>(OS_OK);
}

// Поток диска занят проверкой, открытых файлов на нём нет. Обслуживаем опрос и отмену
// между порциями чтения, не ставим SMB, FTP и приложения в очередь на часы.
bool Store::audit_events(uint32_t client, const files_audit& report) {
  for (int i = 0; i < 64; ++i) {
    Job* job;
    {
      env::Guard guard(lock_);
      if (quitting_) return false;
      job = take();
    }
    if (!job) break;
    const uint32_t code = job->request.code;
    const bool left = code == OS_CODE_DISCONNECT && job->request.client == client;
    uint32_t ret[4] = {};
    int status = OS_E_BUSY;
    if (code == FILES_BUSY) status = busy_info(*job, &report);
    else if (code == FILES_AUDIT_POLL || code == FILES_AUDIT_CANCEL) status = audit(*job, ret);
    finish(job, status, ret);
    if (left) return false;
  }
  return true;
}

void Store::serve(Job* job) {
  const os_request& r = job->request;
  if (r.code == FILES_BUSY) {
    const uint32_t ret[4] = {};
    finish(job, busy_info(*job, nullptr), ret);
    return;
  }
  if (r.code == FILES_AUDIT_START || r.code == FILES_AUDIT_POLL || r.code == FILES_AUDIT_CANCEL ||
      r.code == FILES_FORMAT_PREPARE || r.code == FILES_FORMAT_START || r.code == FILES_SMART) {
    const bool start = r.code == FILES_AUDIT_START || r.code == FILES_FORMAT_START;
    uint32_t ret[4] = {};
    const int status = !buffer_ ? static_cast<int>(OS_E_NO_MEMORY) : r.code == FILES_AUDIT_START && files_ ? static_cast<int>(OS_E_BUSY) : audit(*job, ret);
    if (start && status == OS_OK) {
      auditor_ = user_of(r);
      audit_activity_ = job->activity;
      job->activity = nullptr;
      audit_started(audit_activity_);
    }
    if (finish(job, status, ret) && status == OS_OK && start) run_audit();
    settle();
    end_activity(audit_activity_);
    return;
  }
  if (r.code == OS_CODE_DISCONNECT) {
    for (File* file = files_; file; ) {
      File* const next = file->next;
      if (file->client == r.client) drop(file);
      file = next;
    }
    settle();
    free(job);
    return;
  }
  uint32_t ret[4] = {};
  const bool ready = buffer_ && scratch_;
  int status = ready ? static_cast<int>(OS_OK) : static_cast<int>(OS_E_NO_MEMORY);
  const int more = ready ? step(*job, ret, status) : static_cast<int>(Done);
  settle();
  if (more == Moved) {
    memset(ret, 0, sizeof ret);
    status = dispatch(job->route);
    if (status == later) { end_activity(job->activity); free(job); return; }    // путь теперь у новой работы
  }
  // Архив открывается долго, и клиент мог уйти, не дождавшись: тогда спрашивать дальше незачем.
  const bool gone = more == Again && inside() && os_fetch(r.token, 0, buffer_, 0) == OS_E_BAD_HANDLE;
  if (more == Again && !gone) {                   // уступить тем, кто ждёт
    env::Guard guard(lock_);
    push(job);
    return;
  }
  File* const opened = r.code == FILES_OPEN && status >= 0 ? files_ : nullptr;
  if (!finish(job, status, ret) && opened) drop(opened);  // о номере клиент не узнал и сам файл не закроет
}

// ---- Пути: ссылки и своя папка приложения ----

// /data появляется при первой записи. В пакете создаём только Hello.app/data:
// если пакет удалён или карту сменили, создавать пустую Hello.app нельзя.
bool Store::make_own(const Job& job) {
  Job folder = {};
  folder.request.code = FILES_FOLDER;
  folder.part = job.part;
  folder.path = scratch_->path;
  const char* const path = job.request.code == FILES_RENAME ? job.second : job.path;
  memcpy(scratch_->path, path, job.own);
  scratch_->path[job.own] = 0;
  char* const name = strrchr(scratch_->path, '/');
  uint32_t ret[4] = {};
  bool more = false;
  // У приложений ОС и старых пакетов адрес прежний: …/data/Hello.
  if (name >= scratch_->path + 5 && !memcmp(name - 5, "/data", 5)) {
    *name = 0;
    with_path(folder, ret, more);                  // общую data могла создать соседняя программа
    *name = '/';
  }
  return with_path(folder, ret, more) == OS_OK;
}

const char* Store::link_at(uint32_t part, const char* path) {
  blur_ = OS_OK;
  Job job = {};
  job.request.code = FILES_STAT;
  job.part = part;
  job.path = path;
  uint32_t ret[4] = {};
  bool more = false;
  if (with_path(job, ret, more) != OS_OK || (ret[0] & FILES_KIND) != FILES_IS_FILE) return nullptr;
  file_ = {1, {ret[1], ret[2], ret[3]}, 0};
  if (ret[1] != link_size || ret[2]) return nullptr;
  job.request.code = FILES_OPEN;
  job.request.arg[0] = FILES_FOR_READ;
  File* file = nullptr;
  const int status = open(job, file);
  // Занят — значит, его сейчас пишут, а ссылку пишут не так: это обычный файл.
  if (status != OS_OK) { if (status != OS_E_BUSY) blur_ = status; return nullptr; }
  file->row = -1;
  uint32_t have = 0;
  while (have < link_size) {
    const int got = get(*file, have, scratch_->link + have, link_size - have);
    if (got <= 0) { blur_ = got ? got : static_cast<int>(OS_E_IO); break; }
    have += static_cast<uint32_t>(got);
  }
  close(file);
  return have == link_size ? read_link(scratch_->link) : nullptr;
}

// Поискать ссылку среди папок пути, а если last — и на его последнем месте. true — нашлась, путь уже другой; или ссылок слишком
// много, тогда status — ошибка. По дороге встретился обычный файл — дальше ссылок быть не может, а где он, запоминает job.wall.
bool Store::find_link(Job& job, int which, bool last, int& status) {
  const char* const path = which ? job.second : job.path;
  for (const char* end = path; *end; ) {
    end += 1 + strcspn(end + 1, "/");
    if (!*end && (!last || end == path + 1)) return false;
    const size_t size = static_cast<size_t>(end - path);
    memcpy(scratch_->path, path, size);
    scratch_->path[size] = 0;
    file_ = {};
    blur_ = OS_OK;
    const char* const target = link_at(job.part, scratch_->path);
    // Ссылка это или нет, узнать не вышло. Считать её обычным файлом нельзя: запись пошла бы в неё саму, а не туда, куда она ведёт.
    if (!target && blur_ < 0) { status = blur_; return true; }
    if (!target && file_.length) {
      if (!*end && job.request.code != FILES_LIST) return false;  // это и есть то, что просили, а не папка на пути к нему
      job.wall = file_;
      job.wall.length = static_cast<uint32_t>(size);
      return false;
    }
    if (!target) continue;
    status = follow(job.route, which, end, target);
    return true;
  }
  return false;
}
bool Store::find_links(Job& job, int& status) {
  if (inside()) return false;
  const os_request& r = job.request;
  const bool flags = r.code == FILES_OPEN || r.code == FILES_STAT || r.code == FILES_SET || r.code == FILES_REAL;
  const bool last = (flags || r.code == FILES_LIST || r.code == FILES_SPACE) && !(flags && r.arg[0] & FILES_ITSELF);
  return find_link(job, 0, last, status) || (r.code == FILES_RENAME && !job.walk && find_link(job, 1, false, status));
}

int Store::make_link(const Job& job) {
  Job file_job = {};
  file_job.request.code = FILES_OPEN;
  file_job.request.arg[0] = FILES_FOR_WRITE | FILES_NEW;
  file_job.part = job.part;
  file_job.path = job.path;
  File* file = nullptr;
  int status = open(file_job, file);
  if (status < 0) return status;
  file->row = -1;
  char text[link_size];
  write_link(job.second, text);
  const int written = put(*file, 0, text, link_size);
  status = close(file);
  if (written < 0) status = written;
  else if (written < static_cast<int>(link_size)) status = OS_E_NO_SPACE;
  if (status >= 0) return OS_OK;
  Job remove = {};                                // недописанную ссылку не оставлять
  remove.request.code = FILES_REMOVE;
  remove.part = job.part;
  remove.path = job.path;
  uint32_t ret[4];
  bool more = false;
  with_path(remove, ret, more);
  return status;
}

// Путь, где все ссылки уже пройдены, или текст самой ссылки.
int Store::real(const Job& job) {
  const char* text = seen(job.route);
  if (job.request.arg[0] & FILES_ITSELF) {
    blur_ = OS_OK;
    text = link_at(job.part, job.path);
    if (!text) return blur_ < 0 ? blur_ : static_cast<int>(OS_E_BAD_VALUE);
  }
  const size_t size = strlen(text);
  if (size > job.request.out_size) return OS_E_TOO_BIG;
  const int stored = os_store(job.request.token, 0, text, size);
  return stored < 0 ? stored : static_cast<int>(OS_OK);
}

int Store::path_work(const Job& job, uint32_t ret[4], bool& more) {
  const os_request& r = job.request;
  if (r.code == FILES_LINK) return make_link(job);
  if (r.code != FILES_REAL) return with_path(job, ret, more);
  Job stat = job;
  stat.request.code = FILES_STAT;
  uint32_t about[4] = {};
  const int status = with_path(stat, about, more);  // путь есть?
  return status < 0 || more ? status : real(job);
}

// Ссылка может стоять в любом месте пути. Искать её на каждом шагу каждого вызова незачем: через ссылку диск не пройдёт и ответит
// ошибкой, а открытый файл ссылки виден по размеру — 1067. Но если вызов что-то меняет или спрашивает о самом пути, ищем до него.
int Store::path_step(Job& job, uint32_t ret[4], int& status) {
  const os_request& r = job.request;
  const bool changes = r.code == FILES_RENAME || r.code == FILES_LINK || r.code == FILES_REAL || r.code == FILES_SET || r.code == FILES_SPACE || (r.code == FILES_OPEN && r.arg[0] & FILES_FOR_WRITE);
  if (changes && !job.looked) {
    job.looked = true;
    if (find_links(job, status)) return status < 0 ? Done : Moved;
    if (job.walk) return Moved;                    // здесь ссылок нет: раздача решит, что дальше
  }
  File* file = nullptr;
  int row = -1;
  bool more = false;
  if (r.code == FILES_OPEN) {
    row = Places::take(holder_of(r));
    if (row < 0) { status = OS_E_FULL; return Done; }
  }
  status = row >= 0 ? open(job, file) : path_work(job, ret, more);
  if (status == not_yet) { Places::give(row); status = OS_E_STOPPED; return Again; }
  if (more) return Again;
  const bool small = file ? file->size == link_size : r.code == FILES_STAT && ret[1] == link_size && !ret[2];
  const bool link_like = status == OS_OK && small && !(r.arg[0] & FILES_ITSELF);
  if (!changes && (link_like || (status < 0 && status != OS_E_NO_MEDIA && status != OS_E_IO))) {
    int found = OS_OK;
    if (find_links(job, found)) {
      if (file) close(file);
      if (row >= 0) Places::give(row);
      status = found;
      return found < 0 ? Done : Moved;
    }
  }
  // Путь упёрся в файл. Может быть, это архив, и дальше путь идёт внутри него. Менять там ничего нельзя.
  if (job.wall.length && status < 0 && status != OS_E_NO_MEDIA && status != OS_E_IO) {
    const bool looks = r.code == FILES_STAT || r.code == FILES_LIST || r.code == FILES_REAL || (r.code == FILES_OPEN && !(r.arg[0] & FILES_FOR_WRITE));
    const bool outside = (r.code == FILES_STAT || r.code == FILES_OPEN) && r.arg[0] & FILES_OUTSIDE;
    if (!looks) status = OS_E_READ_ONLY;
    if (looks && !outside) {
      if (row >= 0) Places::give(row);
      go_inside(job.route, job, status);
      return Moved;
    }
  }
  if (job.copy && (status == OS_E_NOT_FOUND || status == OS_E_NO_MEDIA || status == OS_E_IO)) {
    if (row >= 0) Places::give(row);
    leave_copy(job.route);
    return Moved;
  }
  if (status == OS_E_NOT_FOUND && job.own) {
    const bool creates = r.code == FILES_FOLDER || r.code == FILES_RENAME || r.code == FILES_LINK || (r.code == FILES_OPEN && r.arg[0] & (FILES_CREATE | FILES_NEW));
    if (creates && make_own(job)) {
      status = row >= 0 ? open(job, file) : path_work(job, ret, more);
    } else if (!job.path[job.own] && (r.code == FILES_STAT || r.code == FILES_LIST || r.code == FILES_REAL)) {  // сама /data: она есть всегда, пусть и пустая
      status = r.code == FILES_REAL ? real(job) : static_cast<int>(OS_OK);
      ret[0] = r.code == FILES_STAT ? FILES_IS_FOLDER : 0;
    }
  }
  if (row < 0) {
    const bool shows_link = status == OS_OK && small && r.arg[0] & FILES_ITSELF;
    if (shows_link && link_at(job.part, job.path)) ret[0] = (ret[0] & ~static_cast<uint32_t>(FILES_KIND)) | FILES_IS_LINK;
    return Done;
  }
  if (status < 0) { Places::give(row); return Done; }
  file->row = row;
  last_number = (last_number + 1) & 0xFFFFFF;
  file->number = id << 24 | last_number;
  file->client = r.client;
  file->opened_by = user_of(r);
  file->activity = job.activity;
  job.activity = nullptr;
  file->how = r.arg[0];
  file->next = files_;
  files_ = file;
  ret[0] = file->number;
  ret[1] = static_cast<uint32_t>(file->size);
  ret[2] = static_cast<uint32_t>(file->size >> 32);
  return Done;
}

int Store::step(Job& job, uint32_t ret[4], int& status) {
  const os_request& r = job.request;
  const bool by_number = r.code == FILES_CLOSE || r.code == FILES_READ || r.code == FILES_WRITE || r.code == FILES_RESIZE || r.code == FILES_SYNC || r.code == FILES_WHERE;
  if (!by_number) return path_step(job, ret, status);
  File* const file = find(r, status);
  if (!file) return Done;
  if (r.code == FILES_CLOSE) { status = drop(file); return Done; }
  if (file->dead) { status = file->dead; return Done; }
  const uint32_t need = r.code == FILES_READ || r.code == FILES_WHERE ? FILES_FOR_READ : r.code == FILES_SYNC ? 0u : FILES_FOR_WRITE;
  if ((file->how & need) != need) { status = OS_E_BAD_HANDLE; return Done; }
  switch (r.code) {
    case FILES_READ: return read_step(job, *file, status);
    case FILES_WRITE: return write_step(job, *file, ret, status);
    case FILES_RESIZE: return resize_step(job, *file, status);
    case FILES_WHERE: status = file->how & FILES_FOR_WRITE ? static_cast<int>(OS_E_BAD_VALUE) : where(job, *file, ret); return Done;
    default: status = save(*file); return Done;
  }
}

File* Store::find(const os_request& r, int& status) {
  for (File* f = files_; f; f = f->next) if (f->number == r.arg[0] && f->client == r.client) return f;
  status = OS_E_BAD_HANDLE;
  return nullptr;
}
int Store::drop(File* file) {
  for (File** link = &files_; *link; link = &(*link)->next) if (*link == file) { *link = file->next; break; }
  Activity* work = file->activity;
  const int row = file->row, status = close(file);
  end_activity(work);
  Places::give(row);
  return status;
}

int Store::read_step(Job& job, File& file, int& status) {
  const uint32_t want = job.request.out_size;
  const uint64_t at = place(job.request) + job.done;
  if (job.done >= want || at >= file.size) return Done;
  uint32_t part = least(want - job.done, chunk - (at & 511));  // дальше — ровно по секторам
  part = least(part, file.size - at);
  int got = static_cast<int>(part);
  if (at >= file.valid) {
    memset(buffer_, 0, part);
  } else {
    fast_read_ = job.request.arg[3] == FILES_READ_FAST && !(file.how & FILES_FOR_WRITE);
    got = get(file, at, buffer_, least(part, file.valid - at));
    fast_read_ = false;
    if (got == not_yet) return Again;
    if (got <= 0) { status = got ? got : static_cast<int>(OS_E_IO); return Done; }
  }
  const int stored = os_store(job.request.token, job.done, buffer_, static_cast<size_t>(got));
  if (stored < 0) { status = stored; return Done; }
  job.done += static_cast<uint32_t>(got);
  return job.done < want && at + static_cast<uint32_t>(got) < file.size ? Again : Done;
}

// Записать нули с from, но не дальше to: одну порцию. Возвращает, сколько записано, или ошибку.
int Store::zeros(File& file, uint64_t from, uint64_t to) {
  const uint32_t part = least(to - from, chunk);
  memset(buffer_, 0, part);
  file.dirty = true;
  const int written = put(file, from, buffer_, part);
  if (written >= 0 && static_cast<uint32_t>(written) < part) return OS_E_NO_SPACE;
  return written;
}
// Довести файл до размера to нулями. true — порция записана, нужна ещё одна. Места не хватило — размер прежний.
bool Store::fill(Job& job, File& file, uint64_t to, int& status) {
  if (file.valid < file.size) {                   // сперва затереть мусор: дальше весь файл будет считаться данными
    const int written = zeros(file, file.valid, file.size);
    if (written < 0) { status = written; return false; }
    file.valid += static_cast<uint32_t>(written);
    return true;
  }
  if (file.size >= to) return false;
  if (!job.growing) { job.growing = true; job.size_before = job.size_expected = file.size; }
  const int written = zeros(file, file.size, to);
  if (written > 0) {
    file.valid = file.size += static_cast<uint32_t>(written);
    job.size_expected = file.size;
    return true;
  }
  status = written ? written : static_cast<int>(OS_E_NO_SPACE);
  // Возвращать прежний размер можно, только если за это время файл не дописал кто-то ещё.
  if (file.size == job.size_expected && cut(file, job.size_before) == OS_OK) file.valid = file.size = job.size_before;
  return false;
}

int Store::write_step(Job& job, File& file, uint32_t ret[4], int& status) {
  const uint32_t size = job.request.in_size;
  const uint64_t from = place(job.request), limit = largest_for(file);
  if (!size) return Done;
  if (from > limit || size > limit - from) { status = OS_E_TOO_BIG; return Done; }
  if (!job.done) {
    if (fill(job, file, from, status)) return Again;
    if (status < 0) return Done;
  }
  const uint64_t at = from + job.done;
  ret[0] = job.done;
  const int got = os_fetch(job.request.token, job.done, buffer_, least(size - job.done, chunk - (at & 511)));
  if (got <= 0) { status = got ? got : static_cast<int>(OS_E_IO); return Done; }
  file.dirty = true;
  const int written = put(file, at, buffer_, static_cast<uint32_t>(got));
  if (written < 0) { status = written; return Done; }
  job.done += static_cast<uint32_t>(written);
  ret[0] = job.done;
  if (at + static_cast<uint32_t>(written) > file.size) file.valid = file.size = at + static_cast<uint32_t>(written);
  if (written < got) { status = OS_E_NO_SPACE; return Done; }
  return job.done < size ? Again : Done;
}

int Store::resize_step(Job& job, File& file, int& status) {
  const uint64_t target = place(job.request);
  if (target > largest_for(file)) { status = OS_E_TOO_BIG; return Done; }
  if (target < file.size && !job.growing) {
    file.dirty = true;
    status = cut(file, target);
    if (status < 0) return Done;
    file.size = target;
    if (file.valid > target) file.valid = target;
  }
  return fill(job, file, target, status) ? Again : Done;
}

int Store::send(const Job& job, Listing& listing, uint32_t ret[4], bool full, uint32_t next) {
  if (full && !listing.used()) return OS_E_TOO_BIG;  // не поместилась даже одна запись
  const size_t folder = job.path[1] ? strlen(job.path) : 0;
  for (uint32_t at = 0; at < listing.used(); ) {  // показать ссылки: по размеру их не больше горсти
    files_entry* const entry = reinterpret_cast<files_entry*>(listing.data() + at);
    at += entry->size;
    if ((entry->type & FILES_KIND) != FILES_IS_FILE || entry->bytes[0] != link_size || entry->bytes[1] || folder + 2 + strlen(entry->name) > path_limit) continue;
    memcpy(scratch_->path, job.path, folder);
    scratch_->path[folder] = '/';
    strcpy(scratch_->path + folder + 1, entry->name);
    if (link_at(job.part, scratch_->path)) entry->type = static_cast<uint16_t>((entry->type & ~FILES_KIND) | FILES_IS_LINK);
  }
  ret[0] = next;
  const int stored = listing.used() ? os_store(job.request.token, 0, listing.data(), listing.used()) : static_cast<int>(OS_OK);
  return stored < 0 ? stored : static_cast<int>(OS_OK);
}

}  // namespace files
