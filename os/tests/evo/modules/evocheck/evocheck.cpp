// Программа для проверки служб Evo на плате. Компьютер Evo — в эмуляторе на ПК (evobridge), и что должно получиться,
// знает evoboard.py: он смотрит на диск, порты звука и строки этого журнала.
#include <cstdio>
#include <initializer_list>
#include "block.h"
#include "clock.h"
#include "evo.h"
#include "evo_sound.h"
#include "files.h"
#include "input.h"
#include "os.h"
#include "programs.h"
#include "settings.h"
#include "wc.h"

static int good, bad;
static void check(bool ok, const char* what, long got = 0) {
  ++(ok ? good : bad);
  if (ok) os_print(OS_LOG_INFO, "OK      %s", what);
  else os_print(OS_LOG_ERROR, "ОШИБКА  %s (получено %ld)", what, got);
}
struct Service {
  int handle;
  os_call last = {};
  explicit Service(const char* name) : handle(os_open(name)) {}
  int operator()(uint32_t code, uint32_t a0 = 0, uint32_t a1 = 0, uint32_t a2 = 0, const void* in = nullptr, uint32_t in_size = 0, void* out = nullptr,
                 uint32_t out_size = 0, int pass = 0) {
    last = {};
    last.code = code;
    last.arg[0] = a0; last.arg[1] = a1; last.arg[2] = a2;
    last.in = in; last.in_size = in_size; last.out = out; last.out_size = out_size;
    last.pass = pass;
    last.timeout_ms = 60000;
    return os_do_call(handle, &last);
  }
};

constexpr uint32_t part = 64;                        // секторов за вызов
static uint32_t sectors[part * 128], copy[part * 128];
static void pattern(uint32_t* to, uint32_t sector, uint32_t count, uint32_t seed) {
  for (uint32_t s = 0; s < count; ++s)
    for (uint32_t k = 0; k < 128; ++k) *to++ = (sector + s) * 0x9E3779B1u + k * 0x85EBCA6Bu + seed;
}
static uint32_t ms() { return static_cast<uint32_t>(os_clock_us() / 1000); }

static void disk(const char* interface, uint32_t base) {
  Service block(interface);
  char name[64] = {};
  int status = block(BLOCK_INFO, 0, 0, 0, nullptr, 0, name, sizeof name - 1);
  check(status == OS_OK, "диск отвечает", status);
  os_print(OS_LOG_INFO, "диск %s: %s, блоков %lu по %lu, признаки %lu", interface, name, block.last.ret[1], block.last.ret[0], block.last.ret[3]);
  uint32_t start = ms();
  status = block(BLOCK_READ, base, 0, 0, nullptr, 0, copy, sizeof copy);
  pattern(sectors, base, part, 0);
  check(status == OS_OK && !memcmp(sectors, copy, sizeof copy), "прочитано то, что на диске", status);
  os_print(OS_LOG_INFO, "чтение: %u КБ за %lu мс", static_cast<unsigned>(sizeof copy / 1024), ms() - start);
  memset(copy, 0, sizeof copy);
  status = block(BLOCK_READ, base + 3, 100, 0, nullptr, 0, copy, 1000);
  check(status == OS_OK && !memcmp(sectors + 3 * 128 + 25, copy, 1000), "чтение с середины блока", status);

  pattern(sectors, base + 1000, part, 7);
  start = ms();
  status = block(BLOCK_WRITE, base + 1000, 0, 0, sectors, sizeof sectors);
  if (status == OS_OK) status = block(BLOCK_SYNC);
  check(status == OS_OK, "запись", status);
  os_print(OS_LOG_INFO, "запись: %u КБ за %lu мс", static_cast<unsigned>(sizeof sectors / 1024), ms() - start);
  status = block(BLOCK_READ, base + 1000, 0, 0, nullptr, 0, copy, sizeof copy);
  check(status == OS_OK && !memcmp(sectors, copy, sizeof copy), "записанное прочитано обратно", status);
  os_close(block.handle);
}

// Файлы на томе Evo. Том сделал ПК, он же потом проверит всё, что мы на нём оставили.
constexpr uint32_t file_parts = 4;                   // «Большой файл.bin» — столько кусков по sizeof sectors
static void volume(Service& files, const char* root) {
  char path[96], other[192];
  int status = OS_E_NOT_FOUND;
  const uint32_t begin = ms();
  while ((status = files(FILES_CHECK, 0, 0, 0, root, strlen(root))) == OS_E_NOT_FOUND && ms() - begin < 10000) os_sleep_ms(50);
  check(status == OS_OK, "том Evo подключён", status);
  files_volume v = {};
  for (uint32_t i = 0; files(FILES_VOLUME, i, 0, 0, nullptr, 0, &v, sizeof v) == OS_OK && strcmp(v.name, root + 1); ++i) {}
  os_print(OS_LOG_INFO, "том %s: система %lu, %lu КБ, метка «%s», диск «%s»", root, v.system, v.kbytes, v.label, v.device);

  snprintf(path, sizeof path, "%s/Проверка/Большой файл.bin", root);
  status = files(FILES_OPEN, FILES_FOR_READ, 0, 0, path, strlen(path));
  uint32_t number = files.last.ret[0];
  check(status == OS_OK && files.last.ret[1] == file_parts * sizeof sectors, "файл открыт", status);
  uint32_t start = ms();
  int wrong = 0;
  for (uint32_t p = 0; p < file_parts; ++p) {
    if (files(FILES_READ, number, p * sizeof sectors, 0, nullptr, 0, copy, sizeof copy) < 0) ++wrong;
    pattern(sectors, p * part, part, 3);
    if (memcmp(sectors, copy, sizeof copy)) ++wrong;
  }
  check(!wrong, "файл прочитан верно", wrong);
  os_print(OS_LOG_INFO, "чтение файла: %u КБ за %lu мс", static_cast<unsigned>(file_parts * sizeof sectors / 1024), ms() - start);
  files(FILES_CLOSE, number);

  snprintf(path, sizeof path, "%s/Новая папка", root);
  status = files(FILES_FOLDER, 0, 0, 0, path, strlen(path));
  check(status == OS_OK, "папка создана", status);
  snprintf(path, sizeof path, "%s/Новая папка/Черновик.bin", root);
  start = ms();
  wrong = files(FILES_OPEN, FILES_FOR_WRITE | FILES_NEW, 0, 0, path, strlen(path)) < 0;
  number = files.last.ret[0];
  for (uint32_t p = 0; p < 2; ++p) {
    pattern(sectors, p * part, part, 5);
    if (files(FILES_WRITE, number, p * sizeof sectors, 0, sectors, sizeof sectors) < 0) ++wrong;
  }
  if (files(FILES_CLOSE, number) < 0) ++wrong;
  check(!wrong, "файл записан", wrong);
  os_print(OS_LOG_INFO, "запись файла: %u КБ за %lu мс", static_cast<unsigned>(2 * sizeof sectors / 1024), ms() - start);
  const int size = snprintf(other, sizeof other, "%s", path) + 1;
  const int more = snprintf(other + size, sizeof other - size, "%s/Новая папка/Готово.bin", root);
  status = files(FILES_RENAME, 0, 0, 0, other, size + more);
  check(status == OS_OK, "файл переименован", status);
  snprintf(path, sizeof path, "%s/Проверка/Лишний.txt", root);
  status = files(FILES_REMOVE, 0, 0, 0, path, strlen(path));
  check(status == OS_OK, "файл удалён", status);
  status = files(FILES_FLUSH, 0, 0, 0, root, strlen(root));
  check(status == OS_OK, "всё записанное — на диске", status);
}

// Приложение с карты Evo: его собрал tools/app.ps1. Запустить по пути, потом — по ссылке; код завершения — который раз запущено.
static void application(Service& files) {
  Service programs("programs");
  static const char link[] = "/evo/Ссылка\0GAMES/Test app.app";
  int status = files(FILES_LINK, 0, 0, 0, link, sizeof link - 1);
  check(status == OS_OK, "ссылка создана", status);
  for (const char* path : {"/evo/GAMES/Test app.app", "/evo/Ссылка"}) {
    const uint32_t start = ms();
    status = programs(PROGRAMS_START, 0, 0, 0, path, strlen(path));
    const uint32_t ready = ms() - start;
    if (status >= 0) status = programs(PROGRAMS_WAIT, programs.last.ret[0]);
    static int runs;
    check(status == OS_OK && programs.last.ret[0] == OS_EXIT_NORMAL && programs.last.ret[1] == static_cast<uint32_t>(++runs), "приложение с карты Evo отработало", status < 0 ? status : programs.last.ret[1]);
    os_print(OS_LOG_INFO, "запуск %s: %lu мс", path, ready);
  }
}

// Отдать Evo Wild Commander: его файл лежит в /evo/wc/boot.$C. Перед этим — файл, который не закрыли.
static void commander(Service& evo, Service& files) {
  static const char text[] = "/evo/Не закрыт.txt";
  files(FILES_OPEN, FILES_FOR_WRITE | FILES_NEW, 0, 0, text, sizeof text - 1);
  const uint32_t number = files.last.ret[0];
  int status = files(FILES_WRITE, number, 0, 0, text, sizeof text - 1);
  check(status == OS_OK, "файл записан и не закрыт", status);
  Service wc("wc");
  os_print(OS_LOG_INFO, "=== WC");                    // тут ПК ставит точку останова на первую команду WC
  const uint32_t start = ms();
  status = wc(WC_RUN);
  check(status == OS_OK, "WC запущен", status);
  os_print(OS_LOG_INFO, "запуск WC: %lu мс, итог Evo %lu", ms() - start, wc.last.ret[0]);
  evo(EVO_STATE);
  check(!evo.last.ret[0], "сеанс с Evo закончился", evo.last.ret[0]);
  status = files(FILES_READ, number, 0, 0, nullptr, 0, copy, 10);
  check(status == OS_E_NO_MEDIA || status == OS_E_BAD_VALUE, "файлы на дисках Evo больше не работают", status);
  files(FILES_CLOSE, number);
  files_volume v = {};
  for (int i = 0; i < 100 && (status = files(FILES_VOLUME, 1, 0, 0, nullptr, 0, &v, sizeof v)) == OS_OK; ++i) os_sleep_ms(20);
  check(status == OS_E_NOT_FOUND, "томов Evo больше нет", status);
  status = wc(WC_RUN);
  check(status == OS_E_NO_MEDIA, "второй раз запускать некому", status);
}

// Бросить пятьсот вызовов, не дождавшись ответа. Места в таблицах службы они занимать не должны: вызов после них отвечает как обычно.
static void abandon(uint32_t session) {
  const int evo = os_open("evo");
  int wrong = 0;
  static uint8_t room[4096];
  for (int i = 0; i < 500; ++i) {
    os_call c = {};
    c.code = i % 2 ? EVO_INPUT : EVO_READ;
    if (i % 2 == 0) { c.arg[0] = EVO_SD; c.arg[2] = 1; c.arg[3] = session; }
    c.timeout_ms = 1;
    c.out = room; c.out_size = i % 2 ? sizeof room : 512;
    const int status = os_do_call(evo, &c);
    if (status != OS_E_TIMEOUT && status != OS_OK) ++wrong;
  }
  check(wrong < 250, "вызовы брошены", wrong);     // чтение с диска своей долей очереди ограничено: лишним — отказ
  os_sleep_ms(500);
  os_call c = {};
  c.code = EVO_INPUT; c.out = room; c.out_size = sizeof room; c.timeout_ms = 200;
  int status = os_do_call(evo, &c);
  check(status == OS_E_TIMEOUT || status == OS_OK, "после брошенных вызовов ввода ждать можно", status);
  c = {};
  c.code = EVO_READ; c.arg[0] = EVO_SD; c.arg[2] = 1; c.arg[3] = session; c.out = room; c.out_size = 512; c.timeout_ms = 5000;
  status = os_do_call(evo, &c);
  check(status == OS_OK, "и диск читается", status);
  os_close(evo);
}

static void input(uint32_t seconds) {
  Service service("input");
  const int port = os_port();
  int status = service(INPUT_LISTEN, 0, 0, 0, nullptr, 0, nullptr, 0, port);
  check(status == OS_OK, "ввод: подписка", status);
  os_print(OS_LOG_INFO, "=== ввод");                  // тут ПК начинает нажимать и двигать
  const uint32_t end = ms() + seconds * 1000;
  int x = 0, y = 0;
  for (bool escape = false; !escape && ms() < end;) {
    os_request event;
    if (os_receive(port, &event, nullptr, 0, 500) < 0) continue;
    const uint32_t* a = event.arg;
    if (event.code == INPUT_EV_KEY) {
      os_print(OS_LOG_INFO, "клавиша %lu %s%s знак %lu", a[1] & INPUT_KEY_CODE, a[1] & INPUT_PRESSED ? "нажата" : "отпущена", a[1] & INPUT_REPEATED ? " повтор" : "", a[2]);
      escape = (a[1] & (INPUT_KEY_CODE | INPUT_PRESSED)) == INPUT_KEY_ESC;
    } else if (event.code == INPUT_EV_MOUSE) {
      x += static_cast<int16_t>(a[1]); y += static_cast<int16_t>(a[1] >> 16);
      os_print(OS_LOG_INFO, "мышь %d %d кнопки %lu", x, y, a[2] >> 16);
    } else if (event.code == INPUT_EV_JOYSTICK) {
      os_print(OS_LOG_INFO, "джойстик %lu", a[1]);
    } else {
      os_print(OS_LOG_INFO, "событие %lu: %lu %lu", event.code, a[0], a[1]);
    }
  }
  char name[INPUT_NAME_SIZE] = {};
  for (uint32_t i = 0; service(INPUT_DEVICES, i, 0, 0, nullptr, 0, name, sizeof name - 1) == OS_OK; ++i) {
    os_print(OS_LOG_INFO, "устройство %lu вид %lu %s", service.last.ret[0], service.last.ret[1], name);
    memset(name, 0, sizeof name);
  }
}

static void clock() {
  Service service("clock");
  service(CLOCK_GET);
  for (int i = 0; i < 100 && !service.last.ret[3]; ++i) { os_sleep_ms(100); service(CLOCK_GET); }
  check(service.last.ret[3] == CLOCK_FROM_EVO, "время взято из часов Evo", service.last.ret[3]);
  os_print(OS_LOG_INFO, "время %lu", service.last.ret[0]);
}

// Песня: в каждом шаге — громкость и тон, чтобы ПК узнал её по записям в порты.
static void sound() {
  Service service("evo.sound");
  int status = service(SOUND_CARDS);
  check(status == OS_OK, "звуковые карты", status);
  os_print(OS_LOG_INFO, "карты %lu, AY %lu, страниц GS %lu", service.last.ret[0], service.last.ret[1], service.last.ret[2]);
  status = service(SOUND_OPEN, EVO_CARD_AY, 50, 1);
  check(status == OS_OK, "музыка открыта", status);
  static sound_item song[151 * 3 + 1];
  sound_item* item = song;
  for (int i = 0; i <= 150; ++i) {
    *item++ = {SOUND_AY0, 0, static_cast<uint8_t>(i), 0};
    *item++ = {SOUND_AY0, 8, static_cast<uint8_t>(i & 15), 0};
    *item++ = {SOUND_WAIT, 1, 0, 0};
  }
  *item++ = {SOUND_END, 0, 0, 0};
  status = service(SOUND_PUT, 0, 0, 0, song, sizeof song);
  check(status == OS_OK, "песня принята", status);
  status = service(SOUND_PLAY);
  check(status == OS_OK, "музыка играет", status);
  const uint32_t start = ms();
  for (service(SOUND_STATE); (service.last.ret[0] & 0xFFFF) == SOUND_IS_PLAYING && ms() - start < 60000; service(SOUND_STATE)) os_sleep_ms(50);
  check(service.last.ret[0] == SOUND_IS_FINISHED, "песня доиграла", service.last.ret[0]);
  os_print(OS_LOG_INFO, "песня: %lu мс, не хватило тиков %lu", ms() - start, service.last.ret[2]);
  service(SOUND_CLOSE);
}

int main() {
  Service evo("evo"), settings("settings"), files("files");
  const uint32_t start = ms();
  do evo(EVO_STATE); while (!evo.last.ret[0] && ms() - start < 60000 && (os_sleep_ms(20), true));
  check(evo.last.ret[0] != 0, "Evo на связи");
  os_print(OS_LOG_INFO, "сеанс %lu, загрузочное устройство %lu, OS.SPG %lx", evo.last.ret[0], evo.last.ret[1], evo.last.ret[2]);
  check(settings(SETTINGS_SET, 0, 0, 0, "evodisk.write\0yes", 17) == OS_OK, "запись на диски разрешена");
  clock();
  disk("block.evo.sd", 500);
  disk("block.evo.nemo1", 500);
  volume(files, "/evo");
  volume(files, "/evo-nemo1");
  application(files);
  abandon(evo.last.ret[0]);
  input(60);
  sound();
  commander(evo, files);
  settings(SETTINGS_REMOVE, 0, 0, 0, "evodisk.write", 13);
  os_print(OS_LOG_INFO, "верно %d, ошибок %d", good, bad);
  os_print(OS_LOG_INFO, "=== DONE");
}
