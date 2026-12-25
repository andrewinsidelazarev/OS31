// Диски в памяти платы: на них видно, как быстро и надёжно работает сама служба files, когда диск не задерживает.
// Память диск берёт кусками по 64 КБ, когда в них впервые пишут: два пустых диска по 8 МБ отняли бы у платы почти всё. Только первые
// 2,5 МБ берутся сразу: на них check меряет скорость, и ждать страниц от ядра там нельзя.
#include "block.h"
#include "files.h"
#include "os.h"

constexpr uint32_t sector = 512, sectors = 16384;       // 8 МБ
constexpr uint32_t part_size = 64 * 1024, parts = sectors * sector / part_size, ready_parts = 40;
static struct Drive { const char* name; uint8_t* part[parts]; int port; } drives[] = {{"ram16"}, {"ram32"}};
static uint8_t zeros[part_size];

// Прочитать или записать на диск: запрос делится по границам кусков.
static int transfer(Drive& drive, uint32_t token, uint32_t at, uint32_t size, bool write) {
  for (uint32_t done = 0; done < size; ) {
    uint8_t*& part = drive.part[(at + done) / part_size];
    const uint32_t from = (at + done) % part_size;
    const uint32_t step = size - done < part_size - from ? size - done : part_size - from;
    if (write && !part && !(part = static_cast<uint8_t*>(os_map(part_size)))) return OS_E_NO_MEMORY;
    const int status = write ? os_fetch(token, done, part + from, step) : os_store(token, done, (part ? part : zeros) + from, step);
    if (status < 0) return status;
    done += step;
  }
  return OS_OK;
}

static void put16(uint8_t* p, uint32_t v) { p[0] = static_cast<uint8_t>(v); p[1] = static_cast<uint8_t>(v >> 8); }
static void put32(uint8_t* p, uint32_t v) { put16(p, v); put16(p + 2, v >> 16); }

// Пустой том. Числа посчитаны для 16384 секторов: FAT16 — кластер в 2 сектора, FAT32 — в один.
static void format(uint8_t* disk, bool fat32) {
  const uint32_t reserved = fat32 ? 32 : 1, table = fat32 ? 126 : 32;
  disk[0] = 0xEB; disk[1] = 0x58; disk[2] = 0x90;
  memcpy(disk + 3, "VDAC4 OS", 8);
  put16(disk + 11, sector);
  disk[13] = fat32 ? 1 : 2;                             // секторов в кластере
  put16(disk + 14, reserved);
  disk[16] = 2;                                         // таблиц FAT
  put16(disk + 17, fat32 ? 0 : 512);                    // записей в корне
  put16(disk + 19, sectors);
  disk[21] = 0xF8;
  put16(disk + 22, fat32 ? 0 : table);
  if (fat32) {
    put32(disk + 36, table);
    put32(disk + 44, 2);                                // корень — кластер 2
    put16(disk + 48, 1);                                // FSINFO
    memcpy(disk + 82, "FAT32   ", 8);                   // по этой подписи FatFs узнаёт FAT32
  }
  put16(disk + 510, 0xAA55);
  if (fat32) {
    uint8_t* const info = disk + sector;
    put32(info, 0x41615252); put32(info + 484, 0x61417272);
    put32(info + 488, 0xFFFFFFFF); put32(info + 492, 0xFFFFFFFF);  // свободно — неизвестно
    put32(info + 508, 0xAA550000);
  }
  for (uint32_t copy = 0; copy < 2; ++copy) {
    uint8_t* const fat = disk + (reserved + copy * table) * sector;
    if (fat32) { put32(fat, 0x0FFFFFF8); put32(fat + 4, 0x0FFFFFFF); put32(fat + 8, 0x0FFFFFFF); }
    else { put16(fat, 0xFFF8); put16(fat + 2, 0xFFFF); }
  }
}

static int files;
// Отдельный поток: пока files подключает диск, главный отдаёт ей секторы. Перезапустилась — подключить заново.
static void attach(void*) {
  for (;;) {
    os_call probe = {};
    files_volume v;
    probe.code = FILES_VOLUME; probe.out = &v; probe.out_size = sizeof v; probe.timeout_ms = 5000;
    static bool known;
    if (os_do_call(files, &probe) == OS_E_RESTARTED) known = false;
    for (Drive& drive : drives) {
      if (known) break;
      os_call call = {};
      call.code = FILES_ATTACH;
      call.in = drive.name; call.in_size = strlen(drive.name);
      call.pass = drive.port;
      call.timeout_ms = OS_FOREVER;
      const int status = os_do_call(files, &call);
      if (status < 0) os_print(OS_LOG_ERROR, "диск %s не подключён: %d", drive.name, status);
    }
    known = true;
    os_sleep_ms(200);
  }
}

int main() {
  files = os_open("files");
  for (Drive& drive : drives) {
    uint8_t* const begin = static_cast<uint8_t*>(os_map(ready_parts * part_size));
    drive.port = os_port();
    if (!begin || drive.port < 0) return 1;
    for (uint32_t i = 0; i < ready_parts; ++i) drive.part[i] = begin + i * part_size;
    format(begin, &drive == drives + 1);
  }
  static os_thread thread;
  if (files < 0 || os_thread_start(&thread, attach, nullptr, 8192, 5) < 0) return 2;
  for (;;) {
    os_request r;
    if (os_receive(0, &r, nullptr, 0, OS_FOREVER) < 0 || !r.token) continue;
    uint32_t ret[4] = {};
    int status = OS_E_NO_OPERATION;
    for (Drive& drive : drives) {
      if (drive.port != r.port) continue;
      const uint64_t at = uint64_t(r.arg[0]) * sector + r.arg[1], room = uint64_t(sectors) * sector;
      switch (r.code) {
        case BLOCK_INFO: ret[0] = sector; ret[1] = sectors; ret[2] = sector; ret[3] = 1u << BLOCK_MEDIA_SHIFT | (&drive == drives ? static_cast<uint32_t>(BLOCK_FLAG_SLOW) : 0); status = OS_OK; break;  // первый назвался медленным: так проверяется системный кэш
        case BLOCK_READ: status = at + r.out_size > room ? static_cast<int>(OS_E_BAD_VALUE) : transfer(drive, r.token, static_cast<uint32_t>(at), r.out_size, false); break;
        case BLOCK_WRITE: status = at + r.in_size > room ? static_cast<int>(OS_E_BAD_VALUE) : transfer(drive, r.token, static_cast<uint32_t>(at), r.in_size, true); break;
        case BLOCK_SYNC: status = OS_OK; break;
      }
    }
    os_reply(r.token, status < 0 ? status : OS_OK, ret, nullptr, 0);
  }
}
