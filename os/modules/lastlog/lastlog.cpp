// Служба lastlog: журнал на случай, когда прочитать его некому. Договор — abi/lastlog.h.
//
// Журнал ОС живёт в оперативной памяти: его читают по кабелю USB или по домашней сети, а после выключения платы его
// уже нет. Но плата стоит в Evo, и кабеля там нет; если при этом нет и сети, то что было с платой, узнать неоткуда.
// Бывает и хуже: плата вошла в сеть, поработала и замолчала. Поэтому первые минуты после включения конец журнала ложится
// в файл на самой плате: вскоре после каждой новой строки, а если новых нет — раз в полминуты. Каждый раз — поверх записи
// того же включения. Остановилась плата — в файле последнее, что она успела сказать, и время, когда была ещё жива.
//
// Хранятся записи нескольких последних включений: новая сдвигает прежние. Плату вынули из Evo и подключили к компьютеру,
// чтобы прочитать, — записи из Evo на месте. За одно включение их не больше limit, память flash это не изнашивает.
//
// Отдельная служба, а не часть консоли, — из-за права system.write: писать на диск ОС могут немногие, и давать это право
// всей консоли ради одного файла незачем.
#include <cstdio>
#include <cstring>
#include "evo.h"
#include "files.h"
#include "journal.h"
#include "lastlog.h"
#include "net.h"
#include "os.h"

namespace {

constexpr uint32_t quiet = 3000;                  // мс: первая запись — когда ОС уже запустилась, следующие — не чаще
constexpr uint32_t look = 500;                    // так часто смотрим, нет ли новых строк
constexpr uint32_t beat = 30000;                  // новых строк нет — записать всё равно: видно, что плата жива
constexpr uint32_t limit = 20;                    // записей за включение
constexpr uint32_t keep = 16 * 1024;              // сколько последних байтов журнала сохранить
constexpr uint32_t portion = 4096;                // пишем файл такими частями
constexpr int head = 128;                         // место под строку о том, когда сохранено

// Связь с другой службой. У каждого потока свои: один номер службы на два потока сразу — не дело.
struct Wire {
  const char* name;
  int handle = 0;                                 // открывается при первой надобности

  int call(uint32_t code, uint32_t a0, uint32_t a1, const void* in, uint32_t in_size, void* out, uint32_t out_size, uint32_t ret[4], uint32_t* got = nullptr) {
    if (handle <= 0 && (handle = os_open(name)) < 0) return handle;
    os_call c = {};
    int status = OS_E_RESTARTED;
    while (status == OS_E_RESTARTED) {            // служба перезапустилась — повторить
      c.code = code;
      c.arg[0] = a0; c.arg[1] = a1;
      c.in = in; c.in_size = in_size;
      c.out = out; c.out_size = out_size;
      c.timeout_ms = OS_FOREVER;
      status = os_do_call(handle, &c);
    }
    if (ret) memcpy(ret, c.ret, sizeof c.ret);
    if (got) *got = c.out_done;
    return status;
  }
};
struct Wires { Wire journal{"journal"}, files{"files"}, evo{"evo"}, net{"net"}; };
Wires timed, asked;                               // у потока, который сохраняет по сроку, и у главного, который отвечает на вызовы

os_mutex busy;                                    // буфер text один на оба потока; под ним же и ours
bool ours;                                        // первая запись — уже этого включения
os_thread saver;
char text[head + keep];

uint32_t now_ms() { return static_cast<uint32_t>(os_clock_us() / 1000); }

struct Path {                                     // имя записи номер number
  char text[sizeof LASTLOG_PATH + 8];
  uint32_t size;
  explicit Path(uint32_t number) { size = snprintf(text, sizeof text, LASTLOG_PATH, static_cast<unsigned>(number)); }
};
// Освободить место для записи нового включения: прежние — на номер дальше, самая старая пропадает.
void shift(Wires& to) {
  for (uint32_t number = LASTLOG_COUNT - 1; number; --number) {
    const Path from(number), next(number + 1);
    char order[2 * sizeof from.text];               // старое имя, нуль, новое
    memcpy(order, from.text, from.size + 1);
    memcpy(order + from.size + 1, next.text, next.size);
    to.files.call(FILES_RENAME, 0, 0, order, from.size + 1 + next.size, nullptr, 0, nullptr);  // такой записи нет — и сдвигать нечего
  }
}

bool evo_connected(Wires& to) {
  uint32_t ret[4] = {};
  return to.evo.call(EVO_STATE, 0, 0, nullptr, 0, nullptr, 0, ret) == OS_OK && ret[0];  // номер сеанса: ноль — Evo не соединялась
}
bool online(Wires& to) {
  net_info info;
  for (uint32_t i = 0; to.net.call(NET_INFO, i, 0, nullptr, 0, &info, sizeof info, nullptr) == OS_OK; ++i) if (info.flags & NET_ONLINE) return true;
  return false;
}

// Конец журнала — в файл. Ответ — OS_OK или ошибка.
int save(Wires& to) {
  const bool evo = evo_connected(to), network = online(to);
  os_lock(&busy);
  // Сначала — где журнал кончается: читаем его с самого старого места, ответ скажет и конец. Журнал короче того, что
  // сохраняем, — он уже весь прочитан; длиннее — читаем заново, с нужного места.
  uint32_t ret[4] = {}, got = 0;
  int status = to.journal.call(JOURNAL_READ, 0, 0, nullptr, 0, text + head, keep, ret, &got);
  const uint32_t end = ret[2], first = ret[0] - got;
  uint32_t from = first;
  if (status >= 0 && end - first > keep) {
    from = end - keep;
    status = to.journal.call(JOURNAL_READ, from, 0, nullptr, 0, text + head, keep, ret, &got);
    from = ret[0] - got;                          // пока читали, начало могло уйти вперёд
  }
  if (status < 0) { os_unlock(&busy); return status; }
  // Начали не с начала журнала — первая строка может быть обрывком, он ни к чему.
  uint32_t skip = 0;
  if (from) while (skip < got && text[head + skip++] != '\n') {}
  char line[head];
  const int line_size = snprintf(line, sizeof line, "Saved %u ms after the OS start, Evo %s, network %s, journal %u, bytes %u to %u.\n", static_cast<unsigned>(now_ms()),
                                 evo ? "connected" : "absent", network ? "on" : "off", static_cast<unsigned>(ret[1]), static_cast<unsigned>(from + skip),
                                 static_cast<unsigned>(from + got));
  char* const begin = text + head + skip - line_size;  // строка о том, когда сохранено, — вплотную перед журналом
  memcpy(begin, line, line_size);
  const uint32_t size = line_size + got - skip;

  if (!ours) shift(to);
  const Path path(1);
  status = to.files.call(FILES_OPEN, FILES_FOR_WRITE | FILES_CREATE | FILES_EMPTY, 0, path.text, path.size, nullptr, 0, ret);
  if (status < 0) { os_unlock(&busy); return status; }
  ours = true;
  const uint32_t file = ret[0];
  for (uint32_t done = 0; status >= 0 && done < size; done += ret[0]) {
    const uint32_t left = size - done;
    status = to.files.call(FILES_WRITE, file, done, begin + done, left < portion ? left : portion, nullptr, 0, ret);
    if (status >= 0 && !ret[0]) status = OS_E_IO;
  }
  if (status >= 0) status = to.files.call(FILES_SYNC, file, 0, nullptr, 0, nullptr, 0, nullptr);
  to.files.call(FILES_CLOSE, file, 0, nullptr, 0, nullptr, 0, nullptr);
  os_unlock(&busy);
  return status < 0 ? status : OS_OK;
}

int forget(Wires& to) {
  int status = OS_OK;
  os_lock(&busy);
  for (uint32_t number = 1; number <= LASTLOG_COUNT; ++number) {
    const Path path(number);
    const int one = to.files.call(FILES_REMOVE, 0, 0, path.text, path.size, nullptr, 0, nullptr);
    if (one < 0 && one != OS_E_NOT_FOUND) status = one;
  }
  ours = false;
  os_unlock(&busy);
  return status;
}

// Службу после сбоя ядро запускает заново. Писать при этом ещё раз незачем: своё за это включение она уже записала.
bool first_start() {
  os_module_info m;
  for (uint32_t i = 0; os_module(i, &m) == OS_OK; ++i) if (!strcmp(m.name, "lastlog")) return m.starts <= 1;
  return true;
}

void work(void*) {
  if (!first_start()) return;
  uint32_t saved_end = 0;
  for (uint32_t count = 0; count < limit; ++count) {
    os_sleep_ms(quiet);
    const uint32_t begin = now_ms();
    uint32_t end = saved_end;
    while (end == saved_end && now_ms() - begin < beat - quiet) {
      uint32_t ret[4] = {};
      if (timed.journal.call(JOURNAL_READ, 0, 0, nullptr, 0, nullptr, 0, ret) >= 0) end = ret[2];
      if (end == saved_end) os_sleep_ms(look);
    }
    save(timed);
    saved_end = end;
  }
}

int handle(const os_request& r) {
  if (r.kind != OS_KIND_SERVICE) return OS_E_DENIED;
  switch (r.code) {
    case LASTLOG_SAVE: return save(asked);
    case LASTLOG_FORGET: return forget(asked);
    default: return OS_E_NO_OPERATION;
  }
}

}  // namespace

int main() {
  if (os_serve("lastlog") < 0) return 1;
  os_thread_start(&saver, work, nullptr, 8 * 1024, 5);
  for (;;) {
    os_request r;
    if (os_receive(0, &r, nullptr, 0, OS_FOREVER) < 0 || !r.token) continue;  // событие «клиент ушёл» хранить нечего
    const int status = handle(r);
    if (r.passed > 0) os_close(r.passed);
    os_reply(r.token, status, nullptr, nullptr, 0);
  }
}
