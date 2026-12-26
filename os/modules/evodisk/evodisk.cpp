// Служба evodisk: диски Evo как обычные блочные устройства ОС (abi/block.h). Файлов она не знает — это дело files:
// ей служба сообщает о дисках (FILES_ATTACH) в начале каждого сеанса с Evo и забирает их обратно в конце.
//
// ТОМА. Загрузочный диск Evo — /evo, остальные — /evo-sd1, /evo-sd2, /evo-nemo1, /evo-nemo2, /evo-smuc1, /evo-smuc2.
//
// КАКИЕ ДИСКИ ЕСТЬ. У Evo шесть мест для дисков, а заняты обычно одно-два. Служба отдаёт службе files все шесть и
// тут же просит её посмотреть на каждый (FILES_CHECK), а потом поступает так:
//   — диска IDE нет — забирает его обратно (FILES_DETACH). На ходу диски IDE не подключают: до следующего сеанса
//     с Evo он не появится, и в списке дисков ему делать нечего;
//   — в гнезде карты SD пусто — диск остаётся у службы files пустым (FILES_VOLUME_EMPTY), а служба заглядывает в
//     гнездо каждые sd_look_ms: карту вставили — files прочитает её и откроет её тома, вынули — закроет.
// До 26.12.2026 незагрузочные диски никто не проверял, пока к ним не обратятся: про диск, которого нет, никто не
// знал, что его нет, и рабочий стол показывал значки всех шести («Карта Evo 2», «SMUC HDD Master» на плате, где
// их нет). Спросить Evo про отсутствующий диск стоит сотые доли секунды (замер на плате: гнездо SD — 0,09 с, диск
// IDE, которого нет, — 0,01 с), так что проверять их все сразу не накладно.
// Просьба посмотреть на диск — обычный вызов службы files по пути тома, поэтому у модуля есть право files.
//
// ПОТОКОВ ДВА. Главный отдаёт секторы всех дисков: приказы Evo всё равно исполняет по одному. Второй следит за
// сеансом и говорит со службой files. Делал бы это главный — он ждал бы её, пока она ждёт от него секторов.
//
// К сырым секторам допущены только модули с правом disk: одна неверная запись в таблицу FAT портит весь диск. Служба
// files получает для каждого диска отдельный порт, о котором больше никто не знает.
// Запись открывает настройка evodisk.write = yes, без неё диски только читаются.
#include <cstdio>
#include <cstring>
#include "block.h"
#include "disk.hpp"
#include "env.hpp"
#include "fair.hpp"
#include "files.h"
#include "os.h"
#include "remote.hpp"
#include "settings.h"

namespace {

using namespace evo;

Remote orders;
int settings;

struct Unit {
  const char* name;
  const char* volume;      // имя диска для службы files, если он не загрузочный
  uint8_t device;
  Disk disk{orders};
  int port = 0;            // для модулей с правом disk
  int given = 0;           // для службы files
  uint32_t attached = 0;   // номер диска у неё
  uint32_t media = 0;      // который по счёту носитель; растёт, когда диск открывают заново
} units[] = {
  {"block.evo.sd", "evo-sd1", EVO_SD}, {"block.evo.sd2", "evo-sd2", EVO_SD2},
  {"block.evo.nemo1", "evo-nemo1", EVO_NEMO_MASTER}, {"block.evo.nemo2", "evo-nemo2", EVO_NEMO_SLAVE},
  {"block.evo.smuc1", "evo-smuc1", EVO_SMUC_MASTER}, {"block.evo.smuc2", "evo-smuc2", EVO_SMUC_SLAVE},
};
struct Client { Holder holder; uint32_t client, media; } clients[64];  // носитель, с которым клиент работает: он спросил BLOCK_INFO

uint8_t buffer[EVO_SECTORS * EVO_SECTOR];

Client* find(uint32_t client) {
  for (Client& c : clients) if (c.holder && c.client == client) return &c;
  return nullptr;
}

bool write_allowed() {
  char value[8] = {};
  os_call call = {};
  call.code = SETTINGS_GET;
  call.in = "evodisk.write"; call.in_size = 13;
  call.out = value; call.out_size = sizeof value - 1;
  call.timeout_ms = 5000;
  return os_do_call(settings, &call) == OS_OK && !strcmp(value, "yes");
}

int status_of(uint8_t result) {
  switch (result) {
    case EVO_OK: return OS_OK;
    case EVO_E_SESSION: case EVO_E_CHANGED: case EVO_E_NO_DEVICE: return OS_E_NO_MEDIA;
    case EVO_E_READ_ONLY: return OS_E_READ_ONLY;
    case EVO_E_PARAM: return OS_E_BAD_VALUE;
    case EVO_E_MEMORY: return OS_E_NO_MEMORY;
  }
  return OS_E_IO;
}

int info(Unit& unit, const os_request& r, uint32_t ret[4]) {
  Disk& disk = unit.disk;
  // Открыт — всё равно спросить, тот ли он: карту могли сменить, а ошибок с тех пор не было.
  if (!disk.ready() || disk.check() != EVO_OK) {
    const uint8_t result = disk.open(unit.device);
    if (result == EVO_E_SD_SILENT || result == EVO_E_IDE_SILENT) return OS_E_NO_MEDIA;
    if (result != EVO_OK) { ret[0] = result; return status_of(result); }
    if (!(++unit.media & 0xFFFF)) ++unit.media;  // в ответе — 16 разрядов, и ноль там не номер
  }
  Client* client = find(r.client);
  if (!client && !(client = take_row(clients, holder_of(r)))) return OS_E_FULL;
  client->client = r.client;
  client->media = unit.media;
  disk.set_writable(write_allowed());
  ret[0] = EVO_SECTOR; ret[1] = disk.sectors(); ret[2] = EVO_SECTOR;
  ret[3] = BLOCK_FLAG_SLOW | (is_sd(unit.device) ? BLOCK_FLAG_REMOVABLE : 0) | (disk.writable() ? 0 : BLOCK_FLAG_READ_ONLY) | unit.media << BLOCK_MEDIA_SHIFT;
  const uint32_t size = strlen(disk.model());
  return size && r.out_size ? os_store(r.token, 0, disk.model(), size < r.out_size ? size : r.out_size) : OS_OK;
}

int read(Disk& disk, const os_request& r, uint32_t ret[4]) {
  uint32_t sector = r.arg[0] + r.arg[1] / EVO_SECTOR, skip = r.arg[1] % EVO_SECTOR;
  for (uint32_t done = 0; done < r.out_size; ) {
    const uint32_t left = r.out_size - done, need = (skip + left + EVO_SECTOR - 1) / EVO_SECTOR;
    const uint32_t count = need < EVO_SECTORS ? need : EVO_SECTORS;
    const uint8_t result = disk.read(sector, count, buffer);
    if (result != EVO_OK) { ret[0] = result; return status_of(result); }
    const uint32_t part = count * EVO_SECTOR - skip < left ? count * EVO_SECTOR - skip : left;
    const int stored = os_store(r.token, done, buffer + skip, part);
    if (stored < 0) return stored;
    done += part;
    sector += count;
    skip = 0;
  }
  return OS_OK;
}

int write(Disk& disk, const os_request& r, uint32_t ret[4]) {
  if (r.arg[1] || !r.in_size || r.in_size % EVO_SECTOR) return OS_E_BAD_VALUE;
  for (uint32_t done = 0; done < r.in_size; ) {
    const uint32_t part = r.in_size - done < sizeof buffer ? r.in_size - done : sizeof buffer;
    const int fetched = os_fetch(r.token, done, buffer, part);
    if (fetched < 0) return fetched;
    const uint8_t result = disk.write(r.arg[0] + done / EVO_SECTOR, part / EVO_SECTOR, buffer);
    if (result != EVO_OK) { ret[0] = result; return status_of(result); }
    done += part;
  }
  return OS_OK;
}

int handle(Unit& unit, const os_request& r, uint32_t ret[4]) {
  if (r.port != unit.given && os_right(r.token, "disk") != 1) return OS_E_DENIED;
  if (r.code == BLOCK_INFO) return info(unit, r, ret);
  const Client* const client = find(r.client);
  if (!client || !unit.media || client->media != unit.media || !unit.disk.ready()) return OS_E_NO_MEDIA;
  switch (r.code) {
    case BLOCK_READ: return read(unit.disk, r, ret);
    case BLOCK_WRITE: return write(unit.disk, r, ret);
    case BLOCK_SYNC: ret[0] = unit.disk.sync(); return status_of(static_cast<uint8_t>(ret[0]));
  }
  return OS_E_NO_OPERATION;
}

// ---- Второй поток: сеанс с Evo и служба files ----

int files, events;
env::Signal news;                      // сеанс сменился или ушёл клиент: может быть, это служба files

int tell_files(uint32_t code, uint32_t arg, os_call& call) {
  call.code = code;
  call.arg[0] = arg;
  call.timeout_ms = OS_FOREVER;
  return os_do_call(files, &call);
}
constexpr uint32_t sd_look_ms = 10000;  // как часто заглядывать в гнёзда карт SD: вставили ли карту, вынули ли
uint8_t boot_now;                       // загрузочный диск сеанса, диски которого отданы: он у службы files зовётся evo

const char* name_of(const Unit& unit) { return unit.device == boot_now ? "evo" : unit.volume; }

// Что служба files знает о диске с таким именем: FILES_VOLUME_…; −1 — такого диска у неё нет. Диски она называет по
// порядку (FILES_VOLUME с номером), свой находим по имени; первый раздел диска зовётся так же, как сам диск.
int state_of(const char* name) {
  for (uint32_t i = 0; i < 64; ++i) {
    os_call call = {};
    files_volume volume;
    call.out = &volume; call.out_size = sizeof volume;
    if (tell_files(FILES_VOLUME, i, call) != OS_OK) break;
    if (!strcmp(volume.name, name)) return static_cast<int>(volume.state);
  }
  return -1;
}
// Попросить службу files посмотреть на диск: на месте ли носитель, тот ли он. Что вышло, она покажет в его
// состоянии (state_of). Ответ — как от tell_files: OS_E_RESTARTED — служба files перезапустилась.
int look_at(const char* name) {
  char path[40];
  snprintf(path, sizeof path, "/%s", name);
  os_call call = {};
  call.in = path; call.in_size = strlen(path);
  return tell_files(FILES_CHECK, 0, call);
}
// Отдать диски службе files и узнать, какие из них есть на самом деле. false — она перезапустилась посреди дела:
// всё сначала.
bool attach(uint8_t boot) {
  boot_now = boot;
  for (Unit& unit : units) {
    const char* const name = name_of(unit);
    os_call call = {};
    call.in = name; call.in_size = strlen(name);
    call.pass = unit.given;
    const int status = tell_files(FILES_ATTACH, unit.device == boot ? 0 : FILES_LATER, call);
    if (status == OS_E_RESTARTED) return false;
    if (status == OS_OK) unit.attached = call.ret[0];
    else env::print(env::Error, "disk %s not attached: error %d", name, status);
  }
  // Загрузочный диск служба files прочитала сама, остальные — только по просьбе.
  for (Unit& unit : units) {
    if (!unit.attached || unit.device == boot) continue;
    if (look_at(unit.volume) == OS_E_RESTARTED) return false;
    if (is_sd(unit.device) || state_of(unit.volume) != FILES_VOLUME_EMPTY) continue;
    os_call call = {};                 // диска IDE нет: он не появится, пока Evo не включат заново
    tell_files(FILES_DETACH, unit.attached, call);
    unit.attached = 0;
  }
  return true;
}
// Заглянуть в гнёзда карт SD: карту могли вставить или вынуть, а сама Evo об этом не скажет.
void look_at_cards() {
  for (Unit& unit : units) if (unit.attached && is_sd(unit.device)) look_at(name_of(unit));
}
void detach() {
  for (Unit& unit : units) {
    os_call call = {};
    if (unit.attached) tell_files(FILES_DETACH, unit.attached, call);
    unit.attached = 0;
  }
}

void follow(void*) {
  Remote evo;                          // своя связь: замка внутри нет
  if (!evo.open()) return;
  uint32_t session = 0;                // сеанс, диски которого отданы службе files
  uint32_t looked = env::millis();     // когда в последний раз заглядывали в гнёзда карт
  for (bool watching = false; ; ) {
    if (!watching) evo.watch(events);
    const Orders::State now = evo.state();
    watching = !evo.forgotten();
    if (!watching) continue;
    os_call call = {};
    files_volume first;
    call.out = &first; call.out_size = sizeof first;
    if (tell_files(FILES_VOLUME, 0, call) == OS_E_RESTARTED) session = 0;  // новая служба files о наших дисках не знает
    if (now.session != session) {
      detach();
      session = now.session;
      if (session && !attach(now.boot_device)) { session = 0; continue; }
      looked = env::millis();          // только что посмотрели на все диски
    }
    if (session && env::millis() - looked >= sd_look_ms) {
      look_at_cards();
      looked = env::millis();
    }
    news.wait(sd_look_ms);             // заодно — вдруг перезапустилась служба evo
  }
}

}  // namespace

int main() {
  settings = os_open("settings");
  files = os_open("files");
  events = os_port();
  if (!orders.open() || settings < 0 || files < 0 || events < 0) return 1;
  for (Unit& unit : units) if ((unit.port = os_serve(unit.name)) < 0 || (unit.given = os_port()) < 0) return 2;
  static os_thread follower;
  if (os_thread_start(&follower, follow, nullptr, 8192, 6) < 0) return 3;
  for (;;) {
    os_request r;
    if (os_receive(0, &r, nullptr, 0, OS_FOREVER) < 0) continue;
    if (r.code == OS_CODE_DISCONNECT) {
      if (Client* const client = find(r.client)) *client = {};
      news.raise();
      continue;
    }
    if (r.port == events) { news.raise(); continue; }
    if (r.passed > 0) os_close(r.passed);
    uint32_t ret[4] = {};
    int status = OS_E_NO_OPERATION;
    for (Unit& unit : units) if (unit.port == r.port || unit.given == r.port) status = handle(unit, r, ret);
    os_reply(r.token, status < 0 ? status : OS_OK, ret, nullptr, 0);
  }
}
