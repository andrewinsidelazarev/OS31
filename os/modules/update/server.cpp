// Скачивание по HTTPS. Соединение и проверку сертификата делает служба tls, здесь — только HTTP/1.1 (RFC 9112).
#include "server.hpp"
#include "release.h"
#include <cstdio>
#include <cstdlib>
#include "install.hpp"
#include "net.h"
#include "tls.h"

namespace {

// Обычный сервер выпусков: отсюда ОС берёт обновления, пока пользователь не назвал свой (настройка update.source).
// Это Git-сервер автора. На нём стоит Gitea, а репозиторий OS31 там — зеркало репозитория с GitHub: сервер сам
// забирает из него новые коммиты. Файл ветки main Gitea отдаёт по пути
// /<репозиторий>/raw/branch/main/<путь в репозитории>; описание выпуска и сам выпуск лежат в папке Release.
// По выпуск 0.3.0 включительно ОС спрашивала сам GitHub (raw.githubusercontent.com/…/OS31/main/Release/latest.txt).
// С 0.3.1 — тот же сервер, с которого обновляется плата VDAC4: всё обновление идёт из одного места.
constexpr char default_source[] = "https://git.andrew-lazarev.com/andrewinsidelazarev/OS31/raw/branch/main/Release/latest.txt";
constexpr uint32_t connect_ms = 45000, silence_ms = 20000;
constexpr int redirect_limit = 5, retry_limit = 5;

// «https://сервер:порт/путь». Другого не берём: выпуск, который пришёл без защиты, мог подменить кто угодно.
bool parse(const char* url, Address& to) {
  if (strncmp(url, "https://", 8)) return false;
  url += 8;
  const size_t length = strcspn(url, "/"), name = strcspn(url, ":/");
  if (!name || name >= sizeof to.host) return false;
  memcpy(to.host, url, name);
  to.host[name] = 0;
  to.port = name < length ? strtoul(url + name + 1, nullptr, 10) : 443;
  return to.port && to.port < 65536 && snprintf(to.path, sizeof to.path, "%s", url[length] ? url + length : "/") < static_cast<int>(sizeof to.path);
}

class Http {
 public:
  int code = 0;                                   // ответ сервера: 200, 206, 404 …
  Result failure;

  ~Http() { close(); }
  // Попросить файл, начиная с байта from. Перенаправления проходит само. Дальше — read().
  Result get(const Address& where, uint32_t from = 0) {
    Address to = where;
    for (int i = 0; i <= redirect_limit; ++i) {
      failure = request(to, from);
      if (!failure.good()) { close(); return failure; }
      if (code != 301 && code != 302 && code != 303 && code != 307 && code != 308) return {};
      if (location_[0] == '/' && location_[1] != '/') snprintf(to.path, sizeof to.path, "%s", location_);
      else if (!parse(location_, to)) break;
    }
    close();
    return failure = bad(UPDATE_E_ANSWER);
  }
  // Байты тела ответа: сколько прочитано, 0 — конец, −1 — отказ (failure).
  int read(uint8_t* to, uint32_t size) {
    if (chunked_ && !left_ && !next_chunk()) return failure.good() ? 0 : -1;
    if (known_ && !left_) return 0;
    if (known_ && size > left_) size = left_;
    int got = static_cast<int>(end_ - at_);
    if (got) {
      if (static_cast<uint32_t>(got) > size) got = static_cast<int>(size);
      memcpy(to, in_ + at_, got);
      at_ += got;
    } else {
      got = receive(to, size);
      if (!got && known_) failure = bad(TLS_E_CUT);  // обещали больше
      if (got < 0 || (!got && known_)) return -1;
    }
    if (known_) left_ -= got;
    return got;
  }
  void close() {
    if (socket_) ask(tls, NET_CLOSE, {socket_});
    socket_ = 0;
  }

 private:
  int receive(uint8_t* to, uint32_t size) {
    uint32_t ret[4];
    failure = ask_network(tls, NET_RECEIVE, {socket_, silence_ms}, nullptr, 0, to, size, ret);
    return failure.good() ? static_cast<int>(ret[0]) : -1;
  }
  bool line(char* to, size_t room) {              // строка заголовка без конца; длинная обрезается
    size_t size = 0;
    for (;;) {
      if (at_ == end_) {
        const int got = receive(in_, sizeof in_);
        if (got <= 0) { if (!got) failure = bad(TLS_E_CUT); return false; }
        at_ = 0;
        end_ = got;
      }
      const char c = static_cast<char>(in_[at_++]);
      if (c == '\n') break;
      if (c != '\r' && size + 1 < room) to[size++] = c;
    }
    to[size] = 0;
    return true;
  }
  bool next_chunk() {                             // тело кусками: длина куска — отдельной строкой, шестнадцатерично; false — конец или отказ
    char text[64];
    if (last_) return false;
    if (!first_ && !line(text, sizeof text)) return false;
    first_ = false;
    if (!line(text, sizeof text)) return false;
    char* end;
    left_ = strtoul(text, &end, 16);
    if (end == text) { failure = bad(UPDATE_E_ANSWER); return false; }
    last_ = !left_;
    return left_;
  }
  Result request(const Address& to, uint32_t from) {
    close();
    at_ = end_ = left_ = 0;
    known_ = chunked_ = last_ = false;
    first_ = true;
    code = 0;
    location_[0] = 0;
    uint32_t ret[4];
    Result r = ask_network(tls, NET_OPEN, {NET_TCP}, nullptr, 0, nullptr, 0, ret);
    if (!r.good()) return r;
    socket_ = ret[0];
    r = ask_network(tls, NET_CONNECT_TO, {socket_, connect_ms, to.port}, to.host, strlen(to.host));
    if (!r.good()) return r;
    static char text[sizeof to.path + sizeof to.host + 200];
    int size = snprintf(text, sizeof text, "GET %s HTTP/1.1\r\nHost: %s", to.path, to.host);
    if (to.port != 443) size += snprintf(text + size, sizeof text - size, ":%u", static_cast<unsigned>(to.port));
    if (from) size += snprintf(text + size, sizeof text - size, "\r\nRange: bytes=%u-", static_cast<unsigned>(from));
    size += snprintf(text + size, sizeof text - size, "\r\nUser-Agent: " OS_TITLE "\r\nAccept: */*\r\nConnection: close\r\n\r\n");
    r = ask_network(tls, NET_SEND, {socket_, silence_ms}, text, size);
    if (!r.good()) return r;
    static char row[1100];
    if (!line(row, sizeof row)) return failure;
    if (strncmp(row, "HTTP/1.", 7) || !(code = static_cast<int>(strtoul(row + 9, nullptr, 10)))) return bad(UPDATE_E_ANSWER);
    for (int i = 0; ; ++i) {
      if (!line(row, sizeof row)) return failure;
      if (!*row) break;
      if (i == 100) return bad(UPDATE_E_ANSWER);
      if (const char* v = value(row, "content-length")) { left_ = strtoul(v, nullptr, 10); known_ = true; }
      else if (const char* v = value(row, "transfer-encoding")) chunked_ = !strcmp(v, "chunked");
      else if (const char* v = value(row, "location")) snprintf(location_, sizeof location_, "%s", v);
    }
    if (chunked_) { known_ = true; left_ = 0; }
    return {};
  }
  static const char* value(const char* row, const char* name) {  // большие и малые буквы в имени — одно и то же
    while (*name) {
      const char c = *row++;
      if ((c >= 'A' && c <= 'Z' ? c + 32 : c) != *name++) return nullptr;
    }
    if (*row++ != ':') return nullptr;
    return row + strspn(row, " \t");
  }

  uint32_t socket_ = 0, at_ = 0, end_ = 0, left_ = 0;  // left_ — сколько осталось до конца тела или куска
  bool known_ = false, chunked_ = false, first_ = true, last_ = false;
  char location_[1100];
  uint8_t in_[4096];
};

Http http;

Result refusal(int code) { return code == 404 ? bad(UPDATE_E_NOTHING) : bad(UPDATE_E_SERVER, code); }

// Файл с сервера как источник выпуска. Соединение оборвалось — просит остаток, а не всё заново.
struct Download {
  const Address& from;
  uint32_t size, at = 0;
  bool open = false;
  int failures = 0;
  Source source;

  bool connect() {
    source.failure = http.get(from, at);
    if (!source.failure.good()) return false;
    if (http.code == 206 && at) return true;
    if (http.code == 416) { source.failure = bad(UPDATE_E_SHORT); return false; }  // остатка нет: файл короче обещанного
    if (http.code != 200) { source.failure = refusal(http.code); return false; }
    static uint8_t skipped[4096];                 // сервер не умеет отдавать с середины: лишнее пропустить
    for (uint32_t left = at; left; ) {
      const int got = http.read(skipped, left < sizeof skipped ? left : sizeof skipped);
      if (got <= 0) { source.failure = got ? http.failure : bad(UPDATE_E_SHORT); return false; }
      left -= got;
    }
    return true;
  }
  int read(uint8_t* to, uint32_t room) {
    if (at == size) return 0;
    for (;;) {
      if (open || (open = connect())) {
        const int got = http.read(to, room);
        if (got > 0) { at += got; failures = 0; return got; }
        source.failure = got ? http.failure : bad(UPDATE_E_SHORT);  // сервер сказал «всё», а файл не весь
      }
      http.close();
      open = false;
      // Повтор поможет, только если подвела сеть.
      const uint32_t why = source.failure.why;
      if ((why >= TLS_E_NO_TIME && why < TLS_E_SPOILED) || why >= UPDATE_E_SERVER || ++failures > retry_limit) return -1;
      os_print(OS_LOG_WARNING, "download interrupted at %u KB, trying again", static_cast<unsigned>(at / 1024));
      os_sleep_ms(1000 * failures);
    }
  }
};

bool parse_hex(const char* text, uint8_t* to, size_t size) {
  for (size_t i = 0; i < 2 * size; ++i) {
    const char c = text[i] | 32;
    const int digit = c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'f' ? c - 'a' + 10 : -1;
    if (digit < 0) return false;
    to[i / 2] = static_cast<uint8_t>(i % 2 ? to[i / 2] | digit : digit << 4);
  }
  return !text[2 * size];
}

bool parse_description(char* text, Release& to) {
  uint32_t found = 0;
  char* const notes = to.offer.notes;
  for (char* rest = text; *rest; ) {
    char* const row = cut(rest, '\n');
    row[strcspn(row, "\r")] = 0;
    char* value = strchr(row, ' ');
    if (!value) continue;
    *value++ = 0;
    if (!strcmp(row, "version")) found |= snprintf(to.offer.version, sizeof to.offer.version, "%s", value) < static_cast<int>(sizeof to.offer.version) ? 1 : 0;
    else if (!strcmp(row, "build")) to.offer.build = strtoul(value, nullptr, 16);
    else if (!strcmp(row, "size")) found |= (to.offer.size = strtoul(value, nullptr, 10)) ? 2 : 0;
    else if (!strcmp(row, "sha256")) found |= parse_hex(value, to.sha256, sizeof to.sha256) ? 4 : 0;
    else if (!strcmp(row, "note")) snprintf(notes + strlen(notes), sizeof to.offer.notes - strlen(notes), "%s%s", *notes ? "\n" : "", value);
    else if (!strcmp(row, "file")) {              // имя, а не адрес: файл — рядом с описанием
      const size_t folder = strrchr(to.file.path, '/') + 1 - to.file.path;
      if (*value && !value[strspn(value, "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789._-")] && folder + strlen(value) < sizeof to.file.path) {
        strcpy(to.file.path + folder, value);
        found |= 8;
      }
    }
  }
  return found == 15;
}

}  // namespace

bool newer(const char* version, const char* than) {
  for (int i = 0; i < 3; ++i) {
    char *a, *b;
    const unsigned long x = strtoul(version, &a, 10), y = strtoul(than, &b, 10);
    if (x != y) return x > y;
    version = a + (*a == '.');
    than = b + (*b == '.');
  }
  return false;
}

Result server_ask(Release& to) {
  to = {};
  char url[1100];
  if (!get_setting("update.source", url, sizeof url) || !*url) strcpy(url, default_source);
  if (!parse(url, to.file)) return bad(UPDATE_E_SOURCE);
  Result r = http.get(to.file);
  if (!r.good()) return r;
  if (http.code != 200) { http.close(); return refusal(http.code); }
  static char text[4096];
  uint32_t size = 0;
  int got = 1;
  while (size < sizeof text - 1 && (got = http.read(reinterpret_cast<uint8_t*>(text) + size, sizeof text - 1 - size)) > 0) size += got;
  http.close();
  if (got < 0) return http.failure;
  if (got) return bad(UPDATE_E_ANSWER);           // таких длинных описаний не бывает
  text[size] = 0;
  return parse_description(text, to) ? Result{} : bad(UPDATE_E_ANSWER);
}

Result server_install(const Release& release) {
  Download download = {release.file, release.offer.size};
  download.source = {[](void* self, uint8_t* to, uint32_t size) { return static_cast<Download*>(self)->read(to, size); }, &download, {}};
  carry(nullptr, release.file.host);
  const Result result = install(download.source, release.offer.size, release.sha256);
  carried(result);
  http.close();
  return result;
}
