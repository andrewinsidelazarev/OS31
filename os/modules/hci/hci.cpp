// Драйвер: контроллер Bluetooth внутри микросхемы, Classic и LE. Договор — abi/hci.h.
//
// Сам эфир ведёт закрытая библиотека Espressif, она собрана вместе с ядром. Драйвер включает её, когда появляется служба
// bluetooth, выключает, когда та ушла, и носит между ними сообщения HCI. Что в них, решает служба.
//
// Кто в каком потоке работает:
//   задача Bluetooth (библиотека) — on_packet(): сообщение от контроллера — в кольцо;
//   задача hci (наша)             — work(): включает и выключает контроллер;
//   поток клиента                 — hci_call().
//
// Библиотека верит хозяину на слово: пакет в несуществующее соединение или лишний приказ заканчиваются остановкой всего
// ядра. Поэтому драйвер сам считает, какие соединения есть и сколько места в контроллере, и лишнего не пропускает.
#include "../common/ring.hpp"
#include "guard.hpp"
#include "hci.h"
#include "os_driver.h"
#include <cstdio>
#include "esp_bt.h"
#include "esp_coexist.h"
#include "esp_heap_caps.h"
#include "esp_hci_internal.h"
#include "esp_log.h"
#include "ble_mbuf.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "nvs_flash.h"

namespace {

constexpr uint32_t ring_size = 64 * 1024;    // PSRAM: принятое ждёт службу здесь

struct Lock {
  explicit Lock(SemaphoreHandle_t mutex) : mutex(mutex) { xSemaphoreTake(mutex, portMAX_DELAY); }
  ~Lock() { xSemaphoreGive(mutex); }
  SemaphoreHandle_t mutex;
};

// Замки берут только в этом порядке: sending, taking, busy, gate. Под busy и gate библиотеку не зовём: она может тут же
// позвать нас.
SemaphoreHandle_t sending, taking, busy, gate;

// ---- Под замком busy ----
uint32_t state = HCI_OFF;
Guard guard;                                 // соединения и место в контроллере
Ring received;
uint32_t lost;                               // объявления, которым не хватило места

// ---- Под замком gate ----
struct Watcher { os_driver_port* port; uint32_t client; } watcher;

SemaphoreHandle_t wake;                      // будит задачу hci
bool restart;                                // включить контроллер заново: так просит служба или потеряно важное сообщение
uint8_t* outgoing;                           // пачка, которую отправляет служба

bool tell(uint32_t code, uint32_t a = 0) {
  const uint32_t arg[4] = {a, 0, 0, 0};
  Lock lock(gate);
  return watcher.port && os_driver_post(watcher.port, code, arg) == OS_OK;
}
void set_state(uint32_t next) {
  { Lock lock(busy); state = next; }
  tell(HCI_CHANGED, next);
}
void start_over() {
  __atomic_store_n(&restart, true, __ATOMIC_SEQ_CST);
  xSemaphoreGive(wake);
}

// ---- От контроллера ----

int on_packet(uint8_t* data, uint16_t length) {
  bool call = false, missed = false;
  {
    Lock lock(busy);
    if (state != HCI_READY) return 0;        // контроллер включается или выключается: это о прошлой жизни
    guard.seen(data, length);
    // Объявлений соседних устройств бывают сотни в секунду, и потерять их не жалко: устройство объявит себя снова. Им —
    // половина кольца. Вторая ждёт того, что терять нельзя.
    const bool spare = Guard::advertisement(data, length);
    if (spare && received.used() > ring_size / 2) ++lost;
    else if (length > HCI_MESSAGE || !received.put(data, length, call)) spare ? void(++lost) : void(missed = true);
  }
  if (missed) start_over();                  // служба не знает, что пропустила: всё сначала
  if (call && !tell(HCI_MESSAGES)) received.missed();
  return 0;
}

// ---- Контроллеру ----

// Вместо esp_vhci_host_send_packet(): та, если в контроллере нет места, останавливает ядро.
bool pass_command(const uint8_t* body, uint32_t size) {
  hci_driver_packet_t* const packet = btdm_hci_trans_buf_alloc(HCI_DRIVER_TYPE_CMD, 0);
  if (!packet) return false;
  memcpy(packet->data, body, size);
  packet->length = size;
  btdm_hci_trans_rx(packet);
  return true;
}
void pass_data(const uint8_t* body, uint32_t size) {
  const uint16_t handle = (body[0] | body[1] << 8) & HCI_INTERNAL_CONN_MASK;
  if (HCI_INTERNAL_CONN_IS_BREDR(handle)) {
    // Соединение могло кончиться только что: тогда места для него уже нет, и пакет пропадает, как пропал бы в эфире.
    hci_driver_packet_t* const packet = bredr_hci_trans_acl_rx_buf_alloc(handle);
    if (!packet) return;
    memcpy(packet->data, body, size);
    packet->length = size;
    bredr_hci_trans_acl_rx(packet);
  } else {
    ble_mbuf* const packet = ble_msys_get_pkthdr(size, ESP_HCI_INTERNAL_ACL_MBUF_LEADINGSPCAE);
    if (!packet) return;
    if (ble_mbuf_append(packet, body, size)) ble_mbuf_free_chain(packet);
    else r_ble_hci_trans_hs_acl_tx(packet);
  }
}

int send(const os_request* request, os_driver_call* call) {
  if (request->in_size > HCI_BATCH) return OS_E_TOO_BIG;
  Lock lock(sending);                        // держит и work(): пока идёт отправка, контроллер не выключат
  const int size = os_driver_fetch(call, 0, outgoing, request->in_size);
  if (size < 0) return size;
  for (int at = 0; at + 2 <= size;) {
    const uint32_t length = outgoing[at] | outgoing[at + 1] << 8;
    if (!length || at + 2 + static_cast<int>(length) > size) return OS_E_BAD_VALUE;
    const uint8_t* const message = outgoing + at + 2;
    int status;
    {
      Lock busy_lock(busy);
      if (state != HCI_READY) return OS_E_BUSY;
      status = guard.allow(message, length);
    }
    if (status < 0 && status != OS_E_NOT_FOUND) return status;
    if (message[0] == HCI_COMMAND) {
      if (!pass_command(message + 1, length - 1)) return OS_E_BUSY;
    } else if (status == OS_OK) {
      pass_data(message + 1, length - 1);
    }
    at += (length + 2 + 3) & ~3;
  }
  return OS_OK;
}

int take(const os_request* request, os_driver_call* call) {
  if (request->out_size < HCI_RECORD) return OS_E_TOO_BIG;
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

// ---- Музыка в эфире ----

// Библиотека, которая делит радио между Wi-Fi и Bluetooth, выбирает по этому признаку другое расписание.
void music(bool on) {
  (on ? esp_coex_status_bit_set : esp_coex_status_bit_clear)(ESP_COEX_ST_TYPE_BT, ESP_COEX_BT_ST_A2DP_STREAMING);
}

// ---- Включить и выключить ----

const esp_vhci_host_callback_t callbacks = {.notify_host_send_available = nullptr, .notify_host_recv = on_packet};

void off() {
  music(false);
  if (esp_bt_controller_get_status() == ESP_BT_CONTROLLER_STATUS_ENABLED) esp_bt_controller_disable();
  if (esp_bt_controller_get_status() == ESP_BT_CONTROLLER_STATUS_INITED) esp_bt_controller_deinit();
}
bool on() {
  esp_bt_controller_config_t config = BT_CONTROLLER_INIT_CONFIG_DEFAULT();
  esp_err_t status = esp_bt_controller_init(&config);
  if (status == ESP_OK) status = esp_bt_controller_enable(static_cast<esp_bt_mode_t>(config.btdm.bluetooth_mode));
  if (status == ESP_OK) status = esp_vhci_host_register_callback(&callbacks);
  if (status == ESP_OK) return true;
  char text[64];
  snprintf(text, sizeof text, "hci: bluetooth did not start, ESP-IDF error 0x%x", status);
  os_driver_log(OS_LOG_ERROR, text);
  off();
  return false;
}

void work(void*) {
  for (;;) {
    xSemaphoreTake(wake, portMAX_DELAY);
    while (__atomic_exchange_n(&restart, false, __ATOMIC_SEQ_CST)) {
      set_state(HCI_STARTING);               // с этого мига on_packet() ничего не принимает, send() отказывает
      bool wanted;
      { Lock lock(gate); wanted = watcher.port; }
      Lock send_lock(sending);
      off();
      {
        Lock take_lock(taking);
        Lock lock(busy);
        received.clear();
        guard = {};
        lost = 0;
      }
      if (!wanted) { set_state(HCI_OFF); continue; }
      set_state(on() ? HCI_READY : HCI_BROKEN);
    }
  }
}

int hci_call(void*, const os_request* request, os_driver_call* call) {
  if (request->code == OS_CODE_DISCONNECT) {
    {
      Lock lock(gate);
      if (watcher.client != request->client) return OS_OK;
      if (watcher.port) os_driver_release(watcher.port);
      watcher = {};
    }
    start_over();
    return OS_OK;
  }
  if (request->kind == OS_KIND_PROGRAM) return OS_E_DENIED;
  if (request->code == HCI_WATCH) {
    os_driver_port* const port = os_driver_passed(call);
    if (!port) return OS_E_BAD_VALUE;
    {
      Lock lock(gate);
      if (watcher.port && watcher.client != request->client) { os_driver_release(port); return OS_E_DENIED; }
      if (watcher.port) os_driver_release(watcher.port);
      watcher = {port, request->client};
    }
    start_over();
    return OS_OK;
  }
  if (request->code == HCI_INFO) {
    Lock lock(busy);
    os_driver_result(call, state, lost, 0, 0);
    return OS_OK;
  }
  { Lock lock(gate); if (watcher.client != request->client) return OS_E_DENIED; }
  switch (request->code) {
    case HCI_SEND: return send(request, call);
    case HCI_TAKE: return take(request, call);
    case HCI_SOUND: {
      Lock lock(sending);                    // держит и work(): выключенному контроллеру музыка не нужна
      { Lock busy_lock(busy); if (state != HCI_READY) return OS_E_BUSY; }
      music(request->arg[0] != 0);
      return OS_OK;
    }
  }
  return OS_E_NO_OPERATION;
}

}  // namespace

extern "C" int driver_start() {
  sending = xSemaphoreCreateMutex();
  taking = xSemaphoreCreateMutex();
  busy = xSemaphoreCreateMutex();
  gate = xSemaphoreCreateMutex();
  wake = xSemaphoreCreateBinary();
  outgoing = static_cast<uint8_t*>(heap_caps_malloc(HCI_BATCH, MALLOC_CAP_SPIRAM));
  uint8_t* const ring = static_cast<uint8_t*>(heap_caps_malloc(ring_size, MALLOC_CAP_SPIRAM));
  if (!sending || !taking || !busy || !gate || !wake || !outgoing || !ring) return OS_E_NO_MEMORY;
  received.begin(ring, ring_size);
  // В разделе nvs — настройка приёмника, общая с Wi-Fi. Открыть его второй раз не вредно.
  nvs_flash_init();
  // Библиотеке при включении нужно много стека.
  if (xTaskCreatePinnedToCore(work, "hci", 8192, nullptr, 16, nullptr, 0) != pdPASS) return OS_E_NO_MEMORY;
  return os_driver_provide("hci.chip", hci_call, nullptr);
}
