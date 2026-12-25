// Драйвер crypto на настоящей плате: ответы сверяются с tests/crypto/reference.py, время — в журнал.
// Это служба: драйвер программам закрыт. Сколько ответов неверны, она говорит программе check.
#include <cstring>
#include <initializer_list>
#include "answers.h"
#include "crypto.h"
#include "os.h"

static int crypto;
static uint32_t took, genuine;
static int ask(uint32_t code, uint32_t arg, const void* in, uint32_t in_size, void* out, uint32_t out_size, uint32_t arg1 = 0) {
  os_call c = {};
  c.code = code;
  c.arg[0] = arg; c.arg[1] = arg1;
  c.in = in; c.in_size = in_size;
  c.out = out; c.out_size = out_size;
  c.timeout_ms = 5000;
  const uint64_t start = os_clock_us();
  const int status = os_do_call(crypto, &c);
  took = os_clock_us() - start;
  genuine = c.ret[0];
  return status;
}

static uint8_t order[sizeof(crypto_record) + CRYPTO_AAD_LIMIT + CRYPTO_DATA_LIMIT + CRYPTO_TAG], result[CRYPTO_DATA_LIMIT + CRYPTO_TAG];
static uint32_t prepare(const uint8_t* key, uint32_t key_size, const uint8_t* nonce, const uint8_t* aad, uint32_t aad_size, const uint8_t* data, uint32_t size, const uint8_t* tag) {
  crypto_record r = {};
  memcpy(r.key, key, key_size);
  memcpy(r.nonce, nonce, 12);
  r.key_size = key_size;
  r.aad_size = aad_size;
  memcpy(order, &r, sizeof r);
  memcpy(order + sizeof r, aad, aad_size);
  memmove(order + sizeof r + aad_size, data, size);
  if (tag) memcpy(order + sizeof r + aad_size + size, tag, 16);
  return sizeof r + aad_size + size + (tag ? 16 : 0);
}

int main() {
  const int port = os_serve("cryptocheck");
  crypto = os_open("crypto");
  unsigned wrong = 0;
  for (const PointAnswer& p : points) {
    uint8_t out[96] = {};
    const int status = ask(CRYPTO_POINT, p.size, p.in, 3 * p.size, out, 2 * p.size);
    const bool right = status == OS_OK && !memcmp(out, p.out, 2 * p.size);
    wrong += !right;
    const uint32_t secret = took;
    memset(out, 0, sizeof out);
    const bool open = ask(CRYPTO_POINT, p.size, p.in, 3 * p.size, out, 2 * p.size, CRYPTO_NOT_SECRET) == OS_OK && !memcmp(out, p.out, 2 * p.size);
    wrong += !open;
    os_print(OS_LOG_INFO, "point %u: status %d, secret %s, %lu us, not secret %s, %lu us", p.size * 8, status, right ? "right" : "WRONG", static_cast<unsigned long>(secret), open ? "right" : "WRONG", static_cast<unsigned long>(took));
  }
  for (const InverseAnswer& a : inverses) {
    uint8_t out[48] = {};
    const int status = ask(CRYPTO_INVERSE, a.size, a.in, a.size, out, a.size, a.prime);
    const bool right = status == OS_OK && !memcmp(out, a.out, a.size);
    wrong += !right;
    os_print(OS_LOG_INFO, "inverse %u by %s: status %d, %s, %lu us", a.size * 8, a.prime ? "prime" : "order", status, right ? "right" : "WRONG", static_cast<unsigned long>(took));
  }
  for (const PowerAnswer& a : powers) {
    static uint8_t out[512];
    const int status = ask(CRYPTO_POWER, a.size, a.in, 2 * a.size, out, a.size, a.exponent);
    const bool right = status == OS_OK && !memcmp(out, a.out, a.size);
    wrong += !right;
    os_print(OS_LOG_INFO, "power %u: status %d, %s, %lu us", a.size * 8, status, right ? "right" : "WRONG", static_cast<unsigned long>(took));
  }
  for (const RecordAnswer& a : records) {
    uint32_t size = prepare(a.key, a.key_size, a.nonce, a.aad, a.aad_size, a.data, a.size, nullptr);
    int status = ask(CRYPTO_SEAL, 0, order, size, result, a.size + 16);
    const bool sealed = status == OS_OK && !memcmp(result, a.cipher, a.size) && !memcmp(result + a.size, a.tag, 16);
    size = prepare(a.key, a.key_size, a.nonce, a.aad, a.aad_size, a.cipher, a.size, a.tag);
    status = ask(CRYPTO_OPEN, 0, order, size, result, a.size);
    const bool opened = status == OS_OK && genuine == 1 && !memcmp(result, a.data, a.size);
    order[size - 1] ^= 1;
    memset(result, 0x55, sizeof result);
    status = ask(CRYPTO_OPEN, 0, order, size, result, a.size);
    const bool refused = status == OS_OK && genuine == 0 && result[0] == 0x55;
    wrong += !sealed + !opened + !refused;
    os_print(OS_LOG_INFO, "record AES-%u, %u bytes: %s, %s, spoiled one %s", a.key_size * 8, a.size, sealed ? "sealed" : "SEALED WRONG", opened ? "opened" : "OPENED WRONG", refused ? "refused" : "ACCEPTED");
  }
  static uint8_t data[CRYPTO_DATA_LIMIT];
  for (const uint32_t size : {16u, 64u, 256u, 1024u, 4096u, 16384u}) {
    uint32_t best = ~0u;
    for (int i = 0; i < 20; ++i) {
      ask(CRYPTO_SEAL, 0, order, prepare(records[0].key, 16, records[0].nonce, records[0].aad, 5, data, size, nullptr), result, size + 16);
      if (took < best) best = took;
    }
    os_print(OS_LOG_INFO, "seal %lu bytes: %lu us", static_cast<unsigned long>(size), static_cast<unsigned long>(best));
  }
  os_print(OS_LOG_INFO, "done, wrong: %u", wrong);
  for (;;) {
    os_request r;
    const uint32_t answer[4] = {wrong};
    if (os_receive(port, &r, nullptr, 0, OS_FOREVER) == OS_OK && r.token) os_reply(r.token, OS_OK, answer, nullptr, 0);
  }
}
