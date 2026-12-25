// Очередь принятого из эфира: один поток кладёт (задача Wi-Fi или Bluetooth), другой забирает (служба).
//
// Кадры лежат в кольце ровно в том виде, в каком их ждёт служба (link.h, hci.h): длина и сам кадр, запись кратна четырём.
// Поэтому пачку отдаём одним копированием. Запись, которой не хватило места до конца кольца, начинается с начала, а
// на прежнем месте остаётся метка skip.
//
// Звать службу на каждый кадр дорого, поэтому кольцо помнит, голодна ли она: забрала всё и ждёт. Первый же кадр
// после этого велит её позвать, следующие — уже нет: проснётся и заберёт все. Ошибка здесь останавливает приём
// навсегда: в кольце кадры, служба спит, а звать её никто не собирается. Проверка — tests/net/test_ring.py.
#pragma once
#include <atomic>
#include <cstdint>
#include <cstring>

class Ring {
 public:
  void begin(uint8_t* memory, uint32_t size) { memory_ = memory; size_ = size; }  // размер кратен четырём

  // Положить кадр. false — места нет, кадр пропал. call — службу пора позвать; позвать не вышло — сказать missed().
  bool put(const void* frame, uint32_t length, bool& call) {
    call = false;
    if (!store(frame, length)) return false;
    call = hungry_.exchange(false);
    return true;
  }
  void missed() { hungry_ = true; }
  uint32_t used() const {                         // сколько байтов занято; зовёт тот, кто кладёт
    const uint32_t head = head_.load(std::memory_order_relaxed), tail = tail_.load(std::memory_order_acquire);
    return head >= tail ? head - tail : head + size_ - tail;
  }

  // Самая длинная пачка целых кадров подряд, не длиннее limit; limit — не меньше самой длинной записи. После
  // копирования — drop(size). Кадров нет (count — ноль) — о следующем скажет put().
  const uint8_t* take(uint32_t limit, uint32_t& size, uint32_t& count) {
    const uint8_t* frames = batch(limit, size, count);
    if (count) return frames;
    // Кадр мог прийти после этого взгляда, но раньше, чем мы стали голодны: тогда о нём не скажут. Поэтому сначала
    // «голодны», а потом ещё один взгляд. Только второй взгляд и решает, пусто ли в кольце.
    hungry_ = true;
    std::atomic_thread_fence(std::memory_order_seq_cst);
    frames = batch(limit, size, count);
    if (count) hungry_ = false;
    return frames;
  }
  void drop(uint32_t size) {
    const uint32_t tail = tail_.load(std::memory_order_relaxed) + size;
    tail_.store(tail == size_ ? 0 : tail, std::memory_order_release);
  }
  void clear() {                                  // зовёт тот, кто забирает
    tail_.store(head_.load(std::memory_order_acquire), std::memory_order_release);
    hungry_ = true;
  }

 private:
  static constexpr uint16_t skip = 0xFFFF;
  static uint32_t record(uint32_t length) { return (length + 2 + 3) & ~3u; }
  void mark(uint32_t at, uint16_t value) { memcpy(memory_ + at, &value, 2); }
  uint16_t length_at(uint32_t at) const { uint16_t value; memcpy(&value, memory_ + at, 2); return value; }

  bool store(const void* frame, uint32_t length) {
    const uint32_t need = record(length), tail = tail_.load(std::memory_order_acquire);
    uint32_t head = head_.load(std::memory_order_relaxed);
    // Кольцо никогда не заполняется до конца: head == tail значит «пусто».
    if (head >= tail) {
      if (head + need > size_ || (head + need == size_ && !tail)) {
        if (need >= tail) return false;
        if (head < size_) mark(head, skip);
        head = 0;
      }
    } else if (head + need >= tail) {
      return false;
    }
    mark(head, static_cast<uint16_t>(length));
    memcpy(memory_ + head + 2, frame, length);
    head += need;
    head_.store(head == size_ ? 0 : head, std::memory_order_release);
    return true;
  }
  const uint8_t* batch(uint32_t limit, uint32_t& size, uint32_t& count) {
    const uint32_t head = head_.load(std::memory_order_acquire);
    uint32_t tail = tail_.load(std::memory_order_relaxed);
    size = count = 0;
    if (tail == head) return nullptr;
    if (tail > head && length_at(tail) == skip) {
      tail_.store(tail = 0, std::memory_order_release);
      if (!head) return nullptr;
    }
    const uint32_t end = tail < head ? head : size_;
    for (uint32_t at = tail; at < end; ) {
      const uint16_t length = length_at(at);
      if (length == skip || at + record(length) - tail > limit) break;
      at += record(length);
      size = at - tail;
      ++count;
    }
    return memory_ + tail;
  }

  uint8_t* memory_ = nullptr;
  uint32_t size_ = 0;
  std::atomic<uint32_t> head_ = 0, tail_ = 0;
  std::atomic<bool> hungry_ = true;
};
