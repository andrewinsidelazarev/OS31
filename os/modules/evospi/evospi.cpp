// Драйвер: линия SPI от Evo. Что он умеет — в abi/evo_spi.h, а правила обмена — в службе evo.
//
// Контроллер SPI работает ведомым в режиме Slave HD: 64 байта общего буфера и DMA обслуживает железо, поэтому
// Evo никогда не ждёт процессор ESP посреди обмена. Прерывание приходит, когда Evo записала что-нибудь в буфер.
#include "evo_spi.h"
#include "os_driver.h"
#include <cstdio>
#include <cstring>
#include "driver/gpio.h"
#include "driver/spi_slave_hd.h"
#include "esp_heap_caps.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "soc/reg_base.h"
#include "soc/spi_struct.h"

namespace {

spi_host_device_t host;              // SPI2 или SPI3: какой — сказано в описании платы
spi_dev_t* hardware;                 // его регистры
constexpr TickType_t load_time = pdMS_TO_TICKS(20);  // столько контроллер может принимать блок в работу

os_driver_queue* written;            // спит тот, кто ждёт записи Evo в буфер
SemaphoreHandle_t busy;              // защищает всё ниже
SemaphoreHandle_t loaded[2];         // контроллер взял блок (SPI_SLAVE_CHAN_TX) и место под блок (..._RX)
uint8_t* blocks[2];                  // два независимых буфера DMA: отдача из PSRAM, приём во внутреннюю память
constexpr uint32_t dma_size(uint32_t size) { return (size + 63) & ~63u; }
spi_slave_hd_data_t orders[2];       // описание блока драйвер ESP-IDF держит у себя до конца передачи
bool active[2];                      // блок выставлен; приём открыт
uint32_t received, owner;            // сколько принято; чья линия
uint32_t writes, seen, sent, got, rescues;
uint32_t reads, damaged;             // осмотров линии, заставших чтение буфера; заставших команду, которой у Evo нет
uint32_t looks, heard_at;            // счёт осмотров; на каком из них Evo впервые подала голос
bool told;                           // строка об этом в журнале уже есть
uint32_t state;                      // байты с EVO_SPI_STATE: что в них должно быть
bool state_known;

bool IRAM_ATTR on_written(void*, spi_slave_hd_event_t*, int*) {
  __atomic_fetch_add(&writes, 1, __ATOMIC_RELEASE);
  os_driver_queue_wake(written);     // сама попросит переключить задачу
  return true;
}
template <int channel> bool IRAM_ATTR on_loaded(void*, spi_slave_hd_event_t*, int* urgent) {
  BaseType_t woken = pdFALSE;
  xSemaphoreGiveFromISR(loaded[channel], &woken);
  if (woken) *urgent = pdTRUE;
  return true;
}

// Отдать блок (или место под него) контроллеру и дождаться, пока он его возьмёт: только после этого можно
// говорить Evo «читай».
int load(spi_slave_chan_t channel, uint32_t size) {
  if (active[channel]) return OS_E_FULL;
  xSemaphoreTake(loaded[channel], 0);
  orders[channel] = {};
  orders[channel].data = blocks[channel];
  orders[channel].len = size;
  if (spi_slave_hd_queue_trans(host, channel, &orders[channel], load_time) != ESP_OK) return OS_E_IO;
  active[channel] = true;
  return xSemaphoreTake(loaded[channel], load_time) ? OS_OK : OS_E_IO;
}

// Закончила ли Evo с блоком. Чтение она завершает командой 08, запись — командой 07.
bool finished(spi_slave_chan_t channel, TickType_t wait = 0) {
  spi_slave_hd_data_t* done = nullptr;
  if (!active[channel]) return false;
  const esp_err_t status = spi_slave_hd_get_trans_res(host, channel, &done, wait);
  if (status != ESP_OK && status != ESP_ERR_INVALID_STATE) return false;  // INVALID_STATE — DMA не успел: тоже конец
  active[channel] = false;
  if (channel == SPI_SLAVE_CHAN_RX) received = status == ESP_OK && done ? done->trans_len : 0;
  return true;
}

// Помеха на линии может сойти за команду Evo. Две таких команды заглушили бы линию насовсем:
//   «перейти в режим QPI» — дальше контроллер ждёт команд по четырём проводам и не понимает ни одной настоящей;
//   запись поверх слова состояния — по нему Evo узнаёт ESP, а не узнав, ничего больше не посылает.
// Ждать следующей записи Evo нельзя: её не будет. Поэтому линию осматривает таймер. Зовут под замком busy.
constexpr uint64_t look_period = 10000;  // мкс
void rescue() {
  if (hardware->dma_int_raw.slv_en_qpi_int_raw) {
    hardware->dma_int_clr.slv_en_qpi_int_clr = 1;
    hardware->user.qpi_mode = 0;
    ++rescues;
  }
  uint32_t now = 0;
  spi_slave_hd_read_buffer(host, EVO_SPI_STATE, reinterpret_cast<uint8_t*>(&now), sizeof now);
  if (!state_known || now == state) return;
  spi_slave_hd_write_buffer(host, EVO_SPI_STATE, reinterpret_cast<uint8_t*>(&state), sizeof state);
  ++rescues;
}
// Что линия слышит от Evo. Чтение буфера прерывания не даёт: признак копится в регистре, и его забирает осмотр.
// Через три секунды после первого слова Evo — один раз после включения — пора написать об этом в журнал.
constexpr uint32_t tell_after = 3'000'000 / look_period;
bool hear() {
  ++looks;
  if (hardware->dma_int_raw.slv_rd_buf_done_int_raw) { hardware->dma_int_clr.slv_rd_buf_done_int_clr = 1; ++reads; }
  if (hardware->dma_int_raw.slv_cmd_err_int_raw) { hardware->dma_int_clr.slv_cmd_err_int_clr = 1; ++damaged; }
  if (hardware->dma_int_raw.slv_buf_addr_err_int_raw) { hardware->dma_int_clr.slv_buf_addr_err_int_clr = 1; ++damaged; }
  if (told) return false;
  if (!heard_at) {
    if (reads || damaged || __atomic_load_n(&writes, __ATOMIC_ACQUIRE)) heard_at = looks;
    return false;
  }
  return told = looks - heard_at >= tell_after;
}
void look(void*) {
  if (!xSemaphoreTake(busy, 0)) return;  // линией как раз заняты: осмотрим в следующий раз
  rescue();
  const bool tell = hear();
  // Последняя команда Evo, её адрес и число бит данных: целая команда — 01 (запись) или 02 (чтение), адрес до 63.
  const uint32_t command = hardware->slave1.slv_last_command, address = hardware->slave1.slv_last_addr, bits = hardware->slave1.slv_data_bitlen;
  const uint32_t r = reads, d = damaged, s = rescues, w = __atomic_load_n(&writes, __ATOMIC_ACQUIRE);
  xSemaphoreGive(busy);
  if (!tell) return;
  char text[120];
  snprintf(text, sizeof text, "Evo calls: reads %u, writes %u, damaged %u, rescued %u; last command %02X, address %u, %u bits", static_cast<unsigned>(r),
           static_cast<unsigned>(w), static_cast<unsigned>(d), static_cast<unsigned>(s), static_cast<unsigned>(command), static_cast<unsigned>(address), static_cast<unsigned>(bits));
  os_driver_log(OS_LOG_INFO, text);
}

int wait(const os_request* request, os_driver_call* call) {
  for (;;) {
    const uint32_t mark = os_driver_queue_mark(written);
    if (__atomic_load_n(&writes, __ATOMIC_ACQUIRE) != seen) break;
    const int status = os_driver_queue_wait(written, mark, call);
    if (status < 0) return status;
  }
  uint8_t buffer[EVO_SPI_BUFFER];
  xSemaphoreTake(busy, portMAX_DELAY);
  seen = __atomic_load_n(&writes, __ATOMIC_ACQUIRE);  // до чтения: запишет Evo ещё раз — разбудит снова
  rescue();
  spi_slave_hd_read_buffer(host, 0, buffer, sizeof buffer);
  uint32_t ended = 0;
  if (finished(SPI_SLAVE_CHAN_TX)) { ended |= EVO_SPI_SENT; ++sent; }
  if (finished(SPI_SLAVE_CHAN_RX)) { ended |= EVO_SPI_GOT; ++got; }
  os_driver_result(call, ended, received, (active[0] ? EVO_SPI_SENDING : 0) | (active[1] ? EVO_SPI_LISTENING : 0), 0);
  xSemaphoreGive(busy);
  const int stored = os_driver_store(call, 0, buffer, sizeof buffer);
  return stored < 0 ? stored : OS_OK;
}

int put(uint32_t offset, uint32_t size, os_driver_call* call) {
  uint32_t buffer[EVO_SPI_BUFFER / 4] = {};
  if (offset % 4 || offset >= sizeof buffer || !size || size > sizeof buffer - offset) return OS_E_BAD_VALUE;
  const int fetched = os_driver_fetch(call, 0, buffer, size);
  if (fetched < 0) return fetched;
  uint8_t* const bytes = reinterpret_cast<uint8_t*>(buffer);
  if (offset + size == sizeof buffer && offset <= EVO_SPI_STATE) { memcpy(&state, bytes + EVO_SPI_STATE - offset, sizeof state); state_known = true; }
  if (size > 4) spi_slave_hd_write_buffer(host, offset + 4, bytes + 4, size - 4);
  spi_slave_hd_write_buffer(host, offset, bytes, size < 4 ? size : 4);
  return OS_OK;
}

int send(uint32_t size, os_driver_call* call) {
  if (!size || size > EVO_SPI_BLOCK) return OS_E_BAD_VALUE;
  if (active[SPI_SLAVE_CHAN_TX]) return OS_E_FULL;
  const int fetched = os_driver_fetch(call, 0, blocks[SPI_SLAVE_CHAN_TX], size);
  if (fetched < 0) return fetched;
  // Для DMA из PSRAM выравниваем и начало, и длину. Контроллер отдаст ровно
  // столько байтов, сколько тактов даст Evo. За концом блока нет старых данных.
  memset(blocks[SPI_SLAVE_CHAN_TX] + size, 0, dma_size(size) - size);
  return load(SPI_SLAVE_CHAN_TX, dma_size(size));
}

// Поднять признак «пришла команда 08» (чтение кончилось) или «07» (запись кончилась) самим: драйвер ESP-IDF снимет
// блок или закроет приём, как если бы Evo её прислала.
int drop(spi_slave_chan_t channel) {
  if (!active[channel]) return OS_OK;
  if (channel == SPI_SLAVE_CHAN_TX) hardware->dma_int_set.slv_cmd8_int_set = 1;
  else hardware->dma_int_set.slv_cmd7_int_set = 1;
  return finished(channel, pdMS_TO_TICKS(5)) ? OS_OK : OS_E_IO;
}

int handle(void*, const os_request* request, os_driver_call* call) {
  uint32_t nobody = 0;
  if (request->code == OS_CODE_DISCONNECT) {
    uint32_t mine = request->client;
    __atomic_compare_exchange_n(&owner, &mine, 0, false, __ATOMIC_ACQ_REL, __ATOMIC_RELAXED);
    return OS_OK;
  }
  if (request->kind == OS_KIND_PROGRAM) return OS_E_DENIED;
  if (request->code == EVO_SPI_INFO) { os_driver_result(call, writes, sent, got, rescues); return OS_OK; }
  if (!__atomic_compare_exchange_n(&owner, &nobody, request->client, false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE) && nobody != request->client) return OS_E_DENIED;
  if (request->code == EVO_SPI_WAIT) return wait(request, call);
  int status = OS_E_NO_OPERATION;
  xSemaphoreTake(busy, portMAX_DELAY);
  switch (request->code) {
    case EVO_SPI_PUT: status = put(request->arg[0], request->in_size, call); break;
    case EVO_SPI_SEND: status = send(request->in_size, call); break;
    case EVO_SPI_LISTEN: status = request->arg[0] && request->arg[0] <= EVO_SPI_BLOCK ? load(SPI_SLAVE_CHAN_RX, (request->arg[0] + 3) & ~3u) : OS_E_BAD_VALUE; break;
    case EVO_SPI_TAKE: status = os_driver_store(call, 0, blocks[SPI_SLAVE_CHAN_RX], request->out_size < EVO_SPI_BLOCK ? request->out_size : EVO_SPI_BLOCK); break;
    case EVO_SPI_DROP: status = drop(request->arg[0] == EVO_SPI_SENDING ? SPI_SLAVE_CHAN_TX : SPI_SLAVE_CHAN_RX); break;
  }
  xSemaphoreGive(busy);
  return status < 0 ? status : OS_OK;
}

int begin() {
  const int controller = os_driver_board("evo.spi");
  const int cs = os_driver_board("evo.cs"), mosi = os_driver_board("evo.mosi"), sck = os_driver_board("evo.sck"), miso = os_driver_board("evo.miso");
  if (cs < 0 || mosi < 0 || sck < 0 || miso < 0 || controller < 2 || controller > 3) return OS_E_NOT_FOUND;  // на этой плате Evo не подключена
  host = controller == 2 ? SPI2_HOST : SPI3_HOST;
  hardware = reinterpret_cast<spi_dev_t*>(controller == 2 ? DR_REG_GPSPI2_BASE : DR_REG_GPSPI3_BASE);
  written = os_driver_queue_new();
  busy = xSemaphoreCreateMutex();
  if (!written || !busy) return OS_E_NO_MEMORY;
  for (int i = 0; i < 2; ++i) {
    loaded[i] = xSemaphoreCreateBinary();
    // Две полные страницы во внутренней памяти оставили бы ядру меньше 32 КиБ.
    const uint32_t caps = i == SPI_SLAVE_CHAN_TX ? MALLOC_CAP_SPIRAM : MALLOC_CAP_INTERNAL;
    blocks[i] = static_cast<uint8_t*>(heap_caps_aligned_alloc(64, dma_size(EVO_SPI_BLOCK), caps | MALLOC_CAP_DMA));
    if (!loaded[i] || !blocks[i]) return OS_E_NO_MEMORY;
  }
  spi_bus_config_t bus = {};
  bus.mosi_io_num = mosi; bus.miso_io_num = miso; bus.sclk_io_num = sck;
  bus.quadwp_io_num = bus.quadhd_io_num = bus.data4_io_num = bus.data5_io_num = bus.data6_io_num = bus.data7_io_num = -1;
  bus.max_transfer_sz = dma_size(EVO_SPI_BLOCK);
  spi_slave_hd_slot_config_t slot = {};
  slot.spics_io_num = cs;
  slot.command_bits = slot.address_bits = slot.dummy_bits = 8;
  slot.queue_size = 1;
  slot.dma_chan = SPI_DMA_CH_AUTO;
  slot.cb_config.cb_buffer_rx = on_written;
  slot.cb_config.cb_send_dma_ready = on_loaded<SPI_SLAVE_CHAN_TX>;
  slot.cb_config.cb_recv_dma_ready = on_loaded<SPI_SLAVE_CHAN_RX>;
  if (spi_slave_hd_init(host, &bus, &slot) != ESP_OK) return OS_E_IO;
  // Бит ответа выставлять по фронту SCK, а не по спаду: у TS-Config такт 14 МГц, и к следующему фронту бит, выставленный
  // по спаду, через буферы платы не успевает. Проверено на плате с ESP32-S3.
  hardware->slave.rsck_data_out = 1;
  // Слабые подтяжки: пока линию никто не держит, ESP не выбрана и тактов на ней нет.
  gpio_set_pull_mode(static_cast<gpio_num_t>(cs), GPIO_PULLUP_ONLY);
  gpio_set_pull_mode(static_cast<gpio_num_t>(sck), GPIO_PULLDOWN_ONLY);
  gpio_set_pull_mode(static_cast<gpio_num_t>(mosi), GPIO_PULLUP_ONLY);
  esp_timer_create_args_t timer = {};
  timer.callback = look;
  timer.name = "evospi";
  esp_timer_handle_t eye;
  if (esp_timer_create(&timer, &eye) != ESP_OK || esp_timer_start_periodic(eye, look_period) != ESP_OK) return OS_E_NO_MEMORY;
  char text[96];
  snprintf(text, sizeof text, "Evo line: SPI%d, CS %d, MOSI %d, SCK %d, MISO %d", controller, cs, mosi, sck, miso);
  os_driver_log(OS_LOG_INFO, text);
  return OS_OK;
}

}  // namespace

extern "C" int driver_start() {
  // Прерывание достаётся тому ядру процессора, на котором запускают SPI. Нужно ядро 1: ядро 0 занято сетью.
  struct Start { SemaphoreHandle_t done; int status; } start = {xSemaphoreCreateBinary(), OS_E_NO_MEMORY};
  if (!start.done) return OS_E_NO_MEMORY;
  const auto run = [](void* argument) {
    Start& s = *static_cast<Start*>(argument);
    s.status = begin();
    xSemaphoreGive(s.done);
    vTaskDelete(nullptr);
  };
  if (xTaskCreatePinnedToCore(run, "evospi", 4096, &start, 18, nullptr, 1) == pdPASS) xSemaphoreTake(start.done, portMAX_DELAY);
  vQueueDelete(start.done);
  return start.status < 0 ? start.status : os_driver_provide("evo.spi", handle, nullptr);
}
