#include <initializer_list>
#include "queue.hpp"

// Те же расчёт свободного места и деление на обмены, что на плате.
extern "C" __declspec(dllexport) int check_queue() {
  for (unsigned n = 0; n < 1024; ++n) {
    if (gpu::free_words(n ^ (n >> 1)) != (n <= 512 ? n : 0)) return 1;
  }
  if (gpu::free_words(0x80000001u) != 0) return 2;
  for (unsigned cap = 0; cap <= 512; ++cap) {
    for (unsigned request : {1u, 57u, 128u, 511u, 512u, 1027u, 2048u}) {
      unsigned words = 0, calls = 0, left = 0, written = 0;
      const auto read = [&](uint32_t& v, uint32_t& gray) {
        v = 0x1001000B;
        left = cap;
        // Одно из двух чтений переоценивает доступное место.
        const unsigned n = ++calls % 2 == request % 2 ? cap : 512;
        gray = n ^ (n >> 1);
        return 0;
      };
      const auto write = [&](unsigned offset, unsigned count) {
        if (offset != written || !count || count > 256 || count > left) return -1;
        written += count;
        left -= count;
        return 0;
      };
      if (gpu::send(request, words, read, write)) return 3;
      if (words != written || words != (cap < 128 && request > cap ? 0u : request)) return 4;
    }
  }
  for (int fault = 1; fault <= 3; ++fault) {
    unsigned done = 0, calls = 0;
    const int result = gpu::send(2048, done, [&](uint32_t& v, uint32_t& gray) {
      v = ++calls == 3 && fault == 1 ? 0x01000000 : 0x1001000B;
      gray = 768;
      return calls == 3 && fault == 2 ? -7 : 0;
    }, [&](unsigned at, unsigned) { return at == 512 && fault == 3 ? -7 : 0; });
    if (done != 512 || result != (fault == 1 ? 0 : -7)) return 5;
  }
  return 0;
}
