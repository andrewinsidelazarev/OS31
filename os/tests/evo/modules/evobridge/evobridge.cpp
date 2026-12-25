// Мост для проверки драйверов Evo на плате, к которой Evo не подключена.
//
// Программа OS.SPG работает в эмуляторе Z80 на ПК. Каждый её обмен по SPI приходит сюда по кабелю USB, и мост
// повторяет его на настоящей линии: ведущим служит второй контроллер SPI того же чипа, а выводы — те самые, на
// которых ведомый драйвера evospi. Проводов не нужно: сигнал идёт с вывода обратно в чип через матрицу GPIO.
//
//   ПК → плата:  [B7][номер][признаки][длина LE16][байты MOSI][сумма]
//   плата → ПК:  [B7][номер][длина LE16][байты MISO][сумма] — если просили
// Журнал ОС идёт по тому же кабелю, и его буквы попадают в середину ответа. Поэтому ответ передаётся по три бита в
// байте, числами F8…FF: в тексте UTF-8 таких байтов не бывает, и ПК отделяет одно от другого.
#include "evo_spi.h"
#include "os_driver.h"
#include <cstring>
#include <unistd.h>
#include <initializer_list>
#include "driver/gpio.h"
#include "driver/spi_master.h"
#include "esp_heap_caps.h"
#include "esp_rom_gpio.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "soc/gpio_sig_map.h"
#include "soc/reg_base.h"
#include "soc/usb_serial_jtag_struct.h"
#define USB_SERIAL_JTAG (*reinterpret_cast<usb_serial_jtag_dev_t*>(DR_REG_USB_SERIAL_JTAG_BASE))  // ядро это имя драйверам не даёт
#include "hal/usb_serial_jtag_ll.h"

namespace {

enum : uint8_t { mark = 0xB7, want_answer = 1, answer_again = 2 };
constexpr size_t limit = 8208;
constexpr int64_t patience = 200000;         // мкс: столько ждать продолжения посылки
constexpr int64_t usb_patience = 150000;     // и столько — пока компьютер заберёт прежние байты

spi_device_handle_t master;
gpio_num_t select_line;
uint8_t *out, *in, *answer;
size_t answer_size;
uint32_t transactions;

bool receive(uint8_t* to, size_t size) {
  const int64_t end = esp_timer_get_time() + patience;
  while (size) {
    const int part = usb_serial_jtag_ll_read_rxfifo(to, size);
    to += part;
    size -= part;
    if (!part && esp_timer_get_time() > end) return false;
  }
  return true;
}
void transmit(const uint8_t* data, size_t size) {
  uint8_t part[63];
  size_t ready = 0;
  uint32_t bits = 0;
  int count = 0;
  for (size_t i = 0; i < size || count > 0;) {
    if (count < 3) {                         // последние три бита дополнены нулями
      bits = bits << 8 | (i < size ? data[i] : 0);
      if (i++ < size) count += 8;
      else { bits >>= 8 - (3 - count); count = 3; }
    }
    while (count >= 3 && ready < sizeof part) { count -= 3; part[ready++] = static_cast<uint8_t>(0xF8 | (bits >> count & 7)); }
    if (ready < sizeof part && (i < size || count > 0)) continue;
    // Не через write(): тот молча выбрасывает байты, если компьютер 50 мс их не забирал. С журналом байты могут чередоваться, но ПК
    // их различает: у ответа они все больше F7, а в тексте таких нет.
    const int64_t end = esp_timer_get_time() + usb_patience;
    for (size_t at = 0; at < ready && esp_timer_get_time() < end;) {
      if (usb_serial_jtag_ll_txfifo_writable()) usb_serial_jtag_ll_write_txfifo(part + at++, 1);
    }
    usb_serial_jtag_ll_txfifo_flush();
    ready = 0;
  }
}
uint8_t sum(const uint8_t* data, size_t size) {
  uint8_t value = 0;
  while (size--) value += *data++;
  return value;
}

void transact(size_t size) {
  spi_transaction_t work = {};
  work.length = size * 8;
  work.tx_buffer = out;
  work.rx_buffer = in;
  gpio_set_level(select_line, 0);
  spi_device_transmit(master, &work);
  gpio_set_level(select_line, 1);
  // Ведомый выдаёт бит сразу после фронта SCK. TS-Config берёт бит по самому фронту, а ведущий S31 первых ревизий —
  // на полтакта позже, когда на линии уже следующий. Поэтому всё принятое сдвинуто на бит: сдвинуть обратно.
  uint8_t last = 0xFF;
  for (size_t i = 0; i < size; ++i) {
    const uint8_t now = in[i];
    in[i] = static_cast<uint8_t>(last << 7 | now >> 1);
    last = now;
  }
  ++transactions;
}

void run(void*) {
  int64_t rest = esp_timer_get_time(), heard = rest;
  for (;;) {
    const int64_t now = esp_timer_get_time();
    if (now - heard > 5000 || now - rest > 50000) {  // обмена нет или он идёт долго: дать поработать остальным
      vTaskDelay(1);
      rest = esp_timer_get_time();
    }
    uint8_t head[5];
    if (!usb_serial_jtag_ll_read_rxfifo(head, 1)) continue;
    heard = now;
    if (head[0] != mark || !receive(head + 1, 4)) continue;
    const size_t size = head[3] | head[4] << 8;
    uint8_t check;
    if (size > limit || !receive(out, size) || !receive(&check, 1) || check != sum(out, size)) continue;
    if (!(head[2] & answer_again)) {
      transact(size);
      answer[0] = mark; answer[1] = head[1]; answer[2] = head[3]; answer[3] = head[4];
      memcpy(answer + 4, in, size);
      answer[4 + size] = sum(in, size);
      answer_size = size + 5;
    }
    if (head[2]) transmit(answer, answer_size);
  }
}

int handle(void*, const os_request* request, os_driver_call* call) {
  if (request->code != OS_CODE_DISCONNECT) os_driver_result(call, transactions, 0, 0, 0);
  return OS_OK;
}

}  // namespace

extern "C" int driver_start() {
  const bool second = os_driver_board("evo.spi") == 2;  // ведомый — SPI2, значит, ведущий — SPI3; и наоборот
  const spi_host_device_t host = second ? SPI3_HOST : SPI2_HOST;
  const auto pin = [](const char* name) { return static_cast<gpio_num_t>(os_driver_board(name)); };
  const gpio_num_t mosi = pin("evo.mosi"), sck = pin("evo.sck"), miso = pin("evo.miso");
  select_line = pin("evo.cs");
  for (uint8_t** place : {&out, &in, &answer}) {
    *place = static_cast<uint8_t*>(heap_caps_aligned_alloc(64, (limit + 5 + 63) & ~63, MALLOC_CAP_INTERNAL | MALLOC_CAP_DMA));
    if (!*place) return OS_E_NO_MEMORY;
  }
  // Выводы драйверу ведущего не называем: он настроил бы их под себя и отобрал бы у ведомого.
  spi_bus_config_t bus = {};
  bus.mosi_io_num = bus.miso_io_num = bus.sclk_io_num = bus.quadwp_io_num = bus.quadhd_io_num = -1;
  bus.data4_io_num = bus.data5_io_num = bus.data6_io_num = bus.data7_io_num = -1;
  bus.max_transfer_sz = limit;
  spi_device_interface_config_t device = {};
  device.clock_speed_hz = 14'000'000;                   // как у TS-Config
  device.spics_io_num = -1;
  device.queue_size = 1;
  device.flags = SPI_DEVICE_NO_DUMMY;
  if (spi_bus_initialize(host, &bus, SPI_DMA_CH_AUTO) != ESP_OK || spi_bus_add_device(host, &device, &master) != ESP_OK) return OS_E_IO;
  gpio_set_level(select_line, 1);
  for (const gpio_num_t line : {select_line, mosi, sck}) gpio_set_direction(line, GPIO_MODE_INPUT_OUTPUT);
  esp_rom_gpio_connect_out_signal(sck, second ? SPI3_CK_PAD_OUT_IDX : SPI2_CK_PAD_OUT_IDX, false, false);
  esp_rom_gpio_connect_out_signal(mosi, second ? SPI3_D_PAD_OUT_IDX : SPI2_D_PAD_OUT_IDX, false, false);
  esp_rom_gpio_connect_in_signal(miso, second ? SPI3_Q_PAD_IN_IDX : SPI2_Q_PAD_IN_IDX, false);
  gpio_set_pull_mode(miso, GPIO_PULLUP_ONLY);
  if (xTaskCreatePinnedToCore(run, "evobridge", 4096, nullptr, 10, nullptr, 0) != pdPASS) return OS_E_NO_MEMORY;
  return os_driver_provide("evo.bridge", handle, nullptr);
}
