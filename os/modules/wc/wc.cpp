// Служба wc: по просьбе программы отдаёт компьютер Evo коммандеру Wild Commander.
//
// Читает файл WC сама Evo: программа OS.SPG знает секторы, но не знает файлов. Поэтому служба узнаёт у files, в каких
// секторах диска лежит /wc/boot.$C, и передаёт их номера приказом RUN_WC (evo/PROTOCOL.md).
#include "env.hpp"
#include "files.h"
#include "guard.hpp"
#include "os.h"
#include "remote.hpp"
#include "wc.h"

namespace {

using namespace evo;

constexpr char volume[] = "/evo", path[] = "/evo/wc/boot.$C";
constexpr uint32_t piece_limit = 170;               // столько вмещает один приказ
constexpr uint32_t wait_volume = 3000;              // мс: столько после начала сеанса ждём, пока появится /evo

Remote orders;
int files;

int files_call(uint32_t code, os_call& call, const char* text = nullptr) {
  call.code = code;
  if (text) { call.in = text; call.in_size = strlen(text); }
  call.timeout_ms = OS_FOREVER;
  return os_do_call(files, &call);
}

// Сохранить всё, что записано на диски Evo: WC читает и пишет их сам, а наше, несохранённое, пропадёт. Ответ — вышло ли; unsaved — 1 + номер тома,
// который не сохранился. gone — диск ушёл как раз между двумя вопросами: Evo сбросили, и evodisk забирает диски, чтобы отдать их заново.
int flush_all(uint32_t& unsaved, bool& gone) {
  int result = OS_OK;
  for (uint32_t i = 0; ; ++i) {
    files_volume v;
    os_call call = {};
    call.arg[0] = i;
    call.out = &v; call.out_size = sizeof v;
    const int found = files_call(FILES_VOLUME, call);
    if (found == OS_E_NOT_FOUND) return result;  // тома кончились
    if (found < 0) return found;
    if (strncmp(v.name, volume + 1, 3) || v.state != FILES_VOLUME_READY) continue;
    char name[sizeof v.name + 1] = "/";
    strcat(name, v.name);
    os_call flush = {};
    const int status = files_call(FILES_FLUSH, flush, name);
    if (status >= 0) continue;
    if (status == OS_E_NO_MEDIA || status == OS_E_NOT_FOUND) gone = true;
    else if (status != OS_E_IO) return status;
    env::print(env::Error, "volume %s not saved: error %d", name, status);
    if (result == OS_OK) { result = OS_E_IO; unsaved = i + 1; }  // остальные всё равно сохраняем
  }
}

void close(uint32_t file) {
  os_call call = {};
  call.arg[0] = file;
  files_call(FILES_CLOSE, call);
}
// Один раз поискать файл WC. OS_E_NO_MEDIA — диска нет, OS_E_NOT_FOUND — нет файла. Нашёлся — остаётся открытым: пока его читает
// Evo, никто не должен его переписать.
int look(uint8_t* order, uint32_t& file) {
  // Спросить диск, та ли карта на месте: номера секторов с прежней запустили бы неизвестно что.
  os_call check = {};
  int status = files_call(FILES_CHECK, check, volume);
  if (status < 0) return status == OS_E_NOT_FOUND ? static_cast<int>(OS_E_NO_MEDIA) : status;
  // Ссылка могла увести на другой диск, а номера секторов Evo примет за номера на загрузочном.
  char real[256] = {};
  os_call way = {};
  way.out = real; way.out_size = sizeof real - 1;
  if (files_call(FILES_REAL, way, path) == OS_OK && strncmp(real, "/evo/", 5)) return OS_E_NOT_FOUND;
  os_call open = {};
  open.arg[0] = FILES_FOR_READ;
  status = files_call(FILES_OPEN, open, path);
  if (status < 0) return status == OS_E_BAD_VALUE ? static_cast<int>(OS_E_NOT_FOUND) : status;  // папка с таким именем — не файл
  file = open.ret[0];
  int count = 0;
  static files_piece pieces[piece_limit + 1];
  os_call where = {};
  where.arg[0] = file;
  where.out = pieces; where.out_size = sizeof pieces;
  status = files_call(FILES_WHERE, where);
  if (status == OS_OK && where.ret[1] != EVO_SECTOR) status = OS_E_BAD_MODULE;
  if (status == OS_OK && where.ret[0]) status = OS_E_TOO_BIG;
  for (uint32_t i = 0; status == OS_OK && i < where.out_done / sizeof *pieces; ++i) {
    for (files_piece p = pieces[i]; p.count && status == OS_OK; ) {  // в приказе у куска 16 разрядов
      const uint32_t part = p.count < 0xFFFF ? p.count : 0xFFFF;
      if (count == static_cast<int>(piece_limit)) { status = OS_E_TOO_BIG; break; }
      put32(order, p.block);
      put16(order + 4, part);
      order += 6;
      ++count;
      p.block += part;
      p.count -= part;
    }
  }
  if (status == OS_OK && !count) status = OS_E_BAD_MODULE;  // файл пуст
  if (status == OS_OK) return count;
  close(file);
  return status;
}

// Где на диске лежит файл WC: записать в order куски [сектор LE32][секторов LE16]. Возвращает, сколько их, или ошибку.
//
// После сброса Evo служба evodisk забирает диск у files и отдаёт заново. Вопрос, пришедший в этот миг, диска не найдёт —
// поэтому немного ждём. А «файла нет» может значить, что /evo исчез как раз между двумя вопросами: верим со второго раза.
int find_file(uint8_t* order, uint32_t& file) {
  const uint32_t start = env::millis();
  for (int absent = 0; ; os_sleep_ms(50)) {
    const int status = look(order, file);
    if (status == OS_E_NOT_FOUND) { if (++absent == 2) return status; continue; }
    absent = 0;
    if (status != OS_E_NO_MEDIA || env::millis() - start > wait_volume) return status;
  }
}

int run(bool anyway, uint32_t ret[4]) {
  struct Handover {
    int handle = -1;
    ~Handover() { drop_files_guard(handle); }
  } guard;
  static uint8_t order[2 + piece_limit * 6];
  Orders::State state;
  uint32_t file = 0;
  int count = 0;
  for (const uint32_t start = env::millis(); ; os_sleep_ms(50)) {
    state = orders.state();
    if (!state.session) return OS_E_NO_MEDIA;
    count = find_file(order + 2, file);
    if (count < 0) return count;
    // Защита остаётся до ответа RUN_WC. Согласие на потерю несохранённого её не отменяет.
    guard.handle = take_files_guard(FILES_BUSY_WC);
    if (guard.handle < 0) { close(file); return guard.handle; }
    bool gone = false;
    ret[1] = 0;
    const int saved = flush_all(ret[1], gone);
    if (saved >= 0) break;
    // Диск ушёл посреди вопроса: он сейчас вернётся, и сеанс Evo уже другой. Начинаем сначала, но не без конца.
    const bool again = gone && env::millis() - start < wait_volume;
    if (!gone && anyway && saved == OS_E_IO && ret[1]) break;
    close(file);
    if (!again) return saved;
    drop_files_guard(guard.handle);
    guard.handle = -1;
  }
  order[0] = state.boot_device;
  order[1] = static_cast<uint8_t>(count);
  ret[1] = 0;
  const int held = check_files_guard(guard.handle, FILES_BUSY_WC);
  if (held != OS_OK) { close(file); return held; }
  // Сеанс — тот, в котором искали файл: сбросят Evo сейчас — приказ не уйдёт.
  const uint8_t result = orders.order(EVO_ORDER_RUN_WC, order, 2 + static_cast<size_t>(count) * 6, nullptr, 0, nullptr, state.session);
  close(file);
  ret[0] = result;
  env::print(result == EVO_OK ? env::Info : env::Error, "starting WC: %s", result == EVO_OK ? "Evo is handed over to it" : result_text(result));
  switch (result) {
    case EVO_OK: return OS_OK;
    case EVO_E_SESSION: return OS_E_NO_MEDIA;
    case EVO_E_TIMEOUT: return OS_E_TIMEOUT;
    case EVO_E_WC_FILE: return OS_E_BAD_MODULE;
  }
  return OS_E_IO;
}

}  // namespace

int main() {
  files = os_open("files");
  if (files < 0 || !orders.open()) return 1;
  const int port = os_serve("wc");
  if (port < 0) return 2;
  for (;;) {
    os_request r;
    if (os_receive(port, &r, nullptr, 0, OS_FOREVER) < 0) continue;
    if (r.passed > 0) os_close(r.passed);
    if (!r.token) continue;
    uint32_t ret[4] = {};
    const int status = r.code != WC_RUN ? static_cast<int>(OS_E_NO_OPERATION) : os_right(r.token, "wc") != 1 ? static_cast<int>(OS_E_DENIED) : run(r.arg[0] == 1, ret);
    os_reply(r.token, status, ret, nullptr, 0);
  }
}
