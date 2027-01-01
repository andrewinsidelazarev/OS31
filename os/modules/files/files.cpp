// Служба files: файлы всех дисков ОС. Договор — в abi/files.h.
//
// Главный поток принимает вызовы, проверяет права и отдаёт работу хранилищу (Store) — тому диску, о котором речь.
// Сам он ни одного диска не ждёт, поэтому медленный диск не мешает остальным.
//
// ПУТЬ ВЫЗОВА (Route) хранится в двух видах: как его видит клиент и где это на самом деле. Они разные у /app и /data — своих папок
// приложения. Встретил поток диска ссылку — путь меняется, и вызов раздаётся заново, как будто клиент сам назвал новый. Поэтому права
// всегда проверены для того места, куда путь привёл, а не для того, откуда начался.
//
// Служба не знает, какие в плате диски. /sys есть всегда, остальные приносят дисковые модули: они сообщают о диске
// (FILES_ATTACH) и дают порт, через который его читать. Новый вид дисков — это новый модуль, а здесь менять нечего.
#include <ctype.h>
#include <initializer_list>
#include <new>
#include <stdlib.h>
#include <string.h>
#include "box.hpp"
#include "fat.hpp"
#include "little.hpp"
#include "paths.hpp"
#include "shelf.hpp"
#include "stranger.hpp"

Light files::light;

namespace {

using namespace files;

constexpr int disk_limit = 24, program_disks = 12;  // у каждого диска свой поток, а потоков у службы 32. Одной программе — не больше трёх дисков

Store* stores;                          // по порядку подключения; первое — /sys
Store* boxes;                           // архивы как папки (box.hpp); в списке дисков его нет, и пока нет модуля, нет и его
Store* leaving;                         // отключённые: их потоки доделывают последнее
env::Mutex roads;                       // список дисков и раздача: раздают и главный поток, и потоки дисков
char input[2 * path_limit + 2];
char place[OS_PLACE_SIZE + 1];          // место приложения; под roads

template <class T, class... Arguments> T* make(Arguments... arguments) {
  void* const memory = calloc(1, sizeof(T));
  return memory ? new (memory) T(arguments...) : nullptr;
}

void add_store(Store* store) {
  Store** last = &stores;
  while (*last) last = &(*last)->next;
  *last = store;
}
void remove_store(Store* store) {
  if (store == boxes) boxes = nullptr;
  for (Store** link = &stores; *link; link = &(*link)->next) if (*link == store) { *link = store->next; break; }
  store->next = leaving;
  leaving = store;
  store->quit();
}
void sweep() {                          // освободить тех, чьи потоки закончились
  for (Store** link = &leaving; *link; ) {
    Store* const store = *link;
    if (!store->finished()) { link = &store->next; continue; }
    *link = store->next;
    free(store);
  }
}

uint32_t free_id() {                    // номера 1–255 по кругу: номер файла, оставшийся от прежнего диска, к новому не подойдёт
  static uint32_t last;
  for (;;) {
    last = last % 255 + 1;
    bool used = boxes && boxes->id == last;
    for (const Store* list : {stores, leaving}) for (const Store* s = list; s; s = s->next) used |= s->id == last;
    if (!used) return last;
  }
}

// ---- Права ----

// Чужой программе на диске ОС открыта одна папка SYSTEM31 — общие шрифты, звуки и модули. Рядом с ней лежат журналы, список разрешений и
// записи приложений ОС: до них ей дела нет, какие бы права ей ни дали.
bool may_read(const os_request& r, const Store& store, const char* path) {
  if (&store == stores) return !stranger(r) || (!strncmp(path, "/SYSTEM31", 9) && (!path[9] || path[9] == '/'));
  return os_right(r.token, "files") == 1 || os_right(r.token, "files.write") == 1;
}
// На диск ОС пишут только те, у кого в описании право system.write. Одного звания службы мало: ftp и smb передают просьбы посторонних.
bool may_write(const os_request& r, const Store& store) {
  return os_right(r.token, &store == stores ? "system.write" : "files.write") == 1;
}

// Тот же это путь на FAT? Большие и малые буквы там равны, а точки и пробелы в конце имени не считаются.
bool same_path(const char* path, const char* want) {
  const auto skip = [&path] { while (*path == '.' || *path == ' ') ++path; };
  for (; *want; ++want, ++path) {
    if (*want == '/' || *want == '.') while (*path == ' ' || (*path == '.' && *want == '/')) ++path;
    if (tolower(static_cast<uint8_t>(*path)) != *want) return false;
  }
  skip();
  return !*path;
}

// Файлы с паролями. Настройки ОС — /sys/settings.txt и его замена settings.new — открыты одной службе settings. А в zifi.ini пароль Wi-Fi
// записан обычным текстом: так его читает прошивка ZiFi. Хозяину этот файл открыт, программам с дисков — нет, даже если читать диски им
// разрешили. И саму папку им не переименовать: под другим именем файл открылся бы.
bool secret(const os_request& r, const Store& store, const char* path, bool write) {
  if (&store == stores) return !strncmp(path, "/settings.", 10) && !(r.kind == OS_KIND_SERVICE && !strcmp(r.from, "settings"));
  if (!same_path(path, "/zifi/zifi.ini") && !same_path(path, "/zifi/zifi.new") && !(write && same_path(path, "/zifi"))) return false;
  return stranger(r);
}

// ---- То, на что отвечает главный поток ----

constexpr uint32_t shelf_volumes = 8;   // столько томов умеет показать одно хранилище (Store::volume_limit)
// Модуль приносит диск (FILES_ATTACH) или полку (FILES_SHELF). У диска имя одно, у полки их несколько, через нуль.
int attach(os_request& r, uint32_t ret[4]) {
  if (os_right(r.token, "disk.source") != 1) return OS_E_DENIED;
  if (r.passed <= 0 || !r.in_size || r.in_size >= sizeof input) return OS_E_BAD_VALUE;
  const bool shelf = r.code == FILES_SHELF;
  uint32_t names = 0;
  for (const char* name = input; name < input + r.in_size; name += strlen(name) + 1, ++names) {
    if (strlen(name) >= sizeof files_volume::name || !good_disk_name(name) || names == (shelf ? shelf_volumes : 1u)) return OS_E_BAD_VALUE;
    for (const Store* s = stores; s; s = s->next) if (s->part_of(name, strlen(name)) >= 0) return OS_E_EXISTS;
  }
  Taken taken;
  for (const Store* s = stores->next; s; s = s->next) taken.add(s->holder, holder_of(r));
  if (!taken.room(holder_of(r), program_disks, disk_limit)) return OS_E_FULL;
  const int port = static_cast<int>(r.passed);
  Store* store = nullptr;
  if (shelf) store = make<Shelf>(input, names, free_id(), r.client, holder_of(r), port);
  else store = make<FatDisk>(input, free_id(), r.client, holder_of(r), port, (r.arg[0] & FILES_LATER) != 0);
  if (!store) return OS_E_NO_MEMORY;
  if (!store->start()) { free(store); return OS_E_NO_MEMORY; }
  r.passed = 0;                         // порт теперь у хранилища
  add_store(store);
  ret[0] = store->id;
  return OS_OK;
}

// Модуль умеет показывать, что внутри файлов (FILES_INSIDE).
int attach_inside(os_request& r, uint32_t ret[4]) {
  if (os_right(r.token, "disk.source") != 1) return OS_E_DENIED;
  if (r.passed <= 0 || r.in_size) return OS_E_BAD_VALUE;
  if (boxes) return OS_E_EXISTS;
  Box* const store = make<Box>(free_id(), r.client, holder_of(r), static_cast<int>(r.passed));
  if (!store) return OS_E_NO_MEMORY;
  if (!store->start()) { free(store); return OS_E_NO_MEMORY; }
  r.passed = 0;                         // порт теперь у хранилища
  boxes = store;
  ret[0] = store->id;
  return OS_OK;
}

int detach(const os_request& r) {
  if (boxes && boxes->id == r.arg[0] && boxes->owner == r.client) { remove_store(boxes); return OS_OK; }
  for (Store* s = stores->next; s; s = s->next) if (s->id == r.arg[0] && s->owner == r.client) { remove_store(s); return OS_OK; }
  return OS_E_BAD_VALUE;
}

int volume(const os_request& r) {
  uint32_t index = r.arg[0];
  files_volume views[8];
  for (Store* s = stores; s; s = s->next) {
    const uint32_t count = s->views(views, 8);
    if (index < count) {
      if (r.out_size < sizeof(files_volume)) return OS_E_TOO_BIG;
      const int stored = os_store(r.token, 0, &views[index], sizeof(files_volume));
      return stored < 0 ? stored : static_cast<int>(OS_OK);
    }
    index -= count;
  }
  return OS_E_NOT_FOUND;
}

int list_volumes(const os_request& r, uint32_t ret[4]) {  // папка «/»: тома, которые можно открыть
  static uint8_t room[4096];
  Listing listing(room, r.out_size < sizeof room ? r.out_size : sizeof room);
  files_volume views[8];
  uint32_t index = 0;
  bool full = false;
  for (Store* s = stores; s && !full; s = s->next) {
    const uint32_t count = s->views(views, 8);
    for (uint32_t i = 0; i < count && !full; ++i) {
      if (views[i].state != FILES_VOLUME_READY || index++ < r.arg[0]) continue;
      full = !listing.add(views[i].name, FILES_IS_FOLDER, 0, 0);
    }
  }
  if (full && !listing.used()) return OS_E_TOO_BIG;
  if (full) ret[0] = index - 1;
  const int stored = listing.used() ? os_store(r.token, 0, listing.data(), listing.used()) : static_cast<int>(OS_OK);
  return stored < 0 ? stored : static_cast<int>(OS_OK);
}

// ---- Раздача работ ----

Job* make_job(const os_request& request, uint32_t part) {
  Job* const job = static_cast<Job*>(calloc(1, sizeof(Job)));
  if (job) { job->request = request; job->part = part; }
  return job;
}
bool writes(const os_request& r);
int give(Store& store, Job* job) {
  // Сюда попадают и повторные запросы после перехода по ссылке. Регистрируем
  // работу до очереди, чтобы TAKE не проскочил между приёмом запроса и его началом.
  const bool inside = &store == boxes && job->request.code == FILES_OPEN;
  if (store.physical || inside) {
    // У архива учитываем открытие вложенного файла от имени программы, а не
    // служебное чтение сжатых данных, которые formats ещё держит в кэше.
    const char* disk = store.name();
    char source[sizeof(files_guard::volume)];
    if (inside) {
      const Inside path = split(job->path);
      if (path.volume_length >= sizeof source) { free(job); return OS_E_BAD_VALUE; }
      memcpy(source, path.volume, path.volume_length);
      source[path.volume_length] = 0;
      disk = source;
    }
    const int status = begin_activity(*job, disk, writes(job->request));
    if (status != OS_OK) { free(job); return status; }
  }
  if (store.post(job)) return later;
  end_activity(job->activity);
  free(job);
  return OS_E_FULL;
}

Store* store_of(const Inside& inside, uint32_t& part) {
  for (Store* s = stores; s; s = s->next) {
    const int found = s->part_of(inside.volume, inside.volume_length);
    if (found >= 0) { part = static_cast<uint32_t>(found); return s; }
  }
  return nullptr;
}

// Только имя тома. Ни ярлыки, ни /app и /data не могут дать доступ ко всему диску.
int audit_volume(const os_request& r) {
  if (os_right(r.token, "files") != 1) return OS_E_DENIED;
  const bool format = r.code == FILES_FORMAT_PREPARE || r.code == FILES_FORMAT_START;
  if (format && (os_right(r.token, "disk.format") != 1 || os_right(r.token, "files.write") != 1)) return OS_E_DENIED;
  if (r.in_size < 2 || r.in_size >= sizeof input || input[0] != '/' || strlen(input) != r.in_size || strchr(input + 1, '/')) return OS_E_BAD_VALUE;
  if (r.code == FILES_BUSY) {
    if (r.arg[0] != 0 && r.arg[0] != FILES_BUSY_INCLUDE_OPEN) return OS_E_BAD_VALUE;
    if (r.out_size < sizeof(files_busy)) return OS_E_TOO_BIG;
  }
  if (r.code == FILES_AUDIT_START) {
    const uint32_t allowed = r.arg[0] & FILES_AUDIT_SURFACE ? FILES_AUDIT_SURFACE | FILES_AUDIT_SAMPLE : FILES_AUDIT_FULL | FILES_AUDIT_REPAIR;
    if (r.arg[0] & ~allowed) return OS_E_BAD_VALUE;
    if ((r.arg[0] & FILES_AUDIT_REPAIR) && os_right(r.token, "files.write") != 1) return OS_E_DENIED;
  }
  uint32_t part = 0;
  Store* const s = store_of(split(input), part);
  if (!s) return OS_E_NOT_FOUND;
  // Загрузочный диск Evo остаётся загрузочным независимо от номера раздела и разъёма.
  if (format && (s == stores || !strcmp(s->name(), "evo"))) return OS_E_DENIED;
  Job* const job = make_job(r, part);
  if (job && r.code == FILES_FORMAT_PREPARE) {
    static uint32_t ticket;  // раздаёт только главный поток, нумерация общая для всех дисков
    if (!++ticket) ++ticket;
    job->ticket = ticket;
  }
  return job ? give(*s, job) : static_cast<int>(OS_E_NO_MEMORY);
}

int with_file(const os_request& r) {
  const uint32_t id = r.arg[0] >> 24;
  Store* s = boxes && boxes->id == id ? boxes : stores;
  while (s && s->id != id) s = s->next;
  if (s) {
    Job* const job = make_job(r, 0);
    return job ? give(*s, job) : static_cast<int>(OS_E_NO_MEMORY);
  }
  return r.arg[0] >> 24 ? OS_E_NO_MEDIA : OS_E_BAD_HANDLE;  // диск отключили, а файл на нём остался открытым
}

// Куда ведёт путь сейчас.
struct Place {
  Store* store = nullptr;
  uint32_t part = 0;
  const char* path = nullptr;           // внутри тома
  bool top = false;                     // сам том или своя папка приложения, а не то, что внутри
  size_t own = 0;                       // внутри /data: сколько букв path занимает сама эта папка
};

}  // namespace

// Один из путей вызова. Все три текста — простого вида.
struct Name {
  char* seen;                           // как его видит клиент; прошли ссылку — куда она привела
  char* root;                           // настоящая папка, которая для клиента — /app или /data; у обычного пути её нет
  char* real;                           // seen, где вместо /app или /data — root; у обычного пути — сам seen. Его и ищут на дисках
};
struct files::Route {
  os_request request;
  Name names[2];                        // второй — у переименования
  char* text;                           // что записать в новую ссылку
  uint8_t hops;                         // сколько ссылок уже прошли
  uint8_t stage;                        // переименование между разными дисками: у какого из путей сейчас ищем ссылки
  bool walking;
  bool original;                        // копии приложения не верить
  Wall box;                             // путь ведёт внутрь архива: где в names[0].real кончается сам архив
  uint32_t input_size;
  char input[];                         // что прислал клиент: пока ссылок нет, seen смотрят сюда, и лишней памяти вызову не нужно
};

namespace {

constexpr uint8_t hop_limit = 16;

size_t own_name(const char* path) {     // длина имени своей папки в начале пути: /app или /data; 0 — путь обычный
  const size_t size = 1 + strcspn(path + 1, "/");
  return (size == 4 && !memcmp(path, "/app", 4)) || (size == 5 && !memcmp(path, "/data", 5)) ? size : 0;
}
char* join(const char* a, size_t a_size, const char* b, const char* c = "") {
  const size_t b_size = strlen(b);
  char* const out = static_cast<char*>(malloc(a_size + b_size + strlen(c) + 1));
  if (!out) return nullptr;
  memcpy(out, a, a_size);
  memcpy(out + a_size, b, b_size);
  strcpy(out + a_size + b_size, c);
  return out;
}
void drop(const Route& route, char*& text) {
  if (text && !(text >= route.input && text < route.input + route.input_size)) free(text);
  text = nullptr;
}
void drop_real(const Route& route, Name& name) {
  if (name.real == name.seen) name.real = nullptr;
  else drop(route, name.real);
}

// Настоящая папка вместо /app или /data. Место приложения — три пути через нуль: само приложение, его копия (или пусто) и данные.
int root_of(const Route& route, const char* path, char*& root) {
  const int size = os_place(route.request.token, place, sizeof place - 1);
  if (size < 0) return size;
  if (!size || size >= static_cast<int>(sizeof place)) return OS_E_NOT_FOUND;  // модуль самой ОС: своих папок у него нет
  place[size] = 0;
  char* parts[3] = {place, nullptr, nullptr};
  for (int i = 1; i < 3; ++i) {
    char* const end = strchr(parts[i - 1], 0);
    if (end >= place + size) return OS_E_NOT_FOUND;
    parts[i] = end + 1;
  }
  uint32_t part;
  char* folder = path[1] == 'd' ? parts[2] : !route.original && *parts[1] && store_of(split(parts[1]), part) ? parts[1] : parts[0];
  if (!simplify(folder, strlen(folder)) || !split(folder).path[1]) return OS_E_DENIED;  // целый том своей папкой не бывает
  root = strdup(folder);
  return root ? OS_OK : OS_E_NO_MEMORY;
}

// Где лежит то, о чём говорит путь, и можно ли туда этому клиенту.
int locate(const Route& route, Name& name, bool write, Place& to) {
  const os_request& r = route.request;
  const size_t own = own_name(name.seen);
  if (own && !name.root) {
    if (name.seen[1] == 'a' && write) return OS_E_READ_ONLY;
    const int status = root_of(route, name.seen, name.root);
    if (status != OS_OK) return status;
  }
  drop_real(route, name);
  name.real = own ? join(name.root, strlen(name.root), name.seen + own) : name.seen;
  if (!name.real) return OS_E_NO_MEMORY;
  if (strlen(name.real) >= path_limit) return OS_E_BAD_VALUE;
  const Inside inside = split(name.real);
  to.store = store_of(inside, to.part);
  if (!to.store) return OS_E_NOT_FOUND;
  // Своя папка прав не требует. На диске самой ОС она бывает только у приложений ОС: у остальных она рядом с ними, на их диске.
  if (!own && !(write ? may_write(r, *to.store) : may_read(r, *to.store, inside.path))) return OS_E_DENIED;
  if ((write || r.code == FILES_OPEN) && secret(r, *to.store, inside.path, write)) return OS_E_DENIED;
  if (route.box.length) {               // права — как у самого архива, а отвечать будет не диск
    if (!boxes) return route.box.was;
    to.store = boxes;
    to.part = 0;
    to.path = name.real;
    return OS_OK;
  }
  to.path = inside.path;
  to.top = own ? !name.seen[own] : !inside.path[1];
  if (own && name.seen[1] == 'd') to.own = strlen(name.root) - static_cast<size_t>(inside.path - name.real);
  return OS_OK;
}

bool writes(const os_request& r) {
  return r.code == FILES_REMOVE || r.code == FILES_RENAME || r.code == FILES_FOLDER || r.code == FILES_SET || r.code == FILES_LINK ||
         (r.code == FILES_OPEN && r.arg[0] & ~static_cast<uint32_t>(FILES_FOR_READ | FILES_ITSELF | FILES_OUTSIDE));
}

Job* path_job(Route* route, const Place& at) {
  Job* const job = make_job(route->request, at.part);
  if (!job) return nullptr;
  job->path = at.path;
  job->own = at.own;
  job->route = route;
  job->box = route->box;
  return job;
}

int dispatch_rename(Route* route, const Place& from) {
  if (route->names[1].seen[1] == 0) return OS_E_BAD_VALUE;
  Place to;
  const int found = locate(*route, route->names[1], true, to);
  if (found != OS_OK) return found == OS_E_NOT_FOUND ? static_cast<int>(OS_E_BAD_VALUE) : found;
  if (to.top) return OS_E_BAD_VALUE;
  const bool together = to.store == from.store && to.part == from.part;
  if (!together) {                      // диски разные, но, может быть, только на вид: в пути бывают ссылки
    if (route->walking && ++route->stage == 2) return OS_E_BAD_VALUE;
    route->walking = true;
    const Place& now = route->stage ? to : from;
    Job* const job = path_job(route, now);
    if (!job) return OS_E_NO_MEMORY;
    job->walk = true;
    return give(*now.store, job);
  }
  route->walking = false;
  const size_t length = strlen(from.path);
  if (!strncmp(to.path, from.path, length) && to.path[length] == '/') return OS_E_BAD_VALUE;  // папку — в неё саму
  Job* const job = path_job(route, from);
  if (!job) return OS_E_NO_MEMORY;
  job->second = to.path;
  job->own = to.own;
  return give(*from.store, job);
}

int dispatch_now(Route* route) {
  const os_request& r = route->request;
  const bool write = writes(r);
  Place at;
  const int found = locate(*route, route->names[0], write, at);
  if (found != OS_OK) return found;
  if ((r.code == FILES_CHECK || r.code == FILES_FLUSH) && at.path[1]) return OS_E_BAD_VALUE;  // этим двоим нужен сам том
  if (at.top && (r.code == FILES_FOLDER || r.code == FILES_LINK)) return OS_E_EXISTS;
  if (at.top && (r.code == FILES_OPEN || write)) return OS_E_BAD_VALUE;
  if (r.code == FILES_RENAME) return dispatch_rename(route, at);
  Job* const job = path_job(route, at);
  if (!job) return OS_E_NO_MEMORY;
  job->second = route->text;
  job->copy = !route->original && own_name(route->names[0].seen) == 4 && !write;
  return give(*at.store, job);
}

}  // namespace

int files::dispatch(Route* route) {
  env::Guard guard(roads);
  return dispatch_now(route);
}

namespace {
bool same_letters(const char* a, const char* b) {   // большие и малые латинские буквы равны, как на FAT
  while (*a && tolower(static_cast<uint8_t>(*a)) == tolower(static_cast<uint8_t>(*b))) ++a, ++b;
  return !*a && !*b;
}
// Два последних имени пути: у папки записей это «data/Hello».
const char* two_names(const char* path) {
  const char* const last = strrchr(path, '/');
  const char* at = last;
  while (at > path && *--at != '/') {}
  return at;
}
}  // namespace

// Ссылка нашлась в настоящем пути. Где она — внутри того, что назвал клиент, или в самой своей папке приложения? Во втором случае папку
// перенёс хозяин диска, а на прежнем месте оставил ссылку: приложению это знать незачем, и права здесь ни при чём.
// Но ссылку на карте мог сделать кто угодно, даже автор самого приложения, а своя папка прав не спрашивает. Поэтому такая ссылка ведёт
// только туда, где папку зовут по-прежнему, «…/data/Hello», и на диск самой ОС не ведёт никогда: иначе ею открылся бы целый диск.
int files::follow(Route* route, int which, const char* end, const char* target) {
  Name& name = route->names[route->walking ? route->stage : which];
  if (++route->hops > hop_limit) return OS_E_NOT_FOUND;
  const size_t root = name.root ? strlen(name.root) : 0, at = static_cast<size_t>(end - name.real);
  char*& text = at <= root ? name.root : name.seen;
  const size_t stop = at <= root ? at : at - root + (root ? own_name(name.seen) : 0);
  size_t folder = stop;                 // папка, где лежит ссылка, вместе с чертой
  while (text[folder - 1] != '/') --folder;
  char* const next = join(text, target[0] == '/' ? 0 : folder, target, text + stop);
  if (!next) return OS_E_NO_MEMORY;
  if (!simplify(next, strlen(next)) || !next[1] || strlen(next) >= path_limit) { free(next); return OS_E_NOT_FOUND; }
  const bool seen_changed = &text == &name.seen;
  uint32_t part;
  if (!seen_changed && (!same_letters(two_names(next), two_names(name.root)) ||
                        (store_of(split(next), part) == stores && store_of(split(name.root), part) != stores))) { free(next); return OS_E_DENIED; }
  drop_real(*route, name);
  drop(*route, text);
  text = next;
  if (seen_changed) drop(*route, name.root);
  return OS_OK;
}
void files::go_inside(Route* route, const Job& job, int was) {
  route->box = job.wall;
  route->box.length += static_cast<uint32_t>(job.path - route->names[0].real);  // у диска путь без тома
  route->box.was = was;
}
void files::leave_copy(Route* route) {
  route->original = true;
  route->box = {};
  drop(*route, route->names[0].root);
}
const char* files::seen(const Route* route) { return route->names[0].seen; }
void files::forget(Route* route) {
  for (Name& name : route->names) {
    drop_real(*route, name);
    drop(*route, name.root);
    drop(*route, name.seen);
  }
  free(route);
}

namespace {

int with_path(const os_request& r, uint32_t ret[4]) {
  if (!r.in_size || r.in_size >= sizeof input) return OS_E_BAD_VALUE;
  // У переименования и ссылки в вызове два текста через нуль; в остальных случаях нуль — ошибка.
  const size_t first = strlen(input);
  const bool two = r.code == FILES_RENAME || r.code == FILES_LINK;
  char* const second = two && first + 1 < r.in_size ? input + first + 1 : nullptr;
  if (first >= path_limit || two != (second != nullptr)) return OS_E_BAD_VALUE;
  const size_t second_size = second ? r.in_size - first - 1 : 0;
  if (r.code == FILES_RENAME && (second_size >= path_limit || !simplify(second, second_size))) return OS_E_BAD_VALUE;
  if (r.code == FILES_LINK && (second_size > link_text || strlen(second) != second_size || !good_target(second))) return OS_E_BAD_VALUE;
  if (!simplify(input, second ? first : r.in_size)) return OS_E_BAD_VALUE;
  if (!input[1]) {
    if (r.code == FILES_LIST) return list_volumes(r, ret);
    if (r.code == FILES_REAL && !(r.arg[0] & FILES_ITSELF)) return os_store(r.token, 0, "/", 1) < 1 ? OS_E_TOO_BIG : OS_OK;
    if (r.code != FILES_STAT) return OS_E_BAD_VALUE;
    ret[0] = FILES_IS_FOLDER;
    return OS_OK;
  }
  const uint32_t how = r.arg[0];
  if (r.code == FILES_OPEN) {
    if (!(how & (FILES_FOR_READ | FILES_FOR_WRITE)) || how >= 2 * FILES_OUTSIDE) return OS_E_BAD_VALUE;
    if (writes(r) && !(how & FILES_FOR_WRITE)) return OS_E_BAD_VALUE;
  }
  const uint32_t what = how & ~static_cast<uint32_t>(FILES_ITSELF);
  if (r.code == FILES_SET && (!what || what & ~(FILES_SET_TIME | FILES_SET_MARKS) || r.arg[2] & ~(FILES_READ_ONLY | FILES_HIDDEN | FILES_SYSTEM))) return OS_E_BAD_VALUE;
  const size_t size = strlen(input) + 1, other = second ? strlen(second) + 1 : 0;
  Route* const route = static_cast<Route*>(calloc(1, sizeof(Route) + size + other));
  if (!route) return OS_E_NO_MEMORY;
  route->request = r;
  route->input_size = static_cast<uint32_t>(size + other);
  route->names[0].seen = static_cast<char*>(memcpy(route->input, input, size));
  if (second) (r.code == FILES_LINK ? route->text : route->names[1].seen) = static_cast<char*>(memcpy(route->input + size, second, other));
  const int status = dispatch_now(route);
  if (status != later) forget(route);
  return status;
}

int serve(os_request& r, uint32_t ret[4]) {
  switch (r.code) {
    case FILES_GUARD: return guard_call(r);
    case FILES_FORMAT_PREPARE: case FILES_FORMAT_START: case FILES_SMART: case FILES_BUSY:
    case FILES_AUDIT_START: case FILES_AUDIT_POLL: case FILES_AUDIT_CANCEL: return audit_volume(r);
    case FILES_OPEN: case FILES_STAT: case FILES_LIST: case FILES_REMOVE: case FILES_RENAME: case FILES_FOLDER: case FILES_SET:
    case FILES_CHECK: case FILES_SPACE: case FILES_FLUSH: case FILES_LINK: case FILES_REAL: return with_path(r, ret);
    case FILES_CLOSE: case FILES_READ: case FILES_WRITE: case FILES_RESIZE: case FILES_SYNC: return with_file(r);
    case FILES_WHERE: return os_right(r.token, "disk") == 1 ? with_file(r) : static_cast<int>(OS_E_DENIED);
    case FILES_VOLUME: return volume(r);
    case FILES_ATTACH: case FILES_SHELF: return attach(r, ret);
    case FILES_INSIDE: return attach_inside(r, ret);
    case FILES_DETACH: return detach(r);
  }
  return OS_E_NO_OPERATION;
}

void client_left(uint32_t client) {
  guard_leave(client);
  if (boxes && boxes->owner == client) remove_store(boxes);
  else if (boxes) boxes->post_leave(client);
  for (Store* s = stores; s; ) {
    Store* const next = s->next;
    if (s != stores && s->owner == client) remove_store(s);  // ушёл дисковый модуль — его дисков больше нет
    else s->post_leave(client);
    s = next;
  }
}

}  // namespace

int main() {
  files::light.begin();
  const int system = os_open("block.system");
  if (system < 0) return 1;
  Little* const sys = make<Little>("sys", free_id(), system);
  if (!sys || !sys->start()) return 1;
  add_store(sys);
  const int port = os_serve("files");
  if (port < 0) return 2;
  for (;;) {
    { env::Guard guard(roads); sweep(); }
    os_request r;
    if (os_receive(port, &r, input, sizeof input - 1, OS_FOREVER) < 0) continue;
    if (r.code == OS_CODE_DISCONNECT) { env::Guard guard(roads); client_left(r.client); continue; }
    if (!r.token) continue;
    input[r.in_size < sizeof input ? r.in_size : sizeof input - 1] = 0;
    uint32_t ret[4] = {};
    roads.lock();
    const int status = serve(r, ret);
    roads.unlock();
    if (r.passed > 0) os_close(r.passed);
    if (status != later && os_reply(r.token, status, ret, nullptr, 0) != OS_OK &&
        r.code == FILES_GUARD && r.arg[0] == FILES_GUARD_TAKE && status == OS_OK) guard_leave(r.client);
  }
}
