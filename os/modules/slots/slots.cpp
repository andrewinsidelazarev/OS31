// Драйвер: две копии ОС во flash (abi/slots.h).
//
// Работает копия app0 + mods0 или app1 + mods1. Другую драйвер стирает и пишет, а запускать её велит загрузчику.
#include <cstring>
#include "slots.h"
#include "os_driver.h"
#include "esp_heap_caps.h"
#include "esp_ota_ops.h"
#include "esp_partition.h"
#include "esp_system.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"

namespace {

constexpr uint32_t sector = 4096, block = 65536;   // целый блок flash стирает быстрее, чем 16 секторов по одному
struct Copy { const esp_partition_t* part[2]; };   // SLOTS_MODULES и SLOTS_KERNEL
Copy running, other;
SemaphoreHandle_t busy;
uint8_t* buffer;                                   // во внутренней памяти: пока flash пишет, PSRAM ей может быть недоступна
// Начало ядра ложится во flash последним, в SLOTS_SWITCH: без него загрузчик копию не запустит. До тех пор оно здесь.
uint8_t* head;
uint32_t head_size, written[2];                    // written — сколько уже записано
bool prepared;

// Сделать дело на стеке во внутренней памяти. Код драйвера работает на стеке того потока, который его вызвал, а этот стек
// лежит в PSRAM. Функции esp_ota_... меняют отображение flash и на это время останавливают кэш: PSRAM тогда не видна.
SemaphoreHandle_t finished;
int inside(int (*action)()) {
  struct Errand { int (*action)(); int result; } errand = {action, OS_E_IO};
  const auto work = [](void* argument) {
    Errand& mine = *static_cast<Errand*>(argument);
    mine.result = mine.action();
    xSemaphoreGive(finished);
    vTaskSuspend(nullptr);
  };
  // Удаляем задачу сами. Если бы она удалила себя, память вернула бы фоновая задача FreeRTOS, а до неё очередь доходит, только
  // когда ни одной программе не нужен процессор.
  TaskHandle_t task;
  if (xTaskCreatePinnedToCore(work, "slots", 6144, &errand, 10, &task, tskNO_AFFINITY) != pdPASS) return OS_E_NO_MEMORY;
  xSemaphoreTake(finished, portMAX_DELAY);
  while (eTaskGetState(task) != eSuspended) vTaskDelay(1);
  vTaskDelete(task);
  return errand.result;
}

const esp_partition_t* find(const char* label) { return esp_partition_find_first(ESP_PARTITION_TYPE_ANY, ESP_PARTITION_SUBTYPE_ANY, label); }

const esp_partition_t* asked;                      // о какой копии узнаём
esp_ota_img_states_t state_of_asked;

int info(const Copy& copy, os_driver_call* call) {
  slots_info out = {};
  os_pack pack;
  uint8_t first = 0;
  out.room[SLOTS_MODULES] = copy.part[SLOTS_MODULES]->size;
  out.room[SLOTS_KERNEL] = copy.part[SLOTS_KERNEL]->size;
  switch (esp_reset_reason()) {
    case ESP_RST_SW: out.reset = SLOTS_RESET_ASKED; break;
    case ESP_RST_PANIC: case ESP_RST_CPU_LOCKUP: out.reset = SLOTS_RESET_CRASH; break;
    case ESP_RST_INT_WDT: case ESP_RST_TASK_WDT: case ESP_RST_WDT: out.reset = SLOTS_RESET_HANG; break;
    default: out.reset = SLOTS_RESET_POWER;
  }
  if (esp_partition_read(copy.part[SLOTS_KERNEL], 0, &first, 1) != ESP_OK || esp_partition_read(copy.part[SLOTS_MODULES], 0, &pack, sizeof pack) != ESP_OK) return OS_E_IO;
  if (first == 0xE9 /* с этого байта начинается любой образ ESP */ && !memcmp(pack.magic, OS_PACK_MAGIC, sizeof pack.magic)) {
    memcpy(out.version, pack.version, sizeof out.version - 1);
    out.build = pack.build;
    asked = copy.part[SLOTS_KERNEL];
    const int status = inside([] {
      if (esp_ota_get_state_partition(asked, &state_of_asked) != ESP_OK) state_of_asked = ESP_OTA_IMG_UNDEFINED;  // записи может и не быть: копию прошили по кабелю
      return int(OS_OK);
    });
    if (status < 0) return status;
    const esp_ota_img_states_t state = state_of_asked;
    out.state = state == ESP_OTA_IMG_PENDING_VERIFY ? SLOTS_TRIAL : state == ESP_OTA_IMG_INVALID || state == ESP_OTA_IMG_ABORTED ? SLOTS_REFUSED : SLOTS_GOOD;
  }
  const int stored = os_driver_store(call, 0, &out, sizeof out);
  return stored < 0 ? stored : OS_OK;
}

int prepare() {
  prepared = false;
  // Без первого сектора ядра копия не запустится: пусть пропадает питание, полузаписанная ОС работать не начнёт.
  if (esp_partition_erase_range(other.part[SLOTS_KERNEL], 0, sector) != ESP_OK) return OS_E_IO;
  written[0] = written[1] = head_size = 0;
  prepared = true;
  return OS_OK;
}

int write(uint32_t which, uint32_t at, uint32_t size, os_driver_call* call) {
  if (which > SLOTS_KERNEL || !size) return OS_E_BAD_VALUE;
  const esp_partition_t* const part = other.part[which];
  if (!prepared || at != written[which] || at % sector) return OS_E_BAD_VALUE;
  if (size > part->size - at) return OS_E_TOO_BIG;
  for (uint32_t done = 0; done < size; ) {
    const uint32_t piece = size - done < sector ? size - done : sector, place = at + done;
    if (place % block == 0 && esp_partition_erase_range(part, place, part->size - place < block ? part->size - place : block) != ESP_OK) return OS_E_IO;
    const int fetched = os_driver_fetch(call, done, buffer, piece);
    if (fetched < 0) return fetched;
    if (which == SLOTS_KERNEL && !place) {
      memcpy(head, buffer, piece);
      head_size = piece;
    } else if (esp_partition_write(part, place, buffer, piece) != ESP_OK) {
      return OS_E_IO;
    }
    done += piece;
    written[which] = at + done;
  }
  return OS_OK;
}

int read(uint32_t which, uint32_t at, uint32_t size, os_driver_call* call) {
  if (which > SLOTS_KERNEL || at > other.part[which]->size || size > other.part[which]->size - at) return OS_E_BAD_VALUE;
  for (uint32_t done = 0; done < size; ) {
    const uint32_t place = at + done, left = sector - place % sector, piece = size - done < left ? size - done : left;
    const uint8_t* from = buffer;
    if (which == SLOTS_KERNEL && place < head_size) from = head + place;
    else if (esp_partition_read(other.part[which], place, buffer, piece) != ESP_OK) return OS_E_IO;
    const int stored = os_driver_store(call, done, from, piece);
    if (stored < 0) return stored;
    done += piece;
  }
  return OS_OK;
}

int change() {
  if (head_size) {
    if (esp_partition_write(other.part[SLOTS_KERNEL], 0, head, head_size) != ESP_OK) return OS_E_IO;
    head_size = 0;
  }
  prepared = false;
  // Ядро ESP-IDF проверяет сама: заголовок, все куски и SHA-256 в конце образа.
  return inside([] {
    const esp_err_t error = esp_ota_set_boot_partition(other.part[SLOTS_KERNEL]);
    return int(error == ESP_OK ? OS_OK : error == ESP_ERR_OTA_VALIDATE_FAILED ? OS_E_BAD_MODULE : OS_E_IO);
  });
}

int handle(void*, const os_request* request, os_driver_call* call) {
  if (request->code == OS_CODE_DISCONNECT) return OS_OK;
  if (request->kind == OS_KIND_PROGRAM) return OS_E_DENIED;
  int result = OS_E_NO_OPERATION;
  xSemaphoreTake(busy, portMAX_DELAY);
  switch (request->code) {
    case SLOTS_INFO: result = request->arg[0] > 1 || request->out_size < sizeof(slots_info) ? static_cast<int>(OS_E_BAD_VALUE) : info(request->arg[0] ? other : running, call); break;
    case SLOTS_PREPARE: result = prepare(); break;
    case SLOTS_WRITE: result = write(request->arg[0], request->arg[1], request->in_size, call); break;
    case SLOTS_READ: result = read(request->arg[0], request->arg[1], request->out_size, call); break;
    case SLOTS_SWITCH: result = change(); break;
    case SLOTS_KEEP:
      result = inside([] { return int(esp_ota_mark_app_valid_cancel_rollback() == ESP_OK ? OS_OK : OS_E_IO); });
      if (result == OS_OK) os_driver_trial_end();
      break;
    case SLOTS_RESTART: result = inside([] { esp_restart(); return int(OS_OK); }); break;
  }
  xSemaphoreGive(busy);
  return result;
}

}  // namespace

extern "C" int driver_start() {
  const esp_partition_t* const now = esp_ota_get_running_partition();
  const bool second = now && now->subtype == ESP_PARTITION_SUBTYPE_APP_OTA_1;
  running = {{find(second ? "mods1" : "mods0"), find(second ? "app1" : "app0")}};
  other = {{find(second ? "mods0" : "mods1"), find(second ? "app0" : "app1")}};
  if (!running.part[0] || !running.part[1] || !other.part[0] || !other.part[1]) return OS_E_NOT_FOUND;
  busy = xSemaphoreCreateMutex();
  finished = xSemaphoreCreateBinary();
  buffer = static_cast<uint8_t*>(heap_caps_malloc(sector, MALLOC_CAP_INTERNAL | MALLOC_CAP_DMA));
  head = static_cast<uint8_t*>(heap_caps_malloc(sector, MALLOC_CAP_INTERNAL | MALLOC_CAP_DMA));
  if (!busy || !finished || !buffer || !head) return OS_E_NO_MEMORY;
  return os_driver_provide("slots", handle, nullptr);
}
