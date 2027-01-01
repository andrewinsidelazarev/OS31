// Встроенные центры — список Mozilla, его держит Firefox. Он вшит в службу: roots_made.hpp делает при сборке
// tools/roots.py. Перемены пользователя лежат в файле /sys/trust.dat и переживают обновление ОС:
//   «TRUST1», потом записи: вид (4 байта), размер имени сервера (4), размер тела (4), имя, тело.
//   Вид 1 — добавленный сертификат, тело — он сам в DER. Вид 2 — отключённый встроенный, тело — его отпечаток.
#include "trust.hpp"
#include <cstdlib>
#include <cstring>
#include "files.h"
#include "os.h"
#include "psa/crypto.h"
#include "roots_made.hpp"

namespace {

constexpr char file_name[] = "/sys/trust.dat", new_file_name[] = "/sys/trust.new";
constexpr char mark[8] = "TRUST1";
constexpr int own_limit = 64;
constexpr int root_count = sizeof root_table / sizeof *root_table;

struct Own {                              // добавил пользователь
  uint8_t* der;
  uint32_t size;
  uint8_t print[32];
  char host[256];                         // пусто — центр для всех серверов
};
Own own[own_limit];
int own_count;
bool off[root_count];                     // какие встроенные отключены
int files;

struct Record { uint32_t kind, host_size, body_size; };
enum { record_own = 1, record_off = 2 };

// ---- Файл ----

int call(uint32_t code, uint32_t arg0, uint32_t arg1, const void* in, uint32_t in_size, void* out, uint32_t out_size, uint32_t ret[4]) {
  os_call c;
  int status;
  do {
    c = {};
    c.code = code;
    c.arg[0] = arg0; c.arg[1] = arg1;
    c.in = in; c.in_size = in_size;
    c.out = out; c.out_size = out_size;
    c.timeout_ms = OS_FOREVER;
    status = os_do_call(files, &c);
  } while (status == OS_E_RESTARTED);
  if (ret) memcpy(ret, c.ret, sizeof c.ret);
  return status == OS_OK ? static_cast<int>(c.out_done) : status;
}

// Новый файл пишется рядом и потом занимает место старого: выключат питание — останется либо тот, либо другой.
int save() {
  uint32_t size = sizeof mark;
  for (int i = 0; i < own_count; ++i) size += sizeof(Record) + strlen(own[i].host) + own[i].size;
  for (const bool is_off : off) if (is_off) size += sizeof(Record) + 32;
  uint8_t* const image = static_cast<uint8_t*>(malloc(size));
  if (!image) return OS_E_NO_MEMORY;
  uint8_t* to = image;
  const auto put = [&](const void* from, uint32_t bytes) { memcpy(to, from, bytes); to += bytes; };
  put(mark, sizeof mark);
  for (int i = 0; i < own_count; ++i) {
    const Record r = {record_own, static_cast<uint32_t>(strlen(own[i].host)), own[i].size};
    put(&r, sizeof r); put(own[i].host, r.host_size); put(own[i].der, own[i].size);
  }
  for (int i = 0; i < root_count; ++i) if (off[i]) {
    const Record r = {record_off, 0, 32};
    put(&r, sizeof r); put(root_table[i].print, 32);
  }
  uint32_t ret[4];
  int status = call(FILES_OPEN, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY, 0, new_file_name, sizeof new_file_name - 1, nullptr, 0, ret);
  if (status >= 0) {
    const uint32_t file = ret[0];
    for (uint32_t at = 0; at < size && status >= 0; at += ret[0]) status = call(FILES_WRITE, file, at, image + at, size - at < 16384 ? size - at : 16384, nullptr, 0, ret);
    const int closed = call(FILES_CLOSE, file, 0, nullptr, 0, nullptr, 0, nullptr);
    if (status >= 0) status = closed;
  }
  free(image);
  char names[sizeof new_file_name + sizeof file_name];
  memcpy(names, new_file_name, sizeof new_file_name);
  memcpy(names + sizeof new_file_name, file_name, sizeof file_name);
  // Прежний файл может кто-то читать: чтение недолгое, пережидаем.
  if (status >= 0) status = call(FILES_RENAME, 0, 0, names, sizeof new_file_name + sizeof file_name - 1, nullptr, 0, nullptr);
  for (int wait = 0; status == OS_E_BUSY && wait < 40; ++wait) {
    os_sleep_ms(50);
    status = call(FILES_RENAME, 0, 0, names, sizeof new_file_name + sizeof file_name - 1, nullptr, 0, nullptr);
  }
  return status < 0 ? status : static_cast<int>(OS_OK);
}

void print_of(const uint8_t* der, uint32_t size, uint8_t print[32]) {
  size_t done;
  if (psa_hash_compute(PSA_ALG_SHA_256, der, size, print, 32, &done) != PSA_SUCCESS) abort();
}

int find_root(const uint8_t print[32]) {
  for (int i = 0; i < root_count; ++i) if (!memcmp(root_table[i].print, print, 32)) return i;
  return -1;
}
int find_own(const char* host, const uint8_t print[32]) {
  for (int i = 0; i < own_count; ++i) if (!strcmp(own[i].host, host) && !memcmp(own[i].print, print, 32)) return i;
  return -1;
}
int add_own(const char* host, const uint8_t* der, uint32_t size) {
  if (own_count == own_limit) return OS_E_FULL;
  Own& o = own[own_count];
  if (!(o.der = static_cast<uint8_t*>(malloc(size)))) return OS_E_NO_MEMORY;
  memcpy(o.der, der, size);
  o.size = size;
  strcpy(o.host, host);
  print_of(der, size, o.print);
  ++own_count;
  return OS_OK;
}
void remove_own(int index) {
  free(own[index].der);
  own[index] = own[--own_count];
  own[own_count] = {};
}

// ---- Чтение сертификата ----

struct Certificate {                      // разобранный сертификат: сам освобождает память
  mbedtls_x509_crt crt;
  Certificate() { mbedtls_x509_crt_init(&crt); }
  ~Certificate() { mbedtls_x509_crt_free(&crt); }
};

// Имена в сертификате написал кто угодно: управляющих знаков в них для экрана быть не должно.
void copy_name(char* to, size_t room, const mbedtls_x509_name* names) {
  static constexpr uint8_t wanted[] = {3, 11, 10};  // 2.5.4.3 — имя, 2.5.4.11 — отдел, 2.5.4.10 — организация: что найдётся первым
  const mbedtls_x509_name* best = nullptr;
  for (const uint8_t kind : wanted) {
    for (const mbedtls_x509_name* n = names; n && !best; n = n->next)
      if (n->oid.len == 3 && n->oid.p[0] == 0x55 && n->oid.p[1] == 4 && n->oid.p[2] == kind && n->val.len) best = n;
    if (best) break;
  }
  size_t at = 0;
  const auto put = [&](uint32_t letter) {
    if (letter < 0x20 || (letter >= 0x7F && letter < 0xA0)) letter = '?';
    const size_t bytes = letter < 0x80 ? 1 : letter < 0x800 ? 2 : letter < 0x10000 ? 3 : 4;
    if (at + bytes >= room) return false;
    if (bytes == 1) { to[at++] = static_cast<char>(letter); return true; }
    to[at++] = static_cast<char>((bytes == 2 ? 0xC0 : bytes == 3 ? 0xE0 : 0xF0) | letter >> (6 * (bytes - 1)));
    for (size_t i = bytes - 1; i--; ) to[at++] = static_cast<char>(0x80 | (letter >> (6 * i) & 0x3F));
    return true;
  };
  if (best) {
    const uint8_t* const p = best->val.p;
    const size_t size = best->val.len;
    if (best->val.tag == MBEDTLS_ASN1_BMP_STRING) {
      for (size_t i = 0; i + 1 < size && put(p[i] << 8 | p[i + 1]); i += 2) {}
    } else if (best->val.tag == MBEDTLS_ASN1_UTF8_STRING) {
      for (size_t i = 0; i < size; ) {
        const int more = p[i] < 0x80 ? 0 : p[i] >= 0xC2 && p[i] < 0xE0 ? 1 : (p[i] & 0xF0) == 0xE0 ? 2 : p[i] >= 0xF0 && p[i] < 0xF5 ? 3 : -1;
        uint32_t letter = more <= 0 ? p[i] : p[i] & (0x3F >> more);
        bool good = more >= 0 && i + more < size;
        for (int k = 1; good && k <= more; ++k) { good = (p[i + k] & 0xC0) == 0x80; letter = letter << 6 | (p[i + k] & 0x3F); }
        if (!put(good ? letter : '?')) break;
        i += good ? more + 1 : 1;
      }
    } else {
      for (size_t i = 0; i < size && put(p[i]); ++i) {}  // остальные виды строк — по байту на букву
    }
  }
  to[at] = 0;
}

uint32_t seconds(const mbedtls_x509_time& t) {  // с 1970 года
  const int year = t.mon > 2 ? t.year : t.year - 1, month = (t.mon + 9) % 12;  // год — с 1 марта: тогда лишний день февраля в конце
  const int64_t days = 365LL * year + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5 + t.day - 1 - 719468;
  const int64_t all = days * 86400 + t.hour * 3600 + t.min * 60 + t.sec;
  return all < 0 ? 0 : all > 0xFFFFFFFFLL ? 0xFFFFFFFF : static_cast<uint32_t>(all);
}

void describe(const mbedtls_x509_crt& crt, tls_certificate& out) {
  out = {};
  print_of(crt.raw.p, crt.raw.len, out.print);
  out.flags = crt.MBEDTLS_PRIVATE(ca_istrue) ? static_cast<uint32_t>(TLS_CENTER) : 0;
  out.from = seconds(crt.valid_from);
  out.until = seconds(crt.valid_to);
  copy_name(out.name, sizeof out.name, &crt.subject);
  copy_name(out.issuer, sizeof out.issuer, &crt.issuer);
}
bool describe(const uint8_t* der, uint32_t size, tls_certificate& out) {
  Certificate c;
  const int bad = mbedtls_x509_crt_parse_der_nocopy(&c.crt, der, size);
  if (bad) os_print(OS_LOG_WARNING, "certificate cannot be parsed: -0x%04x", static_cast<unsigned>(-bad));
  if (bad) return false;
  describe(c.crt, out);
  return true;
}

// Один сертификат, PEM или DER.
int parse(Certificate& c, uint8_t* text, uint32_t size) {
  text[size] = 0;                         // у PEM библиотека ждёт в конце нуль и считает его
  const bool pem = strstr(reinterpret_cast<char*>(text), "-----BEGIN") != nullptr;
  const int bad = pem ? mbedtls_x509_crt_parse(&c.crt, text, size + 1) : mbedtls_x509_crt_parse_der(&c.crt, text, size);
  return bad || c.crt.next ? OS_E_BAD_VALUE : c.crt.raw.len > certificate_limit ? OS_E_TOO_BIG : OS_OK;
}

// ---- Поиск центра ----

// Mbed TLS спрашивает: кто мог подписать сертификат child? Ответ — цепочка разобранных сертификатов, освободит она сама.
int find_centers(void*, const mbedtls_x509_crt* child, mbedtls_x509_crt** found) {
  mbedtls_x509_crt* const list = static_cast<mbedtls_x509_crt*>(calloc(1, sizeof(mbedtls_x509_crt)));
  if (!list) return MBEDTLS_ERR_X509_ALLOC_FAILED;
  mbedtls_x509_crt_init(list);
  bool any = false;
  const mbedtls_x509_buf& issuer = child->issuer_raw;
  for (int i = 0; i < own_count; ++i) {
    if (*own[i].host) continue;
    Certificate c;
    if (mbedtls_x509_crt_parse_der_nocopy(&c.crt, own[i].der, own[i].size) || c.crt.subject_raw.len != issuer.len || memcmp(c.crt.subject_raw.p, issuer.p, issuer.len)) continue;
    any |= !mbedtls_x509_crt_parse_der_nocopy(list, own[i].der, own[i].size);
  }
  for (int i = 0; i < root_count; ++i) {
    const Root& r = root_table[i];
    if (off[i] || r.subject_size != issuer.len || memcmp(root_bytes + r.at + r.subject_at, issuer.p, issuer.len)) continue;
    any |= !mbedtls_x509_crt_parse_der_nocopy(list, root_bytes + r.at, r.size);
  }
  if (any) { *found = list; return 0; }
  free(list);
  *found = nullptr;
  return 0;
}

}  // namespace

// ---- Снаружи ----

void trust_begin(int files_service) { files = files_service; }

// Файл целиком: место под него отдаст тот, кто просил. Слишком большой или обрезанный — всё равно ответ: решать, цел ли он, не здесь.
static int read_all(uint8_t*& image, uint32_t& size) {
  uint32_t ret[4];
  int status = call(FILES_OPEN, FILES_FOR_READ, 0, file_name, sizeof file_name - 1, nullptr, 0, ret);
  if (status < 0) return status;
  const uint32_t file = ret[0], whole = ret[1] <= 4u << 20 ? ret[1] : 0;
  size = 0;
  if (!(image = static_cast<uint8_t*>(malloc(whole ? whole : 1)))) status = OS_E_NO_MEMORY;
  while (status >= 0 && size < whole) {
    status = call(FILES_READ, file, size, nullptr, 0, image + size, whole - size < 16384 ? whole - size : 16384, ret);
    if (!status) break;                   // кончился раньше, чем обещал
    if (status > 0) size += status;
  }
  call(FILES_CLOSE, file, 0, nullptr, 0, nullptr, 0, nullptr);
  if (status < 0) { free(image); image = nullptr; }
  return status < 0 ? status : static_cast<int>(OS_OK);
}

// НЕ ПРОЧЛОСЬ — НЕ ЗНАЧИТ «НИЧЕГО НЕ МЕНЯЛ». Нет файла — значит. А при любой другой ошибке соединений нет, списка тоже, и в следующий раз файл читается
// снова: иначе ОС верила бы центру, который человек отключил, а первая же новая запись стёрла бы на диске все прежние.
int trust_ready() {
  static bool ready;
  if (ready) return OS_OK;
  uint8_t* image = nullptr;
  uint32_t size = 0;
  int status = read_all(image, size);
  if (status == OS_E_NOT_FOUND) { ready = true; return OS_OK; }
  if (status != OS_OK) { os_print(OS_LOG_WARNING, "%s was not read: error %d", file_name, status); return status; }
  bool good = size >= sizeof mark && !memcmp(image, mark, sizeof mark);
  for (uint32_t at = sizeof mark; good && at < size; ) {
    Record r;
    good = size - at >= sizeof r;
    if (!good) break;
    memcpy(&r, image + at, sizeof r);
    at += sizeof r;
    good = r.host_size < sizeof Own::host && r.body_size && r.body_size <= certificate_limit && size - at >= r.host_size + r.body_size;
    if (!good) break;
    char host[sizeof Own::host] = {};
    memcpy(host, image + at, r.host_size);
    const uint8_t* const body = image + at + r.host_size;
    if (r.kind == record_own) good = (status = add_own(host, body, r.body_size)) == OS_OK;
    else if (r.kind == record_off && r.body_size == 32) { const int root = find_root(body); if (root >= 0) off[root] = true; }
    at += r.host_size + r.body_size;
  }
  free(image);
  if (status == OS_E_NO_MEMORY) {         // места не хватило посередине: половина списка хуже, чем подождать
    while (own_count) remove_own(own_count - 1);
    memset(off, 0, sizeof off);
    return status;
  }
  if (!good) os_print(OS_LOG_ERROR, "%s is damaged: not all user certificates were read", file_name);
  ready = true;
  return OS_OK;
}

void trust_attach(mbedtls_ssl_config* config) { mbedtls_ssl_conf_ca_cb(config, find_centers, nullptr); }

bool trust_has_host(const char* host) {
  for (int i = 0; i < own_count; ++i) if (*own[i].host && !strcmp(own[i].host, host)) return true;
  return false;
}

uint32_t trust_judge(const char* host, const mbedtls_x509_crt& certificate, uint32_t flags, bool time_known) {
  for (int i = 0; i < own_count; ++i)
    if (*own[i].host && !strcmp(own[i].host, host) && own[i].size == certificate.raw.len && !memcmp(own[i].der, certificate.raw.p, own[i].size)) return 0;
  if (!time_known) return TLS_E_NO_TIME;
  // Кто не подписан своими, у того ни имя, ни срок ничего не значат: сначала — подпись.
  if (flags & MBEDTLS_X509_BADCERT_NOT_TRUSTED) return TLS_E_NOT_TRUSTED;
  if (flags & MBEDTLS_X509_BADCERT_EXPIRED) return TLS_E_EXPIRED;
  if (flags & MBEDTLS_X509_BADCERT_FUTURE) return TLS_E_TOO_EARLY;
  if (flags & MBEDTLS_X509_BADCERT_CN_MISMATCH) return TLS_E_OTHER_NAME;
  return flags ? static_cast<uint32_t>(TLS_E_BAD_CERTIFICATE) : 0;
}

int trust_list(uint32_t index, tls_certificate& out) {
  if (index < static_cast<uint32_t>(own_count)) {
    const Own& o = own[index];
    if (!describe(o.der, o.size, out)) return OS_E_IO;
    out.flags |= TLS_OWN;
    strcpy(out.host, o.host);
    return OS_OK;
  }
  index -= own_count;
  if (index >= static_cast<uint32_t>(root_count)) return OS_E_NOT_FOUND;
  if (!describe(root_bytes + root_table[index].at, root_table[index].size, out)) return OS_E_IO;
  if (off[index]) out.flags |= TLS_OFF;
  return OS_OK;
}

int trust_look(uint8_t* text, uint32_t size, tls_certificate& out) {
  Certificate c;
  const int status = parse(c, text, size);
  if (status == OS_OK) describe(c.crt, out);
  return status;
}

int trust_add(const char* host, uint8_t* text, uint32_t size, tls_certificate& out) {
  Certificate c;
  int status = parse(c, text, size);
  if (status != OS_OK) return status;
  describe(c.crt, out);
  const int root = *host ? -1 : find_root(out.print);
  if (root >= 0) {                        // встроенный: включить снова
    const bool was = off[root];
    off[root] = false;
    if (was && (status = save()) != OS_OK) off[root] = true;
    return status;
  }
  if (!*host && !(out.flags & TLS_CENTER)) return OS_E_BAD_VALUE;  // подписывать другие он не может
  out.flags |= TLS_OWN;
  strcpy(out.host, host);
  if (find_own(host, out.print) >= 0) return OS_OK;
  if ((status = add_own(host, c.crt.raw.p, c.crt.raw.len)) == OS_OK && (status = save()) != OS_OK) remove_own(own_count - 1);
  return status;
}

int trust_remove(const char* host, const uint8_t print[32]) {
  if (const int at = find_own(host, print); at >= 0) {
    const Own kept = own[at];
    own[at] = own[--own_count];
    const int status = save();
    if (status == OS_OK) { free(kept.der); own[own_count] = {}; }
    else { own[own_count++] = own[at]; own[at] = kept; }  // на диске всё по-старому — пусть и здесь
    return status;
  }
  const int root = *host ? -1 : find_root(print);
  if (root < 0) return OS_E_NOT_FOUND;
  if (off[root]) return OS_OK;
  off[root] = true;
  const int status = save();
  if (status != OS_OK) off[root] = false;
  return status;
}

int trust_restore(const uint8_t* print) {
  const int root = print ? find_root(print) : -1;
  if (print && root < 0) return OS_E_NOT_FOUND;
  bool kept[root_count];
  memcpy(kept, off, sizeof off);
  if (print) off[root] = false;
  else memset(off, 0, sizeof off);
  const int status = memcmp(kept, off, sizeof off) ? save() : static_cast<int>(OS_OK);
  if (status != OS_OK) memcpy(off, kept, sizeof off);
  return status;
}
