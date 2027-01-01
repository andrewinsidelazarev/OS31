#pragma once
#include <stdint.h>

namespace gpu {
// FREE (0x10) — десятиразрядное число в коде Грея. При сбое линии
// даже нижние разряды могут быть неверными. Прежде чем писать, читаем
// дважды вместе с VERSION. За время проверки очередь только убывает.
inline unsigned free_words(uint32_t value) {
  if (value >= 1024) return 0;
  value ^= value >> 1;
  value ^= value >> 2;
  value ^= value >> 4;
  value ^= value >> 8;
  return value <= 512 ? value : 0;
}

// Один вызов из screen вместо двух чтений и записи на каждые 512 слов.
// Не спим под замком линии. Если ускоритель занят, возвращаемся в screen.
template<class Read, class Write>
int send(unsigned words, unsigned& done, Read read, Write write) {
  done = 0;
  while (done < words) {
    unsigned free = 512;
    for (unsigned i = 0; i < 2; ++i) {
      uint32_t version, gray;
      const int status = read(version, gray);
      if (status != 0) return status;
      if (version >> 24 != 0x10) return 0;
      const unsigned n = free_words(gray);
      if (n < free) free = n;
    }
    if (free < 128 && free < words - done) break;
    while (free && done < words) {
      unsigned count = words - done;
      if (count > free) count = free;
      if (count > 256) count = 256;
      const int status = write(done, count);
      if (status != 0) return status;
      done += count;
      free -= count;
    }
  }
  return 0;
}
}  // namespace gpu
