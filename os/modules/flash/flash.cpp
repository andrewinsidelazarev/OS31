// Драйвер: раздел system во flash платы как блочное устройство block.system.
#include "block.h"
#include "os_driver.h"
#include "esp_heap_caps.h"
#include "esp_partition.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"

namespace {

constexpr uint32_t sector = 4096;  // меньше flash не стирает
const esp_partition_t* partition;
SemaphoreHandle_t busy;
uint8_t* buffer;  // во внутренней памяти: пока flash пишет, PSRAM ей может быть недоступна

int read(uint32_t at, uint32_t size, os_driver_call* call) {
  for (uint32_t done = 0; done < size; ) {
    const uint32_t part = size - done < sector ? size - done : sector;
    if (esp_partition_read(partition, at + done, buffer, part) != ESP_OK) return OS_E_IO;
    const int stored = os_driver_store(call, done, buffer, part);
    if (stored < 0) return stored;
    done += part;
  }
  return OS_OK;
}

int write(uint32_t at, uint32_t size, os_driver_call* call) {
  for (uint32_t done = 0; done < size; ) {
    const uint32_t part = size - done < sector ? size - done : sector;
    const int fetched = os_driver_fetch(call, done, buffer, part);
    if (fetched < 0) return fetched;
    if (esp_partition_write(partition, at + done, buffer, part) != ESP_OK) return OS_E_IO;
    done += part;
  }
  return OS_OK;
}

int handle(void*, const os_request* request, os_driver_call* call) {
  const uint32_t count = partition->size / sector, block = request->arg[0], offset = request->arg[1];
  const uint32_t at = block * sector + offset;
  const bool inside = block < count && offset < sector;
  int result = OS_E_NO_OPERATION;
  switch (request->code) {
    case OS_CODE_DISCONNECT: return OS_OK;  // состояния клиентов здесь нет
    case BLOCK_INFO: os_driver_result(call, sector, count, 1, BLOCK_FLAG_ERASE); return OS_OK;
    case BLOCK_SYNC: return OS_OK;          // запись заканчивается раньше ответа
    case BLOCK_READ: if (!inside || request->out_size > partition->size - at) return OS_E_BAD_VALUE; break;
    case BLOCK_WRITE: if (!inside || request->in_size > partition->size - at) return OS_E_BAD_VALUE; break;
    case BLOCK_ERASE: if (block >= count || !offset || offset > count - block) return OS_E_BAD_VALUE; break;
    default: return result;
  }
  xSemaphoreTake(busy, portMAX_DELAY);  // клиенты могут прийти из разных потоков, а буфер один
  if (request->code == BLOCK_READ) result = read(at, request->out_size, call);
  else if (request->code == BLOCK_WRITE) result = write(at, request->in_size, call);
  else result = esp_partition_erase_range(partition, block * sector, offset * sector) == ESP_OK ? OS_OK : OS_E_IO;
  xSemaphoreGive(busy);
  return result;
}

}  // namespace

extern "C" int driver_start() {
  partition = esp_partition_find_first(ESP_PARTITION_TYPE_ANY, ESP_PARTITION_SUBTYPE_ANY, "system");
  if (!partition) return OS_E_NOT_FOUND;
  busy = xSemaphoreCreateMutex();
  buffer = static_cast<uint8_t*>(heap_caps_malloc(sector, MALLOC_CAP_INTERNAL | MALLOC_CAP_DMA));
  if (!busy || !buffer) return OS_E_NO_MEMORY;
  return os_driver_provide("block.system", handle, nullptr);
}
