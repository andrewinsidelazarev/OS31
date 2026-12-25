// Кольцо принятых кадров под нагрузкой: один поток кладёт, другой забирает и засыпает, как служба net.
#include <chrono>
#include <condition_variable>
#include <mutex>
#include <thread>
#include <vector>
#include "ring.hpp"

struct Result { uint32_t put, lost, taken, wrong, calls, asleep; };  // asleep — уснули навсегда: кадры есть, а не позвали

extern "C" __declspec(dllexport) void ring_test(uint32_t milliseconds, uint32_t ring_size, uint32_t seed, Result* result) {
  std::vector<uint8_t> memory(ring_size);
  Ring ring;
  ring.begin(memory.data(), ring_size);
  *result = {};
  std::mutex mutex;
  std::condition_variable changed;
  bool called = false, over = false;
  std::atomic<uint32_t> placed = 0;               // последний принятый кольцом кадр
  const auto next = [](uint32_t& x) { x ^= x << 13; x ^= x >> 17; x ^= x << 5; return x; };
  const auto spin = [](uint32_t turns) { for (volatile uint32_t i = 0; i < turns; i = i + 1) {} };

  std::thread writer([&] {
    uint8_t frame[1514];
    uint32_t random = seed | 1, number = 0;
    const auto end = std::chrono::steady_clock::now() + std::chrono::milliseconds(milliseconds);
    while (std::chrono::steady_clock::now() < end) {
      const uint32_t length = 14 + next(random) % (sizeof frame - 13);
      memset(frame, static_cast<uint8_t>(number + 1), length);
      memcpy(frame, &++number, 4);
      memcpy(frame + 4, &length, 4);
      bool call;
      if (ring.put(frame, length, call)) {
        ++result->put;
        placed = number;
        if (call) { { std::lock_guard lock(mutex); called = true; ++result->calls; } changed.notify_one(); }
      } else {
        ++result->lost;
      }
      // Паузы разные: читатель то не успевает, то спит, то как раз засыпает.
      const uint32_t dice = next(random) % 16;
      spin(!dice ? next(random) % 40000 : dice < 8 ? next(random) % 400 : 0);
    }
    { std::lock_guard lock(mutex); over = true; }
    changed.notify_one();
  });

  uint32_t last = 0;
  for (;;) {
    uint32_t size, count;
    const uint8_t* const frames = ring.take(16384, size, count);
    if (!count) {
      std::unique_lock lock(mutex);
      if (over && !called) break;
      if (!changed.wait_for(lock, std::chrono::milliseconds(300), [&] { return called || over; }) && placed != last) { ++result->asleep; continue; }
      called = false;
      continue;
    }
    for (uint32_t at = 0; at < size;) {
      const uint32_t length = frames[at] | frames[at + 1] << 8;
      uint32_t number, told;
      memcpy(&number, frames + at + 2, 4);
      memcpy(&told, frames + at + 6, 4);
      bool good = told == length && number > last;
      for (uint32_t i = 8; i < length; ++i) good &= frames[at + 2 + i] == static_cast<uint8_t>(number);
      result->wrong += !good;
      last = number;
      ++result->taken;
      at += (length + 2 + 3) & ~3u;
    }
    ring.drop(size);
  }
  writer.join();
}
