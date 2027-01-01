// Драйвер: линия LINK к ПЛИС Tang. Что он умеет — в abi/tang.h.
//
// Это QSPI, ведущая — ESP. Обмен: команда 8 бит по одной линии (01 — запись, 02 — чтение), адрес 32 бита по четырём, для чтения —
// 8 тактов разворота, дальше слова по 32 бита, старшим байтом вперёд. Ведомый — fb_link.sv, один у всех ядер VDAC4.
//
// Ответ Tang идёт с задержкой: матрица GPIO, выход ПЛИС, дорожки. На высокой частоте она больше полутакта, и ESP видит тетраду,
// выданную тактом раньше. Тогда ждут на один-два такта дольше: сколько — подбирает служба, проверяя линию.
#include "tang.h"
#include "os_driver.h"
#include "queue.hpp"
#include <cstring>
#include "driver/gpio.h"
#include "driver/spi_master.h"
#include "esp_heap_caps.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"

namespace {

constexpr uint8_t write_command = 0x01, read_command = 0x02;
constexpr int turnaround = 8;                     // DUMMY в fb_link.sv
constexpr uint32_t burst = 256;                   // слов в одном обмене записи: окно очереди ядра ОС шириной 1 КБ
constexpr uint32_t longest = TANG_READ_WORDS > burst ? TANG_READ_WORDS : burst;

spi_host_device_t host;
constexpr int wires = 7;
gpio_num_t pins[wires];                           // CS, такт, IO0…IO3, прерывание
bool bus;                                         // выводы у контроллера
spi_device_handle_t line;
int extra;                                        // лишние такты разворота
SemaphoreHandle_t busy;
uint32_t owner;
uint32_t *sending, *receiving;                    // внутренняя память: до неё дотягивается DMA

void drop() {
  if (line) spi_bus_remove_device(line);
  line = nullptr;
}

// ---- Провода ----
// Проверяются, пока по ним ничего не идёт, одними внутренними подтяжками ESP (45 кОм): сама она ничего не ведёт. Каждую линию
// подтягивают, отпускают и читают. По ту сторону каждую линию что-то держит, хоть и слабо:
//   CS         — R10 на плате VDAC4, к 3,3 В;
//   прерывание — 10 кОм на модуле Tang, к его 3,3 В (это DAT1 её карты SD), ПЛИС его не ведёт;
//   остальные  — подтяжки самой ПЛИС: такт вниз, данные вверх, а пока она без ядра — все вверх.
// Поэтому отпущенная линия за микросекунды возвращается к своему уровню. А вывод без контакта — это несколько пикофарад, и он ещё
// долго помнит, куда его тянули последним.

// Уровни линий, разрядами, через 50 мкс после того, как их отпустили.
uint32_t released(gpio_pull_mode_t pull) {
  for (const gpio_num_t pin : pins) gpio_set_pull_mode(pin, pull);
  vTaskDelay(2);
  for (const gpio_num_t pin : pins) gpio_set_pull_mode(pin, GPIO_FLOATING);
  for (const int64_t start = esp_timer_get_time(); esp_timer_get_time() - start < 50;) {}
  uint32_t levels = 0;
  for (int i = 0; i < wires; ++i) levels |= static_cast<uint32_t>(gpio_get_level(pins[i])) << i;
  return levels;
}
// torn — линии без контакта. Ответ — есть ли у Tang питание: у обесточенной линия прерывания через те же 10 кОм лежит на нуле.
bool powered(uint32_t& torn) {
  drop();
  if (bus) spi_bus_free(host);
  bus = false;
  for (const gpio_num_t pin : pins) gpio_set_direction(pin, GPIO_MODE_INPUT);
  const uint32_t high = released(GPIO_PULLUP_ONLY), low = released(GPIO_PULLDOWN_ONLY);
  for (int i = 0; i < wires; ++i) gpio_set_pull_mode(pins[i], i == 1 ? GPIO_PULLDOWN_ONLY : GPIO_PULLUP_ONLY);  // такт в покое — ноль
  torn = high & ~low;
  return low >> (wires - 1) & 1;
}
bool attach() {                                   // отдать выводы контроллеру
  if (bus) return true;
  spi_bus_config_t config = {};
  config.sclk_io_num = pins[1];
  config.data0_io_num = pins[2]; config.data1_io_num = pins[3]; config.data2_io_num = pins[4]; config.data3_io_num = pins[5];
  config.data4_io_num = config.data5_io_num = config.data6_io_num = config.data7_io_num = -1;
  config.max_transfer_sz = longest * 4;
  config.flags = SPICOMMON_BUSFLAG_MASTER | SPICOMMON_BUSFLAG_QUAD;
  return bus = spi_bus_initialize(host, &config, SPI_DMA_CH_AUTO) == ESP_OK;
}

// ---- Обмен ----

int clock(uint32_t hz, uint32_t more, uint32_t& real) {
  if (hz < 100'000 || hz > 40'000'000 || more > 2) return OS_E_BAD_VALUE;
  drop();
  if (!attach()) return OS_E_IO;
  spi_device_interface_config_t device = {};
  device.command_bits = 8;
  device.address_bits = 32;
  device.clock_speed_hz = static_cast<int>(hz);
  device.spics_io_num = pins[0];
  device.queue_size = 1;
  device.flags = SPI_DEVICE_HALFDUPLEX | SPI_DEVICE_NO_DUMMY;  // такты разворота считаем сами
  if (spi_bus_add_device(host, &device, &line) != ESP_OK) { line = nullptr; return OS_E_IO; }
  extra = static_cast<int>(more);
  real = hz;
  return OS_OK;
}

int read(uint32_t address, uint32_t words) {
  spi_transaction_ext_t work = {};
  work.base.flags = SPI_TRANS_MODE_QIO | SPI_TRANS_MULTILINE_ADDR | SPI_TRANS_VARIABLE_DUMMY;
  work.base.cmd = read_command;
  work.base.addr = address;
  work.base.rxlength = words * 32;
  work.base.rx_buffer = receiving;
  work.dummy_bits = static_cast<uint8_t>(turnaround + extra);
  if (spi_device_polling_transmit(line, &work.base) != ESP_OK) return OS_E_IO;
  for (uint32_t i = 0; i < words; ++i) receiving[i] = __builtin_bswap32(receiving[i]);
  return OS_OK;
}

int write(uint32_t address, uint32_t words) {      // слова уже в sending
  for (uint32_t i = 0; i < words; ++i) sending[i] = __builtin_bswap32(sending[i]);
  spi_transaction_ext_t work = {};
  work.base.flags = SPI_TRANS_MODE_QIO | SPI_TRANS_MULTILINE_ADDR | SPI_TRANS_VARIABLE_DUMMY;
  work.base.cmd = write_command;
  work.base.addr = address;
  work.base.length = words * 32;
  work.base.tx_buffer = sending;
  return spi_device_polling_transmit(line, &work.base) == ESP_OK ? OS_OK : OS_E_IO;
}

int serve(const os_request* request, os_driver_call* call) {
  const uint32_t in = request->in_size, out = request->out_size;
  if (request->code == TANG_POWERED) {
    uint32_t torn = 0, numbers[2] = {};
    const bool power = powered(torn);
    for (int i = 0; i < wires; ++i) numbers[i / 4] |= static_cast<uint32_t>(pins[i]) << i % 4 * 8;
    os_driver_result(call, power, torn, numbers[0], numbers[1]);
    return OS_OK;
  }
  if (request->code == TANG_CLOCK) {
    uint32_t real = 0;
    const int status = clock(request->arg[0], request->arg[1], real);
    os_driver_result(call, real, 0, 0, 0);
    return status;
  }
  if (!line) return OS_E_ABSENT;                    // сначала TANG_CLOCK
  if (request->arg[0] % 4) return OS_E_BAD_VALUE;
  if (request->code == TANG_QUEUE) {
    if (__atomic_load_n(&owner, __ATOMIC_ACQUIRE) != request->client) return OS_E_DENIED;
    if (!in || in % 4 || in > TANG_WRITE_WORDS * 4) return OS_E_BAD_VALUE;
    unsigned done;
    const int status = gpu::send(in / 4, done, [](uint32_t& version, uint32_t& gray) -> int {
      const int result = read(TANG_ID, 5);
      if (result != OS_OK) return result;
      version = receiving[1];
      gray = receiving[4];
      return OS_OK;
    }, [call](unsigned offset, unsigned count) -> int {
      const int got = os_driver_fetch(call, 4 * offset, sending, 4 * count);
      if (got < 0) return got;
      if (unsigned(got) != 4 * count) return OS_E_IO;
      return write(0x40000, count);
    });
    if (status == OS_OK) os_driver_result(call, done, 0, 0, 0);
    return status;
  }
  if (request->code == TANG_READ) {
    if (!out || out % 4 || out > TANG_READ_WORDS * 4) return OS_E_BAD_VALUE;
    const int status = read(request->arg[0], out / 4);
    if (status != OS_OK) return status;
    const int stored = os_driver_store(call, 0, receiving, out);
    return stored < 0 ? stored : OS_OK;
  }
  if (request->code == TANG_WRITE) {
    if (!in || in % 4 || in > TANG_WRITE_WORDS * 4) return OS_E_BAD_VALUE;
    for (uint32_t done = 0; done < in; done += burst * 4) {
      const uint32_t part = in - done < burst * 4 ? in - done : burst * 4;
      const int fetched = os_driver_fetch(call, done, sending, part);
      if (fetched < 0) return fetched;
      const int status = write(request->arg[0] + (request->arg[1] ? done : 0), part / 4);
      if (status != OS_OK) return status;
    }
    return OS_OK;
  }
  return OS_E_NO_OPERATION;
}

int handle(void*, const os_request* request, os_driver_call* call) {
  if (request->code == OS_CODE_DISCONNECT) {
    uint32_t mine = request->client;
    __atomic_compare_exchange_n(&owner, &mine, 0, false, __ATOMIC_ACQ_REL, __ATOMIC_RELAXED);
    return OS_OK;
  }
  if (request->kind == OS_KIND_PROGRAM) return OS_E_DENIED;
  if (request->code == TANG_POWERED || request->code == TANG_CLOCK) {  // настраивает линию один, а пользуются ею все
    uint32_t nobody = 0;
    if (!__atomic_compare_exchange_n(&owner, &nobody, request->client, false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE) && nobody != request->client) return OS_E_DENIED;
  }
  xSemaphoreTake(busy, portMAX_DELAY);
  const int status = serve(request, call);
  xSemaphoreGive(busy);
  return status;
}

}  // namespace

extern "C" int driver_start() {
  static constexpr const char* names[wires] = {"tang.cs", "tang.sck", "tang.io0", "tang.io1", "tang.io2", "tang.io3", "tang.irq"};
  for (int i = 0; i < wires; ++i) {
    const int pin = os_driver_board(names[i]);
    if (pin < 0) return OS_E_NOT_FOUND;            // на этой плате Tang не подключена
    pins[i] = static_cast<gpio_num_t>(pin);
  }
  host = os_driver_board("evo.spi") == 3 ? SPI2_HOST : SPI3_HOST;  // контроллеров два, один занят связью с Evo
  busy = xSemaphoreCreateMutex();
  sending = static_cast<uint32_t*>(heap_caps_aligned_alloc(64, burst * 4, MALLOC_CAP_INTERNAL | MALLOC_CAP_DMA));
  receiving = static_cast<uint32_t*>(heap_caps_aligned_alloc(64, TANG_READ_WORDS * 4, MALLOC_CAP_INTERNAL | MALLOC_CAP_DMA));
  if (!busy || !sending || !receiving) return OS_E_NO_MEMORY;
  if (!attach()) return OS_E_IO;
  return os_driver_provide("tang.link", handle, nullptr);
}
