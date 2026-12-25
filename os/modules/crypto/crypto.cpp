// Драйвер: блоки шифрования ESP32-S31. AES с DMA и блок RSA ведёт ESP-IDF, регистры блока кривых — сам драйвер. Теми же
// блоками ядро пользуется для Wi-Fi, и очередь к каждому у нас с ним общая.
#include <cstring>
#include <initializer_list>
#include <utility>
#include "crypto.h"
#include "os_driver.h"
#include "aes/esp_aes_gcm.h"
#include "esp_crypto_lock.h"
#include "esp_crypto_periph_clk.h"
#include "esp_heap_caps.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "hal/ecc_ll.h"
#define MBEDTLS_DECLARE_PRIVATE_IDENTIFIERS   // без этого ключа библиотека прячет действия с большими числами
#include "mbedtls/private/bignum.h"

namespace {

SemaphoreHandle_t busy;
uint8_t* data;             // во внутренней памяти: DMA блока AES работает с ней напрямую
uint8_t* open_part;
esp_gcm_context gcm;

// Обычный memset перед концом работы компилятор вправе выбросить: «всё равно никто не прочтёт». С volatile — не вправе.
void wipe(void* what, size_t size) {
  volatile uint8_t* p = static_cast<volatile uint8_t*>(what);
  while (size--) *p++ = 0;
}

// Блок эллиптических кривых: один на всех, и перед работой его включают.
class Curves {
 public:
  Curves() { esp_crypto_ecc_lock_acquire(); esp_crypto_ecc_enable_periph_clk(true); }
  ~Curves() {
    write(nullptr, nullptr, nullptr, 0);   // после работы там не должно остаться чужих секретов
    esp_crypto_ecc_enable_periph_clk(false);
    esp_crypto_ecc_lock_release();
  }
  void write(const uint8_t* k, const uint8_t* x, const uint8_t* y, uint32_t size) {
    static constexpr uint8_t zero[48] = {};
    for (const auto [where, what] : {std::pair{ECC_PARAM_K, k}, {ECC_PARAM_PX, x}, {ECC_PARAM_PY, y}}) {
      ecc_ll_write_param(where, zero, sizeof zero);
      if (what) ecc_ll_write_param(where, what, size);
    }
  }
  template <ecc_mode_t mode> void run(uint32_t size, bool secret) {
    if (size == 48) ecc_ll_set_curve(ECC_CURVE_SECP384R1);
    else ecc_ll_set_curve(ECC_CURVE_SECP256R1);
    ecc_ll_set_mode(mode);
    ecc_ll_enable_constant_time_point_mul(secret);
    ecc_ll_clear_interrupt();
    ecc_ll_start_calc();
    while (!ecc_ll_is_calc_finished()) {}
  }
};

int point(uint32_t size, bool secret, const os_request* request, os_driver_call* call) {
  if ((size != 32 && size != 48) || request->in_size != 3 * size || request->out_size < 2 * size) return OS_E_BAD_VALUE;
  uint8_t in[3 * 48], out[2 * 48];
  int status = os_driver_fetch(call, 0, in, 3 * size);
  if (status < 0) return status;
  {
    Curves curves;
    curves.write(in, in + size, in + 2 * size, size);
    curves.run<ECC_MODE_POINT_MUL>(size, secret);
    ecc_ll_read_param(ECC_PARAM_PX, out, size);
    ecc_ll_read_param(ECC_PARAM_PY, out + size, size);
  }
  wipe(in, sizeof in);
  status = os_driver_store(call, 0, out, 2 * size);
  wipe(out, sizeof out);
  return status < 0 ? status : OS_OK;
}

int inverse(uint32_t size, bool prime, const os_request* request, os_driver_call* call) {
  if ((size != 32 && size != 48) || request->in_size != size || request->out_size < size) return OS_E_BAD_VALUE;
  static constexpr uint8_t one[48] = {1};
  uint8_t number[48];
  int status = os_driver_fetch(call, 0, number, size);
  if (status < 0) return status;
  {
    Curves curves;
    ecc_ll_set_mod_base(prime ? ECC_MOD_P : ECC_MOD_N);
    curves.write(nullptr, one, number, size);     // блок делит X на Y
    curves.run<ECC_MODE_INVERSE_MUL>(size, true);
    ecc_ll_read_param(ECC_PARAM_PY, number, size);
  }
  status = os_driver_store(call, 0, number, size);
  wipe(number, sizeof number);
  return status < 0 ? status : OS_OK;
}

// Блоку RSA нужно ещё одно число: R² по модулю n, где R = 2^(32·words). Делением, как в ESP-IDF, на 4096 разрядов уходит
// 50 мс, а так — единицы. Начинаем с R по модулю n: старший разряд у n — единица, поэтому это просто R − n. Дальше
// 32 удвоения умножают на 2^32, а умножение Монтгомери само на себя удваивает набранную степень двойки.
void subtract(uint32_t* a, const uint32_t* n, uint32_t words) {
  uint32_t borrow = 0;
  for (uint32_t i = 0; i < words; ++i) {
    const uint64_t d = static_cast<uint64_t>(a[i]) - n[i] - borrow;
    a[i] = d;
    borrow = d >> 63;
  }
}
void reduce(uint32_t* a, const uint32_t* n, uint32_t words, bool carry) {   // a меньше 2n; carry — разряд сверх words
  uint32_t i = words;
  while (!carry && i && a[i - 1] == n[i - 1]) --i;
  if (carry || !i || a[i - 1] > n[i - 1]) subtract(a, n, words);
}
void shift_word(uint32_t* a, const uint32_t* n, uint32_t words) {           // a · 2^32
  for (int bit = 0; bit < 32; ++bit) {
    uint32_t carry = 0;
    for (uint32_t i = 0; i < words; ++i) {
      const uint32_t next = a[i] >> 31;
      a[i] = a[i] << 1 | carry;
      carry = next;
    }
    reduce(a, n, words, carry);
  }
}
void square(uint32_t* a, const uint32_t* n, uint32_t words, uint32_t helper, uint32_t* t) {   // a · a / R; t — words + 2 слова
  memset(t, 0, (words + 2) * 4);
  for (uint32_t i = 0; i < words; ++i) {
    uint64_t sum = 0;
    for (uint32_t j = 0; j < words; ++j) { sum = static_cast<uint64_t>(a[i]) * a[j] + t[j] + (sum >> 32); t[j] = sum; }
    sum = static_cast<uint64_t>(t[words]) + (sum >> 32);
    t[words] = sum;
    t[words + 1] = sum >> 32;
    const uint32_t m = t[0] * helper;
    sum = static_cast<uint64_t>(m) * n[0] + t[0];
    for (uint32_t j = 1; j < words; ++j) { sum = static_cast<uint64_t>(m) * n[j] + t[j] + (sum >> 32); t[j - 1] = sum; }
    sum = static_cast<uint64_t>(t[words]) + (sum >> 32);
    t[words - 1] = sum;
    t[words] = t[words + 1] + static_cast<uint32_t>(sum >> 32);
  }
  memcpy(a, t, words * 4);
  reduce(a, n, words, t[words]);
}
bool make_r2(uint32_t* r2, const uint32_t* n, uint32_t words, uint32_t* t) {
  if (!(n[words - 1] >> 31) || !(n[0] & 1)) return false;
  uint32_t inverse = n[0];                                                  // обратное к n по модулю 2^32: верных разрядов
  for (int i = 0; i < 4; ++i) inverse *= 2 - n[0] * inverse;                // сначала три, и каждый раз их вдвое больше
  memset(r2, 0, words * 4);
  subtract(r2, n, words);
  uint32_t bit = 31 - __builtin_clz(words);
  shift_word(r2, n, words);
  while (bit--) {
    square(r2, n, words, -inverse, t);
    if (words >> bit & 1) shift_word(r2, n, words);
  }
  return true;
}

int power(uint32_t size, uint32_t exponent, const os_request* request, os_driver_call* call) {
  if (!size || size > CRYPTO_POWER_LIMIT || size % 4 || exponent < 3 || request->in_size != 2 * size || request->out_size < size) return OS_E_BAD_VALUE;
  mbedtls_mpi x, e, n, r2;
  mbedtls_mpi_init(&x); mbedtls_mpi_init(&e); mbedtls_mpi_init(&n); mbedtls_mpi_init(&r2);
  xSemaphoreTake(busy, portMAX_DELAY);
  int status = os_driver_fetch(call, 0, data, 2 * size);
  if (status >= 0) {
    // Обычная функция библиотеки кладёт число ровно в столько слов, сколько просят, — и блоку нужно столько же.
    uint32_t* const spare = reinterpret_cast<uint32_t*>(data + 2 * size);
    if (make_r2(spare, reinterpret_cast<const uint32_t*>(data + size), size / 4, spare + size / 4) &&
        mbedtls_mpi_read_binary_le(&r2, reinterpret_cast<const uint8_t*>(spare), size)) mbedtls_mpi_free(&r2);  // нет — сделает сама
    const bool good = !mbedtls_mpi_read_binary_le(&x, data, size) && !mbedtls_mpi_read_binary_le(&n, data + size, size) &&
                      !mbedtls_mpi_read_binary_le(&e, reinterpret_cast<const uint8_t*>(&exponent), sizeof exponent) &&
                      !mbedtls_mpi_exp_mod(&x, &x, &e, &n, &r2) && !mbedtls_mpi_write_binary_le(&x, data, size);
    status = good ? os_driver_store(call, 0, data, size) : OS_E_BAD_VALUE;
  }
  xSemaphoreGive(busy);
  mbedtls_mpi_free(&x); mbedtls_mpi_free(&e); mbedtls_mpi_free(&n); mbedtls_mpi_free(&r2);
  return status < 0 ? status : OS_OK;
}

// Библиотека отдаёт DMA часть данных прямо из своего стека и, если стек не во внутренней памяти, останавливает ОС. А потоки служб
// работают в ядре на стеках в PSRAM. Поэтому AES считает отдельная задача со стеком во внутренней памяти: один заказ за раз.
struct Order { const crypto_record* record; bool seal; uint32_t size; uint8_t* tag; int status; } order;  // под замком busy
SemaphoreHandle_t ordered, ready;

void counter(void*) {
  for (;;) {
    xSemaphoreTake(ordered, portMAX_DELAY);
    const crypto_record& r = *order.record;
    esp_aes_gcm_init(&gcm);
    order.status = esp_aes_gcm_setkey(&gcm, 0, r.key, r.key_size * 8);
    // Итог ложится на место исходных данных: блок пишет байт только после того, как его прочёл.
    if (!order.status) order.status = esp_aes_gcm_crypt_and_tag(&gcm, order.seal ? ESP_AES_ENCRYPT : ESP_AES_DECRYPT, order.size, r.nonce, sizeof r.nonce, open_part, r.aad_size, data, data, CRYPTO_TAG, order.tag);
    esp_aes_gcm_free(&gcm);
    wipe(&gcm, sizeof gcm);
    xSemaphoreGive(ready);
  }
}
int count(const crypto_record& r, bool seal, uint32_t size, uint8_t* tag) {
  order = {&r, seal, size, tag, 0};
  xSemaphoreGive(ordered);
  xSemaphoreTake(ready, portMAX_DELAY);
  return order.status ? OS_E_IO : OS_OK;
}

int record(bool seal, const os_request* request, os_driver_call* call) {
  crypto_record r;
  int status = os_driver_fetch(call, 0, &r, sizeof r);
  if (status < 0) return status;
  if (status != sizeof r || (r.key_size != 16 && r.key_size != 32) || r.aad_size > CRYPTO_AAD_LIMIT) { wipe(&r, sizeof r); return OS_E_BAD_VALUE; }
  const uint32_t start = sizeof r + r.aad_size, tag_in = seal ? 0 : CRYPTO_TAG, tag_out = CRYPTO_TAG - tag_in;
  const uint32_t size = request->in_size - start - tag_in;    // если не хватает, получится огромное число
  if (request->in_size < start + tag_in || !size || size > CRYPTO_DATA_LIMIT || request->out_size < size + tag_out) { wipe(&r, sizeof r); return OS_E_BAD_VALUE; }

  uint8_t tag[CRYPTO_TAG];
  bool genuine = true;
  xSemaphoreTake(busy, portMAX_DELAY);     // буфер один на всех
  if ((status = os_driver_fetch(call, sizeof r, open_part, r.aad_size)) >= 0) status = os_driver_fetch(call, start, data, size + tag_in);
  if (status >= 0) {
    if (tag_in) memcpy(tag, data + size, CRYPTO_TAG);
    if (seal) status = count(r, true, size, tag);
    else {
      uint8_t right[CRYPTO_TAG];
      status = count(r, false, size, right);
      uint8_t different = 0;
      for (uint32_t i = 0; i < CRYPTO_TAG; ++i) different |= right[i] ^ tag[i];     // время не подсказывает, на каком байте разошлось
      genuine = !different;
    }
    if (status == OS_OK && genuine) {
      if (seal) memcpy(data + size, tag, CRYPTO_TAG);
      const int stored = os_driver_store(call, 0, data, size + tag_out);
      if (stored < 0) status = stored;
    }
    memset(data, 0, size);
  }
  xSemaphoreGive(busy);
  wipe(&r, sizeof r);
  if (status < 0) return status;
  os_driver_result(call, genuine, 0, 0, 0);
  return OS_OK;
}

int handle(void*, const os_request* request, os_driver_call* call) {
  switch (request->code) {
    case OS_CODE_DISCONNECT: return OS_OK;
    case CRYPTO_POINT: return point(request->arg[0], request->arg[1] != CRYPTO_NOT_SECRET, request, call);
    case CRYPTO_INVERSE: return inverse(request->arg[0], request->arg[1] == CRYPTO_BY_PRIME, request, call);
    case CRYPTO_POWER: return power(request->arg[0], request->arg[1], request, call);
    case CRYPTO_SEAL: return record(true, request, call);
    case CRYPTO_OPEN: return record(false, request, call);
    default: return OS_E_NO_OPERATION;
  }
}

}  // namespace

extern "C" int driver_start() {
  busy = xSemaphoreCreateMutex();
  ordered = xSemaphoreCreateBinary();
  ready = xSemaphoreCreateBinary();
  data = static_cast<uint8_t*>(heap_caps_aligned_alloc(64, (CRYPTO_DATA_LIMIT + CRYPTO_TAG + 63) & ~63u, MALLOC_CAP_INTERNAL | MALLOC_CAP_DMA));
  open_part = static_cast<uint8_t*>(heap_caps_aligned_alloc(64, CRYPTO_AAD_LIMIT, MALLOC_CAP_INTERNAL | MALLOC_CAP_DMA));
  if (!busy || !ordered || !ready || !data || !open_part) return OS_E_NO_MEMORY;
  if (xTaskCreatePinnedToCore(counter, "crypto", 4096, nullptr, 15, nullptr, tskNO_AFFINITY) != pdPASS) return OS_E_NO_MEMORY;
  return os_driver_provide("crypto", handle, nullptr);
}
