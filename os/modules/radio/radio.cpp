// Драйвер: радио Wi-Fi. Договоры — abi/radio.h (управление) и abi/link.h (кадры).
//
// Само радио ведёт закрытая библиотека Espressif, она собрана вместе с ядром. Драйвер переводит её язык на язык ОС:
// решает, что и когда ей велеть, и передаёт кадры. Паролей он не хранит и сам никуда не подключается.
//
// Кто в каком потоке работает:
//   задача Wi-Fi (библиотека)  — on_frame(): принятый кадр — в кольцо; on_sent(): место под отправку освободилось;
//   задача radio (наша)        — work(): выполняет приказы и слушает новости библиотеки, по одному;
//   поток клиента              — radio_call() и link_call().
#include "../common/ring.hpp"
#include "link.h"
#include "os_driver.h"
#include "radio.h"
#include <algorithm>
#include <cstdio>
#include "esp_event.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_private/wifi.h"
#include "esp_wifi.h"
#include "freertos/FreeRTOS.h"
#include "freertos/queue.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "nvs_flash.h"

namespace {

constexpr uint32_t ring_size = 256 * 1024;   // PSRAM: принятое ждёт службу net здесь
constexpr int found_limit = 64;

// Мощность передатчика, в четвертях дБм. Больше — не значит лучше: на полной мощности передатчик искажает свой сигнал,
// быстрые виды модуляции роутер уже не разбирает, и библиотека переходит на медленные. Замер 23.12.2026 (Waveshare
// ESP32-S31-Zero, роутер рядом, −31 дБм), плата → ПК: 8–11 дБм — 5 МБ/с, 13 — 4,5, 14 — 2,7, 16 — 2,4, 18 — 1,3,
// 20 — 1,0. Полная нужна только вдали: там связь и так медленная, зато до роутера ещё долетает.
//
// Входить в сеть тоже начинаем с чистой. Далеко ли роутер, до входа неизвестно, поэтому попытки чередуются: чистая, полная,
// снова чистая.
constexpr int8_t clean_power = 44, full_power = 80;
constexpr int weak_signal = -76, good_signal = -70;  // дБм: слабее — полная мощность; окрепнет — снова чистая
constexpr uint32_t power_time = 5000;        // мс: как часто смотреть, не изменился ли сигнал

// ---- Общее состояние: под замком busy ----
SemaphoreHandle_t busy;
uint32_t state = RADIO_FREE, why, standard_why;
radio_network here;                          // сеть, в которой мы сейчас
radio_network* found;                        // найденное последним поиском
int found_count;

// ---- Порты служб: под замком gate ----
// Новости посылает и задача Wi-Fi, а порт может уйти вместе со службой в любой миг. Замок отдельный: busy занят дольше.
SemaphoreHandle_t gate;
struct Watcher { os_driver_port* port; uint32_t client; } radio_watcher, link_watcher;

struct Lock {
  explicit Lock(SemaphoreHandle_t mutex) : mutex(mutex) { xSemaphoreTake(mutex, portMAX_DELAY); }
  ~Lock() { xSemaphoreGive(mutex); }
  SemaphoreHandle_t mutex;
};

bool tell(Watcher& watcher, uint32_t code, uint32_t a = 0, uint32_t b = 0, uint32_t c = 0, uint32_t d = 0) {
  const uint32_t arg[4] = {a, b, c, d};
  Lock lock(gate);
  return watcher.port && os_driver_post(watcher.port, code, arg) == OS_OK;
}
void watch(Watcher& watcher, os_driver_port* port, uint32_t client) {
  Lock lock(gate);
  if (watcher.port) os_driver_release(watcher.port);
  watcher = {port, client};
}
void forget(Watcher& watcher, uint32_t client) {
  Lock lock(gate);
  if (watcher.client != client) return;
  if (watcher.port) os_driver_release(watcher.port);
  watcher = {};
}

// ---- Кадры ----

Ring received;
uint8_t* outgoing;                           // пачка, которую служба отправляет
SemaphoreHandle_t sending, taking;
uint32_t lost;                               // принятые кадры, которым не хватило места
bool want_room;                              // службе отказали в отправке: сказать, когда место появится

esp_err_t on_frame(void* data, uint16_t size, void* buffer) {
  bool call = false;
  if (size <= LINK_FRAME && received.put(data, size, call)) {
    if (call && !tell(link_watcher, LINK_FRAMES)) received.missed();
  } else {
    __atomic_fetch_add(&lost, 1, __ATOMIC_RELAXED);
  }
  esp_wifi_internal_free_rx_buffer(buffer);  // память библиотеки не держим: ей принимать дальше
  return ESP_OK;
}
void on_sent(uint8_t, uint8_t*, uint16_t*, bool) {
  if (__atomic_exchange_n(&want_room, false, __ATOMIC_SEQ_CST)) tell(link_watcher, LINK_ROOM);
}

int send(const os_request* request, os_driver_call* call) {
  if (request->in_size > LINK_BATCH) return OS_E_TOO_BIG;
  Lock lock(sending);
  const int size = os_driver_fetch(call, 0, outgoing, request->in_size);
  if (size < 0) return size;
  uint32_t count = 0;
  for (int at = 0; at + 2 <= size;) {
    const uint32_t length = outgoing[at] | outgoing[at + 1] << 8;
    if (length < 14 || length > LINK_FRAME || at + 2 + static_cast<int>(length) > size) return OS_E_BAD_VALUE;
    int status = esp_wifi_internal_tx(WIFI_IF_STA, outgoing + at + 2, length);
    if (status == ESP_ERR_NO_MEM) {
      // Сначала попросить сказать о месте, потом попробовать ещё раз: оно могло освободиться между этими шагами.
      __atomic_store_n(&want_room, true, __ATOMIC_SEQ_CST);
      status = esp_wifi_internal_tx(WIFI_IF_STA, outgoing + at + 2, length);
      if (status == ESP_ERR_NO_MEM) break;
    }
    // Прочие отказы значат «связи нет»: кадр пропадает, как пропал бы в эфире.
    ++count;
    at += (length + 2 + 3) & ~3;
  }
  os_driver_result(call, count, 0, 0, 0);
  return OS_OK;
}

int take(const os_request* request, os_driver_call* call) {
  if (request->out_size < LINK_RECORD) return OS_E_TOO_BIG;
  Lock lock(taking);
  uint32_t size, count;
  const uint8_t* const batch = received.take(request->out_size, size, count);
  os_driver_result(call, count, 0, 0, 0);
  if (!count) return OS_OK;
  const int stored = os_driver_store(call, 0, batch, size);
  if (stored < 0) return stored;
  received.drop(size);
  return OS_OK;
}

int link_call(void*, const os_request* request, os_driver_call* call) {
  if (request->code == OS_CODE_DISCONNECT) { forget(link_watcher, request->client); return OS_OK; }
  if (request->kind == OS_KIND_PROGRAM) return OS_E_DENIED;
  if (request->code == LINK_WATCH) {
    os_driver_port* const port = os_driver_passed(call);
    if (!port) return OS_E_BAD_VALUE;
    if (link_watcher.port && link_watcher.client != request->client) { os_driver_release(port); return OS_E_DENIED; }
    watch(link_watcher, port, request->client);
    Lock lock(taking);
    received.clear();                        // кадры для прежней службы новой не нужны
    return OS_OK;
  }
  if (link_watcher.client != request->client && request->code != LINK_INFO) return OS_E_DENIED;
  switch (request->code) {
    case LINK_INFO: {
      uint8_t mac[6] = {};
      esp_wifi_get_mac(WIFI_IF_STA, mac);
      os_driver_result(call, __atomic_load_n(&state, __ATOMIC_ACQUIRE) == RADIO_JOINED ? LINK_UP : 0, lost, 0, 0);
      const int stored = os_driver_store(call, 0, mac, sizeof mac);
      return stored < 0 ? stored : OS_OK;
    }
    case LINK_SEND: return send(request, call);
    case LINK_TAKE: return take(request, call);
  }
  return OS_E_NO_OPERATION;
}

// ---- Управление ----

struct Note {                                // приказ службы или новость библиотеки
  enum Kind : uint8_t { Scan, Join, Leave, Started, Scanned, Joined, Left } kind;
  uint8_t channel;
  uint16_t reason;                           // Left: номер причины; Scanned: 0 — поиск удался
  radio_join join;                           // Join — куда
  uint8_t mac[6];                            // Joined — к какой точке
  int8_t signal;                             // Left: как была слышна точка, дБм
};
QueueHandle_t notes;

// Только для задачи radio.
uint32_t misses;                             // неудачных попыток входа подряд
bool scanning, scan_wanted;
bool linked;                                 // библиотека подключена или подключается
bool leaving;                                // просили её отключиться и ждём, когда отключится
bool join_wanted;
radio_join target;
int8_t power;                                // какая мощность стоит

void set_state(uint32_t next, uint32_t reason, uint32_t number, uint32_t channel) {
  {
    Lock lock(busy);
    __atomic_store_n(&state, next, __ATOMIC_RELEASE);
    why = reason;
    standard_why = number;
    if (next != RADIO_JOINED) here = {};
  }
  tell(radio_watcher, RADIO_CHANGED, next, reason, number, channel);
}
void set_link(bool up) { tell(link_watcher, LINK_CHANGED, up ? LINK_UP : 0); }

uint32_t explain(uint32_t reason) {
  switch (reason) {
    case WIFI_REASON_ASSOC_LEAVE: return RADIO_WHY_ASKED;
    case WIFI_REASON_NO_AP_FOUND: case WIFI_REASON_NO_AP_FOUND_IN_RSSI_THRESHOLD: return RADIO_WHY_ABSENT;
    case WIFI_REASON_4WAY_HANDSHAKE_TIMEOUT: case WIFI_REASON_HANDSHAKE_TIMEOUT: case WIFI_REASON_AUTH_FAIL: case WIFI_REASON_MIC_FAILURE:
      return RADIO_WHY_PASSWORD;
    case WIFI_REASON_NO_AP_FOUND_W_COMPATIBLE_SECURITY: case WIFI_REASON_NO_AP_FOUND_IN_AUTHMODE_THRESHOLD: case WIFI_REASON_IE_IN_4WAY_DIFFERS:
    case WIFI_REASON_GROUP_CIPHER_INVALID: case WIFI_REASON_PAIRWISE_CIPHER_INVALID: case WIFI_REASON_AKMP_INVALID:
    case WIFI_REASON_UNSUPP_RSN_IE_VERSION: case WIFI_REASON_INVALID_RSN_IE_CAP: case WIFI_REASON_CIPHER_SUITE_REJECTED: case WIFI_REASON_802_1X_AUTH_FAILED:
      return RADIO_WHY_SECURITY;
    case WIFI_REASON_ASSOC_TOOMANY: case WIFI_REASON_ASSOC_FAIL: case WIFI_REASON_CONNECTION_FAIL: case WIFI_REASON_ASSOC_COMEBACK_TIME_TOO_LONG:
      return RADIO_WHY_REFUSED;
  }
  return RADIO_WHY_LOST;
}

uint8_t security(wifi_auth_mode_t mode) {
  switch (mode) {
    case WIFI_AUTH_OPEN: case WIFI_AUTH_OWE: return RADIO_OPEN;
    case WIFI_AUTH_WEP: return RADIO_WEP;
    case WIFI_AUTH_WPA_PSK: return RADIO_WPA;
    case WIFI_AUTH_WPA2_PSK: case WIFI_AUTH_WPA_WPA2_PSK: return RADIO_WPA2;
    case WIFI_AUTH_WPA3_PSK: case WIFI_AUTH_WPA2_WPA3_PSK: return RADIO_WPA3;
    default: return RADIO_COMPANY;
  }
}
radio_network describe(const wifi_ap_record_t& record) {
  radio_network network = {};
  memcpy(network.name, record.ssid, 32);
  network.security = security(record.authmode);
  network.channel = record.primary;
  network.signal = record.rssi;
  memcpy(network.mac, record.bssid, 6);
  network.standard = record.phy_11ax ? 6 : record.phy_11n ? 4 : record.phy_11g ? 3 : 1;
  return network;
}

int start_scan() {
  wifi_scan_config_t config = {};
  config.show_hidden = true;
  return esp_wifi_scan_start(&config, false) == ESP_OK ? OS_OK : OS_E_IO;
}
void finish_scan(bool good) {
  uint16_t count = 0;
  if (good) esp_wifi_scan_get_ap_num(&count);
  if (count > found_limit) count = found_limit;
  wifi_ap_record_t* const records = count ? static_cast<wifi_ap_record_t*>(heap_caps_malloc(count * sizeof(wifi_ap_record_t), MALLOC_CAP_SPIRAM)) : nullptr;
  if (!records || esp_wifi_scan_get_ap_records(&count, records) != ESP_OK) { count = 0; esp_wifi_clear_ap_list(); }  // список занимает память библиотеки
  {
    Lock lock(busy);
    for (int i = 0; i < count; ++i) found[i] = describe(records[i]);
    std::sort(found, found + count, [](const radio_network& a, const radio_network& b) { return a.signal > b.signal; });
    found_count = count;
  }
  heap_caps_free(records);
  tell(radio_watcher, RADIO_SCANNED, good ? count : static_cast<uint32_t>(OS_E_IO));
}

void set_power(int8_t wanted) {
  if (wanted != power && esp_wifi_set_max_tx_power(wanted) == ESP_OK) power = wanted;
}
// Чем дальше роутер, тем слабее слышим его мы, а он — нас.
void choose_power(bool fresh) {
  wifi_ap_record_t record;
  if (esp_wifi_sta_get_ap_info(&record) != ESP_OK) return;
  const int limit = fresh || power == clean_power ? weak_signal : good_signal;  // разные пороги: иначе переключали бы без конца
  set_power(record.rssi < limit ? full_power : clean_power);
}

bool connect() {
  wifi_config_t config = {};
  const size_t length = strlen(target.password);
  memcpy(config.sta.ssid, target.name, strnlen(target.name, 32));
  memcpy(config.sta.password, target.password, length);
  if (target.channel) {                      // точка известна: начать с её канала и на ней же остановиться
    config.sta.scan_method = WIFI_FAST_SCAN;
    config.sta.channel = target.channel;
    config.sta.bssid_set = true;
    memcpy(config.sta.bssid, target.mac, sizeof target.mac);
  } else {
    config.sta.scan_method = WIFI_ALL_CHANNEL_SCAN;
    config.sta.sort_method = WIFI_CONNECT_AP_BY_SIGNAL;
  }
  // Пароль есть — значит, сеть обязана быть защищённой: к открытой подделке с тем же именем не подключаемся.
  config.sta.threshold.authmode = !length ? WIFI_AUTH_OPEN : length == 5 || length == 13 ? WIFI_AUTH_WEP : WIFI_AUTH_WPA_PSK;
  config.sta.pmf_cfg.capable = true;
  config.sta.sae_pwe_h2e = WPA3_SAE_PWE_BOTH;
  config.sta.owe_enabled = !length;
  set_power(misses % 2 ? full_power : clean_power);
  const bool good = esp_wifi_set_config(WIFI_IF_STA, &config) == ESP_OK && esp_wifi_connect() == ESP_OK;
  memset(&config, 0, sizeof config);         // пароль в стеке не оставляем
  return good;
}

// Сделать следующий шаг к тому, чего хочет служба. Библиотека не умеет два дела сразу, поэтому очередное начинаем,
// только когда кончилось прежнее.
void proceed() {
  if (scanning || leaving) return;
  if (join_wanted) {
    if (linked) {
      leaving = esp_wifi_disconnect() == ESP_OK;
      if (leaving) return;
    }
    join_wanted = false;
    set_state(RADIO_JOINING, RADIO_WHY_NONE, 0, 0);  // раньше самого дела: служба узнаёт, что дальше новости — об этом приказе
    linked = connect();
    memset(target.password, 0, sizeof target.password);
    if (!linked) set_state(RADIO_FREE, RADIO_WHY_REFUSED, 0, 0);
  }
  if (scan_wanted && (!linked || __atomic_load_n(&state, __ATOMIC_ACQUIRE) == RADIO_JOINED)) {
    scan_wanted = false;
    scanning = start_scan() == OS_OK;
    if (!scanning) finish_scan(false);
  }
}

void work(void*) {
  Note note;
  for (;;) {
    const bool joined = __atomic_load_n(&state, __ATOMIC_ACQUIRE) == RADIO_JOINED;
    const bool got = xQueueReceive(notes, &note, leaving ? pdMS_TO_TICKS(2000) : joined ? pdMS_TO_TICKS(power_time) : portMAX_DELAY);
    if (!got && !leaving) { choose_power(false); continue; }
    if (!got) {
      // Не дождались обещанного отключения — считаем, что его и не было: библиотека могла быть уже свободна.
      leaving = linked = false;
      set_state(RADIO_FREE, RADIO_WHY_ASKED, 0, 0);
      proceed();
      continue;
    }
    switch (note.kind) {
      case Note::Scan: scan_wanted = true; break;
      case Note::Join:
        target = note.join;
        join_wanted = true;
        if (scanning) esp_wifi_scan_stop();  // придёт Scanned, и тогда подключимся
        break;
      case Note::Leave:
        join_wanted = false;
        if (linked && !leaving) leaving = esp_wifi_disconnect() == ESP_OK;
        break;
      case Note::Started: break;
      case Note::Scanned:
        scanning = false;
        finish_scan(!note.reason);
        break;
      case Note::Joined: {
        wifi_ap_record_t record = {};
        const bool known = esp_wifi_sta_get_ap_info(&record) == ESP_OK;
        {
          Lock lock(busy);
          here = known ? describe(record) : radio_network{};
          memcpy(here.name, note.join.name, sizeof here.name);
          memcpy(here.mac, note.mac, sizeof here.mac);
          here.channel = note.channel;
        }
        misses = 0;
        choose_power(true);                  // раньше, чем о связи узнает служба net: ей сразу отправлять
        set_state(RADIO_JOINED, RADIO_WHY_NONE, 0, note.channel);
        set_link(true);
        break;
      }
      case Note::Left: {
        const bool was_up = __atomic_load_n(&state, __ATOMIC_ACQUIRE) == RADIO_JOINED;
        linked = false;
        const bool asked = leaving;
        leaving = false;
        if (was_up) set_link(false);
        if (!asked && !was_up) ++misses;
        const uint32_t details = static_cast<uint8_t>(note.signal) | static_cast<uint32_t>(static_cast<uint8_t>(power / 4)) << 8;
        set_state(RADIO_FREE, asked ? RADIO_WHY_ASKED : explain(note.reason), note.reason, asked ? 0 : details);
        break;
      }
    }
    memset(&note, 0, sizeof note);
    proceed();
  }
}

// Новости библиотеки приходят в её задачу событий: переложить в свою очередь.
void on_event(void*, esp_event_base_t, int32_t id, void* data) {
  Note note = {};
  switch (id) {
    case WIFI_EVENT_STA_START: note.kind = Note::Started; break;
    case WIFI_EVENT_SCAN_DONE: {
      note.kind = Note::Scanned;
      note.reason = static_cast<const wifi_event_sta_scan_done_t*>(data)->status != 0;
      break;
    }
    case WIFI_EVENT_STA_CONNECTED: {
      const auto& event = *static_cast<const wifi_event_sta_connected_t*>(data);
      note.kind = Note::Joined;
      note.channel = event.channel;
      memcpy(note.join.name, event.ssid, event.ssid_len < 32 ? event.ssid_len : 32);
      memcpy(note.mac, event.bssid, 6);
      break;
    }
    case WIFI_EVENT_STA_DISCONNECTED:
      note.kind = Note::Left;
      note.reason = static_cast<const wifi_event_sta_disconnected_t*>(data)->reason;
      note.signal = static_cast<const wifi_event_sta_disconnected_t*>(data)->rssi;
      break;
    default: return;
  }
  xQueueSend(notes, &note, portMAX_DELAY);
}

int radio_call(void*, const os_request* request, os_driver_call* call) {
  if (request->code == OS_CODE_DISCONNECT) { forget(radio_watcher, request->client); return OS_OK; }
  if (request->kind == OS_KIND_PROGRAM) return OS_E_DENIED;
  Note note = {};
  switch (request->code) {
    case RADIO_STATE: {
      wifi_ap_record_t record;
      Lock lock(busy);
      if (state == RADIO_JOINED && esp_wifi_sta_get_ap_info(&record) == ESP_OK) here.signal = record.rssi;
      os_driver_result(call, state, why, standard_why, static_cast<uint32_t>(static_cast<int32_t>(here.signal)));
      const int stored = os_driver_store(call, 0, &here, sizeof here);
      return stored < 0 ? stored : OS_OK;
    }
    case RADIO_FOUND: {
      Lock lock(busy);
      os_driver_result(call, found_count, 0, 0, 0);
      const int stored = os_driver_store(call, 0, found, found_count * sizeof *found);
      return stored < 0 ? stored : OS_OK;
    }
    case RADIO_WATCH: {
      os_driver_port* const port = os_driver_passed(call);
      if (!port) return OS_E_BAD_VALUE;
      watch(radio_watcher, port, request->client);
      return OS_OK;
    }
    case RADIO_SCAN: note.kind = Note::Scan; break;
    case RADIO_LEAVE: note.kind = Note::Leave; break;
    case RADIO_JOIN: {
      note.kind = Note::Join;
      if (request->in_size != sizeof note.join) return OS_E_BAD_VALUE;
      const int fetched = os_driver_fetch(call, 0, &note.join, sizeof note.join);
      if (fetched < 0) return fetched;
      if (!note.join.name[0] || note.join.name[32] || note.join.password[64]) return OS_E_BAD_VALUE;
      break;
    }
    default: return OS_E_NO_OPERATION;
  }
  const bool sent = xQueueSend(notes, &note, pdMS_TO_TICKS(100));
  memset(&note, 0, sizeof note);
  return sent ? OS_OK : OS_E_BUSY;
}

int begin() {
  busy = xSemaphoreCreateMutex();
  gate = xSemaphoreCreateMutex();
  sending = xSemaphoreCreateMutex();
  taking = xSemaphoreCreateMutex();
  notes = xQueueCreate(8, sizeof(Note));
  found = static_cast<radio_network*>(heap_caps_malloc(found_limit * sizeof(radio_network), MALLOC_CAP_SPIRAM));
  outgoing = static_cast<uint8_t*>(heap_caps_aligned_alloc(64, LINK_BATCH, MALLOC_CAP_SPIRAM));
  uint8_t* const ring = static_cast<uint8_t*>(heap_caps_aligned_alloc(64, ring_size, MALLOC_CAP_SPIRAM));
  if (!busy || !gate || !sending || !taking || !notes || !found || !outgoing || !ring) return OS_E_NO_MEMORY;
  received.begin(ring, ring_size);

  // В разделе nvs библиотека хранит настройку приёмника: без неё радио при каждом включении настраивалось бы с нуля.
  // Имён сетей и паролей там нет: настройки держит ОС.
  esp_err_t status = nvs_flash_init();
  if (status == ESP_ERR_NVS_NO_FREE_PAGES || status == ESP_ERR_NVS_NEW_VERSION_FOUND) {
    nvs_flash_erase();
    status = nvs_flash_init();
  }
  if (status != ESP_OK) os_driver_log(OS_LOG_WARNING, "radio: nvs partition did not open, receiver calibration will not be saved");

  esp_log_level_set("wifi", ESP_LOG_ERROR);        // предупреждениями библиотека печатает при каждом запуске таблицу скоростей
  esp_log_level_set("wifi_init", ESP_LOG_WARN);
  wifi_init_config_t config = WIFI_INIT_CONFIG_DEFAULT();
  if (esp_event_loop_create_default() != ESP_OK || esp_event_handler_register(WIFI_EVENT, ESP_EVENT_ANY_ID, on_event, nullptr) != ESP_OK) return OS_E_NO_MEMORY;
  if (xTaskCreatePinnedToCore(work, "radio", 4096, nullptr, 16, nullptr, 0) != pdPASS) return OS_E_NO_MEMORY;
  status = esp_wifi_init(&config);
  if (status == ESP_OK) status = esp_wifi_set_storage(WIFI_STORAGE_RAM);
  if (status == ESP_OK) status = esp_wifi_set_mode(WIFI_MODE_STA);
  if (status == ESP_OK) status = esp_wifi_start();
  // Канал — только 20 МГц. В плате VDAC4 рядом с антенной Tang переключает шину видео меандром 28 МГц (mux_sel), и его
  // гармоники, 2408 и 2436 МГц, попадают в полосу Wi-Fi. На канале 1 шириной 40 МГц (2402–2442) в приёме сидят обе.
  // Так же настроена прошивка ESP32-S3; волн потерь связи рядом с Tang это у неё не вылечило (01.11.2026), и помогает ли
  // S31 войти в сеть внутри Evo, не проверено.
  if (status == ESP_OK && esp_wifi_set_bandwidth(WIFI_IF_STA, WIFI_BW20) != ESP_OK) os_driver_log(OS_LOG_WARNING, "radio: the 20 MHz channel is not set");
  // Питание от сети, экономить незачем: спящее радио отвечало бы с задержкой до десятой доли секунды.
  if (status == ESP_OK) status = esp_wifi_set_ps(WIFI_PS_NONE);
  if (status == ESP_OK) status = esp_wifi_internal_reg_rxcb(WIFI_IF_STA, on_frame);
  if (status == ESP_OK) status = esp_wifi_set_tx_done_cb(on_sent);
  if (status == ESP_OK) return OS_OK;
  char text[64];
  snprintf(text, sizeof text, "radio did not start: ESP-IDF error 0x%x", status);
  os_driver_log(OS_LOG_ERROR, text);
  return OS_E_IO;
}

}  // namespace

extern "C" int driver_start() {
  // Библиотеке при запуске нужно много стека, больше, чем есть у задачи ядра.
  struct Start { SemaphoreHandle_t done; int status; } start = {xSemaphoreCreateBinary(), OS_E_NO_MEMORY};
  if (!start.done) return OS_E_NO_MEMORY;
  const auto run = [](void* argument) {
    Start& s = *static_cast<Start*>(argument);
    s.status = begin();
    xSemaphoreGive(s.done);
    vTaskDelete(nullptr);
  };
  if (xTaskCreatePinnedToCore(run, "radio-start", 8192, &start, 10, nullptr, 0) == pdPASS) xSemaphoreTake(start.done, portMAX_DELAY);
  vQueueDelete(start.done);
  if (start.status < 0) return start.status;
  const int status = os_driver_provide("radio", radio_call, nullptr);
  return status < 0 ? status : os_driver_provide("link.wifi", link_call, nullptr);
}
