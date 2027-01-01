// Память процессов: запас страниц, адресное пространство, копирование между процессами.
#pragma once
#include <atomic>
#include <cstdint>
#include <new>
#include "esp_heap_caps.h"
#include "share.hpp"
#include "sync.hpp"
#include "os_abi.h"

namespace os {

constexpr uint32_t page_mask = page_size - 1;

// Адреса, которые видит программа. У каждого процесса они свои, поэтому одинаковы у всех.
constexpr uint32_t image_begin = 0x10000000, image_end = 0x20000000;  // код и данные из файла
constexpr uint32_t map_begin = 0x20000000, map_end = 0x60000000;      // память, взятая через OS_SYS_MAP
constexpr uint32_t stack_begin = 0x70000000, stack_end = 0x7F000000;  // стеки потоков

// Права страницы. Числа — биты записи таблицы Sv32.
enum Right : uint32_t { Read = 2, Write = 4, Execute = 8 };

// Сколько внутренней памяти свободно. Считается только та, до которой достаёт DMA: без неё не работают Wi-Fi, Bluetooth и звук. Есть ещё
// 32 КБ памяти, которая не гаснет во сне; DMA её не видит, и счёт вместе с ней обманывал бы.
inline uint32_t internal_free() { return heap_caps_get_free_size(MALLOC_CAP_INTERNAL | MALLOC_CAP_DMA); }

// Объекты ядра. Обычный new при нехватке памяти останавливает всю ОС, поэтому в ядре его нет: здесь вместо этого nullptr, и
// вызов кончается ошибкой OS_E_NO_MEMORY. То, что ядро заводит для программ, лежит в PSRAM: внутренней памяти мало, а без неё
// не работает радио.
template <class T> T* make(bool external = false) {
  void* place = external ? nullptr : heap_caps_malloc(sizeof(T), MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
  if (!place) place = heap_caps_malloc(sizeof(T), MALLOC_CAP_SPIRAM);
  return place ? new (place) T : nullptr;
}
template <class T> void destroy(T* object) {
  if (!object) return;
  object->~T();
  heap_caps_free(object);
}
// Хватит ли памяти ядра, чтобы завести ещё что-нибудь для программы: программы могут занять только то, что сверх запаса.
// threads — сколько потоков у неё уже есть. Они не должны занимать больше трети того, что осталось другим (так же делят своё службы,
// modules/common/fair.hpp): одна жадная программа берёт четверть, вторая — четверть остатка, и следующей есть на чём запуститься.
bool kernel_has_room(uint32_t threads = 0);

// Запас физических страниц — один сплошной кусок PSRAM.
// Режиму User шина открыта только в нём (APM): это второй рубеж, если таблица страниц окажется ошибочной.
class PagePool {
 public:
  bool begin(uint32_t bytes);
  uint32_t take(uint32_t keep);  // адрес обнулённой страницы или 0; последние keep страниц не трогать
  void give(uint32_t page);
  uint32_t total() const { return total_; }
  uint32_t free() const { return free_; }

 private:
  uint32_t base_ = 0, total_ = 0;
  volatile uint32_t free_ = 0;
  uint16_t* list_ = nullptr;   // номера свободных страниц
  portMUX_TYPE lock_ = portMUX_INITIALIZER_UNLOCKED;
};
extern PagePool pages;

class AddressSpace {
 public:
  AddressSpace() = default;
  AddressSpace(const AddressSpace&) = delete;
  ~AddressSpace();
  bool begin(uint32_t page_limit, uint32_t keep);  // keep — сколько страниц запаса этому процессу не дадут

  int map(uint32_t address, uint32_t bytes, uint32_t rights);    // новые обнулённые страницы
  void unmap(uint32_t address, uint32_t bytes);
  void protect(uint32_t address, uint32_t bytes, uint32_t rights);  // сменить права уже выданных страниц
  // Место для bytes в промежутке [from, to): до и после него остаётся по пустой странице, чтобы выход
  // за край сразу стал ошибкой. 0 — места нет.
  uint32_t find_free(uint32_t bytes, uint32_t from, uint32_t to);
  // Память ядра, где лежит байт address, или nullptr, если страницы нет или право не дано. Адрес верен,
  // пока жив объект Pin этого пространства.
  uint8_t* locate(uint32_t address, uint32_t right) const;
  bool owns(uint32_t address, uint32_t bytes);

  uint32_t satp() const { return satp_; }
  uint32_t used() const { return used_; }
  // Сколько страниц этот процесс ещё может получить в счёт своей доли (share.hpp). Служб доли не касаются.
  uint32_t left() const { return keep_ ? share_left(pages.free(), used_, lends_ ? 0 : leave_pages) : pages.free(); }
  void lend() { lends_ = true; }  // обещал отдать лишнее по просьбе: доля больше
  bool over_limit(uint32_t bytes) const { return used_ + bytes / page_size > limit_; }  // больше, чем сам указал в описании

 private:
  friend class Pin;
  void wait_for_pins();
  uint32_t* entry(uint32_t address, bool create);
  bool take_page(uint32_t& page);
  void drop_page(uint32_t page) { pages.give(page); used_ = used_ - 1; }

  uint32_t* root_ = nullptr;
  uint32_t satp_ = 0, limit_ = 0, keep_ = 0;
  volatile uint32_t used_ = 0;
  uint32_t borrowed_ = 0;      // сколько страниц взято сверх доли
  bool lends_ = false;
  Mutex lock_;                 // его берут те, кто меняет таблицу
  std::atomic<uint32_t> pins_[2] = {};  // сколько сейчас чтений таблицы, начатых в чётную и нечётную эпоху
  std::atomic<uint32_t> epoch_ = 0;
  int number_ = 0;             // ASID: по нему процессор отличает страницы разных процессов
};

// Пока Pin жив, страницы, найденные через locate(), никому не отдадут: unmap() сначала закрывает их в
// таблице, а потом ждёт всех, кто мог успеть их найти. Замок для этого не нужен, поэтому копирования не
// мешают ни друг другу, ни остальному ядру.
class Pin {
 public:
  explicit Pin(AddressSpace* space) : space_(space) {
    if (!space_) return;
    side_ = space_->epoch_ & 1;
    ++space_->pins_[side_];
  }
  ~Pin() { if (space_) --space_->pins_[side_]; }
  Pin(const Pin&) = delete;

 private:
  AddressSpace* space_;
  uint32_t side_ = 0;
};

// Кусок памяти: процесса (space) или ядра (space == nullptr).
struct Memory {
  AddressSpace* space = nullptr;
  uint32_t address = 0;
  uint32_t size = 0;
};
inline Memory kernel_memory(const void* data, uint32_t size) { return {nullptr, reinterpret_cast<uint32_t>(data), size}; }

enum CopyResult { Copied, BadSource, BadTarget };
CopyResult copy(const Memory& to, uint32_t to_offset, const Memory& from, uint32_t from_offset, uint32_t bytes);

constexpr uint32_t code_line = 128;                  // кратно строке любого кэша этой микросхемы
void make_executable(void* memory, uint32_t bytes);  // код записан как данные: показать его процессору как команды; целыми строками кэша
void flush_translations();                           // забыть старые страницы на обоих ядрах процессора

}  // namespace os
