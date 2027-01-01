// Служба settings: настройки ОС. Правила доступа — в abi/settings.h.
//
// Хранятся в /sys/settings.txt, по одной в строке: ключ=значение; у тайных перед ключом «!». При каждом
// изменении файл пишется заново под другим именем и переименованием встаёт на место прежнего:
// выключение посреди записи оставит либо старые настройки, либо новые, но не половину.
#include <cstdlib>
#include "files.h"
#include "os.h"
#include "settings.h"

namespace {

struct Setting { Setting* next; char* key; char* value; uint32_t flags; };
struct Watcher { Watcher* next; int port; uint32_t client; char prefix[SETTINGS_KEY_SIZE]; };
Setting* settings;   // по алфавиту ключей
Watcher* watchers;
int files = -1;
constexpr char path[] = "/sys/settings.txt", new_path[] = "/sys/settings.new";
constexpr char rename_paths[] = "/sys/settings.new\0/sys/settings.txt";

// ---- Файл ----

int ask(uint32_t code, uint32_t a, uint32_t b, const void* in, uint32_t in_size, void* out, uint32_t out_size, os_call& call) {
  call = {};
  call.code = code;
  call.arg[0] = a; call.arg[1] = b;
  call.in = in; call.in_size = in_size;
  call.out = out; call.out_size = out_size;
  call.timeout_ms = OS_FOREVER;
  return os_do_call(files, &call);
}

Setting** place(const char* key) {  // где стоит ключ или где ему стоять
  Setting** link = &settings;
  while (*link && strcmp((*link)->key, key) < 0) link = &(*link)->next;
  return link;
}

Setting* make(const char* key, const char* value, uint32_t flags) {
  const uint32_t key_size = strlen(key) + 1, value_size = strlen(value) + 1;
  char* const memory = static_cast<char*>(malloc(sizeof(Setting) + key_size + value_size));
  if (!memory) return nullptr;
  Setting* const setting = reinterpret_cast<Setting*>(memory);
  setting->key = static_cast<char*>(memcpy(memory + sizeof(Setting), key, key_size));
  setting->value = static_cast<char*>(memcpy(memory + sizeof(Setting) + key_size, value, value_size));
  setting->flags = flags;
  return setting;
}

// Перевод строки внутри значения пишется как \n, сама черта — как \\.
void unpack(char* text) {
  char* to = text;
  for (const char* from = text; *from; ++from) {
    if (*from == '\\' && from[1]) { ++from; *to++ = *from == 'n' ? '\n' : *from; }
    else *to++ = *from;
  }
  *to = 0;
}

int load() {
  os_call call;
  int status = ask(FILES_OPEN, FILES_FOR_READ, 0, path, sizeof path - 1, nullptr, 0, call);
  if (status == OS_E_NOT_FOUND) return OS_OK;  // настроек ещё не было
  if (status < 0) return status;
  const uint32_t file = call.ret[0], size = call.ret[1];
  char* const text = static_cast<char*>(malloc(size + 1));
  status = text ? ask(FILES_READ, file, 0, nullptr, 0, text, size, call) : static_cast<int>(OS_E_NO_MEMORY);
  const uint32_t got = call.out_done;
  ask(FILES_CLOSE, file, 0, nullptr, 0, nullptr, 0, call);
  if (status == OS_OK) {
    text[got] = 0;
    char* rest = text;
    while (char* line = strsep(&rest, "\n")) {
      const uint32_t secret = *line == '!' ? 1 : 0;
      char* value = line + secret;
      const char* const key = strsep(&value, "=");
      if (!value || !*key) continue;
      unpack(value);
      Setting* const setting = make(key, value, secret ? SETTINGS_SECRET : 0);
      if (!setting) { status = OS_E_NO_MEMORY; break; }
      Setting** const link = place(key);
      setting->next = *link;
      *link = setting;
    }
  }
  free(text);
  return status;
}

int save() {
  size_t size = 0;
  for (const Setting* s = settings; s; s = s->next) size += strlen(s->key) + 2 * strlen(s->value) + 3;
  char* const text = static_cast<char*>(malloc(size + 1));
  if (!text) return OS_E_NO_MEMORY;
  char* to = text;
  for (const Setting* s = settings; s; s = s->next) {
    if (s->flags & SETTINGS_SECRET) *to++ = '!';
    to = stpcpy(to, s->key);
    *to++ = '=';
    for (const char* from = s->value; *from; ++from) {
      if (*from == '\n' || *from == '\\') *to++ = '\\';
      *to++ = *from == '\n' ? 'n' : *from;
    }
    *to++ = '\n';
  }
  int status;
  for (int attempt = 0; attempt < 3; ++attempt) {  // служба files перезапустилась посреди записи — повторить
    os_call call;
    status = ask(FILES_OPEN, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY, 0, new_path, sizeof new_path - 1, nullptr, 0, call);
    if (status == OS_OK) {
      const uint32_t file = call.ret[0];
      status = ask(FILES_WRITE, file, 0, text, to - text, nullptr, 0, call);
      const int closed = ask(FILES_CLOSE, file, 0, nullptr, 0, nullptr, 0, call);  // закрытие и кладёт файл на диск
      if (status == OS_OK) status = closed;
      // Прежний файл в этот миг может кто-то читать — хотя бы просмотр диска ОС по сети. Чтение недолгое, пережидаем.
      if (status == OS_OK) status = ask(FILES_RENAME, 0, 0, rename_paths, sizeof rename_paths - 1, nullptr, 0, call);
      for (int wait = 0; status == OS_E_BUSY && wait < 40; ++wait) {
        os_sleep_ms(50);
        status = ask(FILES_RENAME, 0, 0, rename_paths, sizeof rename_paths - 1, nullptr, 0, call);
      }
    }
    if (status != OS_E_RESTARTED) break;
  }
  free(text);
  return status;
}

// ---- Правила ----

bool good_key(const char* key) {
  const size_t length = strlen(key);
  if (!length || length >= SETTINGS_KEY_SIZE || *key == '.' || !strchr(key, '.')) return false;
  for (; *key; ++key) if (!((*key >= 'a' && *key <= 'z') || (*key >= '0' && *key <= '9') || strchr("._-", *key))) return false;
  return true;
}
bool owns(const os_request& request, const char* key) {
  const size_t length = strlen(request.from);
  return !strncmp(key, request.from, length) && key[length] == '.';
}
bool may_write(const os_request& request, const char* key) { return owns(request, key) || os_right(request.token, "settings.write") == 1; }

void tell(const char* key) {
  for (Watcher** link = &watchers; *link; ) {
    Watcher* const w = *link;
    // Порт закрыт — подписчик завёл себе другой: эта подписка больше никому не нужна.
    if (strncmp(key, w->prefix, strlen(w->prefix)) || os_post(w->port, SETTINGS_CHANGED, nullptr) != OS_E_STOPPED) { link = &w->next; continue; }
    *link = w->next;
    os_close(w->port);
    free(w);
  }
}

// ---- Операции ----

int set(const os_request& request, const char* key, uint32_t in_size) {
  const uint32_t key_size = strlen(key) + 1;
  if (!good_key(key) || key_size > in_size || request.arg[0] & ~static_cast<uint32_t>(SETTINGS_SECRET)) return OS_E_BAD_VALUE;
  if (!may_write(request, key)) return OS_E_DENIED;
  const char* const value = key + key_size;
  if (strlen(value) >= SETTINGS_VALUE_SIZE) return OS_E_TOO_BIG;
  Setting** const link = place(key);
  Setting* const old = *link && !strcmp((*link)->key, key) ? *link : nullptr;
  if (old && !strcmp(old->value, value) && old->flags == request.arg[0]) return OS_OK;  // то же самое: flash не трогаем
  Setting* const fresh = make(key, value, request.arg[0]);
  if (!fresh) return OS_E_NO_MEMORY;
  fresh->next = old ? old->next : *link;
  *link = fresh;
  const int status = save();
  if (status < 0) { *link = old ? old : fresh->next; free(fresh); return status; }  // не записалось — и в памяти прежнее
  free(old);
  tell(key);
  return OS_OK;
}

int remove(const os_request& request, const char* key) {
  if (!may_write(request, key)) return OS_E_DENIED;
  Setting** const link = place(key);
  Setting* const old = *link;
  if (!old || strcmp(old->key, key)) return OS_E_NOT_FOUND;
  *link = old->next;
  const int status = save();
  if (status < 0) { *link = old; return status; }
  free(old);
  tell(key);
  return OS_OK;
}

int get(const os_request& request, const char* key, uint32_t ret[4]) {
  const Setting* const s = *place(key);
  if (!s || strcmp(s->key, key)) return OS_E_NOT_FOUND;
  ret[0] = s->flags;
  if (s->flags & SETTINGS_SECRET && !owns(request, key)) return OS_E_DENIED;
  const uint32_t size = strlen(s->value);
  if (size > request.out_size) return OS_E_TOO_BIG;
  return size ? os_store(request.token, 0, s->value, size) : OS_OK;
}

int list(const os_request& request, const char* prefix, uint32_t ret[4]) {
  uint32_t index = request.arg[0];
  const size_t length = strlen(prefix);
  for (const Setting* s = settings; s; s = s->next) {
    if (strncmp(s->key, prefix, length) || index--) continue;
    ret[0] = s->flags;
    const uint32_t key_size = strlen(s->key) + 1;
    const uint32_t value_size = s->flags & SETTINGS_SECRET && !owns(request, s->key) ? 0 : strlen(s->value);
    if (key_size + value_size > request.out_size) return OS_E_TOO_BIG;
    const int stored = os_store(request.token, 0, s->key, key_size);
    return stored < 0 || !value_size ? stored : os_store(request.token, key_size, s->value, value_size);
  }
  return OS_E_NOT_FOUND;
}

int watch(const os_request& request, const char* prefix) {
  if (request.passed <= 0) return OS_E_BAD_VALUE;
  Watcher* const w = static_cast<Watcher*>(malloc(sizeof(Watcher)));
  if (!w || strlen(prefix) >= sizeof w->prefix) {
    const int status = w ? OS_E_BAD_VALUE : OS_E_NO_MEMORY;
    free(w);
    os_close(request.passed);
    return status;
  }
  strcpy(w->prefix, prefix);
  w->port = request.passed;
  w->client = request.client;
  w->next = watchers;
  watchers = w;
  return OS_OK;
}

void forget(uint32_t client) {
  for (Watcher** link = &watchers; *link; ) {
    Watcher* const w = *link;
    if (w->client != client) { link = &w->next; continue; }
    *link = w->next;
    os_close(w->port);
    free(w);
  }
}

}  // namespace

int main() {
  files = os_open("files");
  if (files < 0) return 1;
  const int loaded = load();
  if (loaded < 0) { os_print(OS_LOG_ERROR, "settings not read, error %d", loaded); return 2; }
  const int port = os_serve("settings");
  if (port < 0) return 3;
  static char input[SETTINGS_KEY_SIZE + SETTINGS_VALUE_SIZE + 1];
  for (;;) {
    os_request request;
    if (os_receive(port, &request, input, sizeof input - 1, OS_FOREVER) < 0) continue;
    if (request.code == OS_CODE_DISCONNECT) { forget(request.client); continue; }
    uint32_t ret[4] = {};
    int status = OS_E_NO_OPERATION;
    if (request.in_size >= sizeof input) {
      status = OS_E_TOO_BIG;
    } else {
      input[request.in_size] = 0;
      switch (request.code) {
        case SETTINGS_GET: status = get(request, input, ret); break;
        case SETTINGS_SET: status = set(request, input, request.in_size); break;
        case SETTINGS_REMOVE: status = remove(request, input); break;
        case SETTINGS_LIST: status = list(request, input, ret); break;
        case SETTINGS_WATCH: status = watch(request, input); break;
      }
    }
    if (request.code != SETTINGS_WATCH && request.passed > 0) os_close(request.passed);
    os_reply(request.token, status < 0 ? status : OS_OK, ret, nullptr, 0);
  }
}
