// Драйвер usbserial: линия USB, по которой плата видна компьютеру как COM-порт. Договор — в abi/serial.h.
//
// По этой же линии идёт журнал ядра. Чтобы буквы не перемешались, отправляем той же функцией write(), что и он: у неё
// один замок на всех. Приём — по прерыванию: байты ложатся в кольцо и ждут читателя.
#include <cstring>
#include "os_driver.h"
#include "serial.h"
#include "esp_heap_caps.h"
#include "esp_intr_alloc.h"
#include "soc/interrupts.h"
#include "soc/reg_base.h"
#include "soc/usb_serial_jtag_struct.h"
#define USB_SERIAL_JTAG (*reinterpret_cast<usb_serial_jtag_dev_t*>(DR_REG_USB_SERIAL_JTAG_BASE))  // ядро это имя драйверам не даёт
#include "hal/usb_serial_jtag_ll.h"

extern "C" int write(int file, const void* data, size_t size);

namespace {

constexpr uint32_t ring_size = 4096;  // степень двойки

uint8_t ring[ring_size];
uint32_t head, tail;                  // принято всего; отдано всего
bool stalled;                         // кольцо переполнилось, прерывание закрыто
uint32_t owner;                       // номер связи того, чья линия; 0 — ничья
os_driver_queue* arrived;

// Забрать из чипа, что пришло. false — кольцо полно, и часть осталась в чипе.
bool pull() {
  usb_serial_jtag_ll_clr_intsts_mask(USB_SERIAL_JTAG_INTR_SERIAL_OUT_RECV_PKT);  // сначала: пакет, пришедший позже, прервёт снова
  uint32_t to = head;
  bool all = true;
  while (usb_serial_jtag_ll_rxfifo_data_available()) {
    if (to - __atomic_load_n(&tail, __ATOMIC_ACQUIRE) == ring_size) { all = false; break; }
    usb_serial_jtag_ll_read_rxfifo(&ring[to % ring_size], 1);
    ++to;
  }
  __atomic_store_n(&head, to, __ATOMIC_RELEASE);
  return all;
}

// Прерывание: компьютер прислал пакет, до 64 байтов. Места мало — пакет ждёт в чипе, компьютер ждёт нас, а прерывание
// закрыто. С этого мига и до stalled = false приём ведёт читатель: вдвоём с прерыванием они кольцо не трогают.
void on_packet(void*) {
  if (!pull()) {
    usb_serial_jtag_ll_disable_intr_mask(USB_SERIAL_JTAG_INTR_SERIAL_OUT_RECV_PKT);
    __atomic_store_n(&stalled, true, __ATOMIC_RELEASE);
  }
  os_driver_queue_wake(arrived);
}

int read(const os_request* request, os_driver_call* call) {
  uint32_t from = tail, ready;
  for (;;) {
    const uint32_t mark = os_driver_queue_mark(arrived);
    if ((ready = __atomic_load_n(&head, __ATOMIC_ACQUIRE) - from)) break;
    const int status = os_driver_queue_wait(arrived, mark, call);
    if (status < 0) return status;
  }
  if (ready > request->out_size) ready = request->out_size;
  for (uint32_t done = 0; done < ready; ) {
    const uint32_t at = (from + done) % ring_size, part = ready - done < ring_size - at ? ready - done : ring_size - at;
    const int stored = os_driver_store(call, done, ring + at, part);
    if (stored < 0) return stored;
    done += part;
  }
  __atomic_store_n(&tail, from + ready, __ATOMIC_RELEASE);
  if (__atomic_load_n(&stalled, __ATOMIC_ACQUIRE) && pull()) {
    __atomic_store_n(&stalled, false, __ATOMIC_RELEASE);
    usb_serial_jtag_ll_ena_intr_mask(USB_SERIAL_JTAG_INTR_SERIAL_OUT_RECV_PKT);
  }
  return OS_OK;
}

int send(const os_request* request, os_driver_call* call) {
  if (request->in_size > SERIAL_BLOCK) return OS_E_TOO_BIG;
  uint8_t part[256];                  // стек ядра у потока клиента невелик
  for (uint32_t done = 0; done < request->in_size; ) {
    const uint32_t left = request->in_size - done, size = left < sizeof part ? left : sizeof part;
    const int got = os_driver_fetch(call, done, part, size);
    if (got < 0) return got;
    write(1, part, size);
    done += size;
  }
  usb_serial_jtag_ll_txfifo_flush();  // отдать компьютеру и неполный пакет
  return OS_OK;
}

int handle(void*, const os_request* request, os_driver_call* call) {
  if (request->code == OS_CODE_DISCONNECT) {
    uint32_t mine = request->client;
    __atomic_compare_exchange_n(&owner, &mine, 0, false, __ATOMIC_ACQ_REL, __ATOMIC_RELAXED);
    return OS_OK;
  }
  uint32_t nobody = 0;
  if (!__atomic_compare_exchange_n(&owner, &nobody, request->client, false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE) && nobody != request->client) return OS_E_DENIED;
  switch (request->code) {
    case SERIAL_READ: return read(request, call);
    case SERIAL_WRITE: return send(request, call);
  }
  return OS_E_NO_OPERATION;
}

}  // namespace

extern "C" int driver_start() {
  arrived = os_driver_queue_new();
  if (!arrived) return OS_E_NO_MEMORY;
  intr_handle_t line;
  if (esp_intr_alloc(ETS_USB_SERIAL_JTAG_INTR_SOURCE, 0, on_packet, nullptr, &line) != ESP_OK) return OS_E_IO;
  usb_serial_jtag_ll_clr_intsts_mask(USB_SERIAL_JTAG_INTR_SERIAL_OUT_RECV_PKT);
  usb_serial_jtag_ll_ena_intr_mask(USB_SERIAL_JTAG_INTR_SERIAL_OUT_RECV_PKT);
  return os_driver_provide("serial.usb", handle, nullptr);
}
