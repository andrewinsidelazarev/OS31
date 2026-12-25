// Драйвер: ЦАП платы, микросхема PCM5102 (abi/pcm.h).
//
// К ЦАП идут три провода, это линия I2S: такты битов, «левый или правый» и сами биты. Выводит их блок I2S микросхемы, а данные ему носит
// DMA — без процессора. Буферов у DMA несколько, по кругу: пока один звучит, драйвер наполняет остальные. Не успели их наполнить — звучит
// тишина, а не прежний кусок ещё раз.
//
// Такты — от APLL, генератора для звука: он умеет точные 44100 и 48000 Гц, а кварц 40 МГц на них без остатка не делится.
//
// В ТИШИНЕ линии держим внизу. Сам блок I2S оставил бы «левый или правый» наверху, а питание ЦАП — общее с Evo: пока Evo
// выключена и ESP питается по USB, высокий уровень потёк бы через защитный диод входа в обесточенный ЦАП и дальше по плате.
//
// Кто в каком потоке работает: поток клиента — pcm_call(); прерывание DMA — sent() и starved().
#include "pcm.h"
#include "os_driver.h"
#include <cstring>
#include "driver/gpio.h"
#include "driver/i2s_std.h"
#include "esp_heap_caps.h"
#include "esp_rom_gpio.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "soc/gpio_sig_map.h"

namespace {

struct Frame { int32_t left, right; };

constexpr uint32_t parts = 4;                        // сколько буферов у DMA
constexpr uint32_t part = 240;                       // сколько кадров в одном: 5 мс при 48000 Гц
constexpr uint32_t part_bytes = part * sizeof(Frame);
struct Rate { uint32_t hertz, bit; };
constexpr Rate rates[] = {{32000, PCM_RATE_32000}, {44100, PCM_RATE_44100}, {48000, PCM_RATE_48000}, {88200, PCM_RATE_88200},
                          {96000, PCM_RATE_96000}};   // выше ухо разницы не слышит, а буферы пустели бы вдвое быстрее
static_assert(part_bytes <= PCM_WRITE_LIMIT);

struct Lock {
  explicit Lock(SemaphoreHandle_t mutex) : mutex(mutex) { xSemaphoreTake(mutex, portMAX_DELAY); }
  ~Lock() { xSemaphoreGive(mutex); }
  SemaphoreHandle_t mutex;
};

int controller;
i2s_std_gpio_config_t pins;

// ---- Под замком busy ----
SemaphoreHandle_t busy;
i2s_chan_handle_t channel;
uint32_t rate;                                       // 0 — молчим, тактов нет
uint32_t owner;                                      // чей вывод: номер связи; 0 — ничей
Frame* incoming;                                     // кадры клиента по дороге в DMA

// ---- Между прерыванием и потоком клиента ----
os_driver_queue* room;                               // здесь ждут места
uint32_t ready;                                      // сколько буферов свободно
uint32_t sent_at;                                    // когда начал звучать нынешний буфер, мкс
uint32_t missed;                                     // сколько раз вместо звука была тишина
bool fed;                                            // после запуска хоть что-нибудь прислали: до того тишина — не ошибка

// Буфер прозвучал и свободен.
bool sent(i2s_chan_handle_t, i2s_event_data_t*, void*) {
  __atomic_store_n(&sent_at, static_cast<uint32_t>(esp_timer_get_time()), __ATOMIC_SEQ_CST);
  __atomic_fetch_add(&ready, 1, __ATOMIC_SEQ_CST);
  os_driver_queue_wake(room);
  return false;
}
// Свободны все: клиент не успел. Самый старый из них сейчас и уходит в ЦАП пустым, и библиотека его из очереди выбросила.
bool starved(i2s_chan_handle_t, i2s_event_data_t*, void*) {
  __atomic_fetch_sub(&ready, 1, __ATOMIC_SEQ_CST);
  if (__atomic_load_n(&fed, __ATOMIC_SEQ_CST)) __atomic_fetch_add(&missed, 1, __ATOMIC_SEQ_CST);
  return false;
}

// Кому принадлежат выводы: блоку I2S или простому уровню 0.
void connect(bool sound) {
  constexpr uint32_t signals[2][3] = {{I2S0_O_BCK_PAD_OUT_IDX, I2S0_O_WS_PAD_OUT_IDX, I2S0_O_SD_PAD_OUT_IDX}, {I2S1_O_BCK_PAD_OUT_IDX, I2S1_O_WS_PAD_OUT_IDX, I2S1_O_SD_PAD_OUT_IDX}};
  const gpio_num_t lines[3] = {pins.bclk, pins.ws, pins.dout};
  for (int i = 0; i < 3; ++i) {
    gpio_set_level(lines[i], 0);
    esp_rom_gpio_connect_out_signal(lines[i], sound ? signals[controller][i] : SIG_GPIO_OUT_IDX, false, false);
  }
}

void stop() {
  if (rate) i2s_channel_disable(channel);
  connect(false);
  rate = 0;
  os_driver_queue_wake(room);                        // кто ждёт места, узнает, что его не будет
}

i2s_std_clk_config_t clock_of(uint32_t hertz) {
  i2s_std_clk_config_t clock = I2S_STD_CLK_DEFAULT_CONFIG(hertz);
  clock.clk_src = I2S_CLK_SRC_APLL;
  return clock;
}

// Занять линию. Память DMA внутренняя, её мало, и потом могло бы не найтись: берём при запуске ОС и навсегда.
bool create() {
  i2s_chan_config_t line = I2S_CHANNEL_DEFAULT_CONFIG(controller, I2S_ROLE_MASTER);
  line.dma_desc_num = parts;
  line.dma_frame_num = part;
  line.auto_clear_after_cb = true;                   // отзвучавший буфер стереть
  if (i2s_new_channel(&line, &channel, nullptr) != ESP_OK) return false;
  const i2s_std_config_t config = {.clk_cfg = clock_of(48000), .slot_cfg = I2S_STD_PHILIPS_SLOT_DEFAULT_CONFIG(I2S_DATA_BIT_WIDTH_32BIT, I2S_SLOT_MODE_STEREO), .gpio_cfg = pins};
  i2s_event_callbacks_t calls = {};
  calls.on_sent = sent;
  calls.on_send_q_ovf = starved;
  if (i2s_channel_init_std_mode(channel, &config) != ESP_OK || i2s_channel_register_event_callback(channel, &calls, nullptr) != ESP_OK) return false;
  connect(false);
  return true;
}

int start(uint32_t hertz) {
  bool known = false;
  for (const Rate& one : rates) known |= one.hertz == hertz;
  if (!known) return OS_E_BAD_VALUE;
  stop();
  const i2s_std_clk_config_t clock = clock_of(hertz);
  if (i2s_channel_reconfig_std_clock(channel, &clock) != ESP_OK) return OS_E_IO;
  // В буферах DMA остался конец прежнего звука: без этого он прозвучал бы ещё раз.
  memset(incoming, 0, part_bytes);
  for (uint32_t i = 0; i < parts; ++i) {
    size_t done;
    i2s_channel_preload_data(channel, incoming, part_bytes, &done);
  }
  ready = 0;
  fed = false;
  connect(true);
  if (i2s_channel_enable(channel) != ESP_OK) { connect(false); return OS_E_IO; }
  rate = hertz;
  return OS_OK;
}

int write(const os_request* request, os_driver_call* call) {
  if (request->in_size > PCM_WRITE_LIMIT) return OS_E_TOO_BIG;
  for (uint32_t offset = 0;;) {
    const uint32_t mark = os_driver_queue_mark(room);
    {
      Lock lock(busy);                               // пока клиент спит, замок свободен: остановить звук можно всегда
      if (!rate) return OS_E_STOPPED;
      if (request->in_size % part_bytes) return OS_E_BAD_VALUE;
      while (offset < request->in_size && __atomic_load_n(&ready, __ATOMIC_SEQ_CST)) {
        const int size = os_driver_fetch(call, offset, incoming, part_bytes);
        if (size < 0) return size;
        size_t done = 0;
        if (i2s_channel_write(channel, incoming, part_bytes, &done, 0) != ESP_OK) break;
        __atomic_fetch_sub(&ready, 1, __ATOMIC_SEQ_CST);
        __atomic_store_n(&fed, true, __ATOMIC_SEQ_CST);
        offset += part_bytes;
      }
      if (offset == request->in_size) {
        const uint32_t gone = (static_cast<uint32_t>(esp_timer_get_time()) - __atomic_load_n(&sent_at, __ATOMIC_SEQ_CST)) * (rate / 100) / 10000;
        const uint32_t left = (parts - __atomic_load_n(&ready, __ATOMIC_SEQ_CST)) * part;
        os_driver_result(call, left > gone ? left - gone : 0, 0, 0, 0);
        return OS_OK;
      }
    }
    const int status = os_driver_queue_wait(room, mark, call);
    if (status < 0) return status;
  }
}

int pcm_call(void*, const os_request* request, os_driver_call* call) {
  if (request->code == OS_CODE_DISCONNECT) {
    Lock lock(busy);
    if (owner == request->client) { stop(); owner = 0; }
    return OS_OK;
  }
  if (request->kind == OS_KIND_PROGRAM) return OS_E_DENIED;
  if (request->code == PCM_INFO) {
    uint32_t mask = 0;
    for (const Rate& one : rates) mask |= one.bit;
    Lock lock(busy);
    os_driver_result(call, mask, rate, __atomic_load_n(&missed, __ATOMIC_SEQ_CST), 0);
    return OS_OK;
  }
  {
    Lock lock(busy);
    if (request->code == PCM_START && !owner) owner = request->client;
    if (owner != request->client) return OS_E_DENIED;
    if (request->code == PCM_START) {
      const int status = start(request->arg[0]);
      os_driver_result(call, part, part * parts, 0, 0);
      return status;
    }
    if (request->code == PCM_STOP) { stop(); return OS_OK; }
  }
  return request->code == PCM_WRITE ? write(request, call) : static_cast<int>(OS_E_NO_OPERATION);
}

}  // namespace

extern "C" int driver_start() {
  controller = os_driver_board("dac.i2s");
  const int bck = os_driver_board("dac.bck"), lrck = os_driver_board("dac.lrck"), data = os_driver_board("dac.data");
  if (controller < 0 || bck < 0 || lrck < 0 || data < 0) return OS_E_NOT_FOUND;   // на этой плате ЦАП нет
  pins = {};
  pins.mclk = pins.din = GPIO_NUM_NC;                // PCM5102 сам делает внутренние такты из тактов битов
  pins.bclk = static_cast<gpio_num_t>(bck);
  pins.ws = static_cast<gpio_num_t>(lrck);
  pins.dout = static_cast<gpio_num_t>(data);
  busy = xSemaphoreCreateMutex();
  room = os_driver_queue_new();
  incoming = static_cast<Frame*>(heap_caps_malloc(part_bytes, MALLOC_CAP_SPIRAM));
  if (!busy || !room || !incoming || !create()) return OS_E_NO_MEMORY;
  return os_driver_provide("pcm.dac", pcm_call, nullptr);
}
