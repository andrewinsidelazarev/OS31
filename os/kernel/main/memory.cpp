#include "memory.hpp"
#include <cassert>
#include <cstring>
#include "esp_attr.h"
#include "esp_cache.h"
#include "esp_heap_caps.h"
#include "esp_ipc_isr.h"
#include "esp_log.h"
#include "esp_memory_utils.h"
#include "soc/cpu_apm_reg.h"
#include "soc/hp_system_reg.h"

namespace os {

static const char* const tag = "memory";
PagePool pages;

// Запись таблицы Sv32. Биты A («читали») и D («писали») чип сам не ставит: без них любое обращение —
// исключение, поэтому ставим их сразу.
enum : uint32_t { Valid = 1, User = 16, Accessed = 64, Dirty = 128 };
static uint32_t make_entry(uint32_t page, uint32_t rights) {
  return page >> 12 << 10 | rights | Valid | User | Accessed | (rights & Write ? Dirty : 0);
}
static uint32_t page_of(uint32_t entry) { return entry >> 10 << 12; }

// ---- Запас страниц ----

// Чип делит обращения процессора к внешней памяти на области APM. Пересекать их нельзя: где они
// пересекаются, действует запрет. Настройка переживает программный сброс, поэтому пишется целиком.
static void open_bus(uint32_t begin, uint32_t end) {
  constexpr uint32_t bus_begin = 0x40000000, bus_end = 0x60000000, kernel_only = 0x7000, everyone = 0x7777;
  const uint32_t edge[4] = {bus_begin, begin, end, bus_end};
  REG_WRITE(CPU_APM_REGION_FILTER_EN_REG, 0);
  for (int i = 0; i < 3; ++i) {
    REG_WRITE(CPU_APM_REGION0_ADDR_START_REG + 12 * i, edge[i]);
    REG_WRITE(CPU_APM_REGION0_ADDR_END_REG + 12 * i, edge[i + 1] - 1);
    REG_WRITE(CPU_APM_REGION0_ATTR_REG + 12 * i, i == 1 ? everyone : kernel_only);
  }
  REG_WRITE(CPU_APM_REGION_FILTER_EN_REG, 7);
}

// Кэш данных у двух ядер процессора общий. Если программа без остановки пишет и читает одну и ту же ячейку, обращения
// соседнего ядра процессора могут раз за разом проигрывать ей очередь к кэшу. Чип после сброса терпит 65535 тактов (0,2 мс), а потом
// отвечает на такое обращение ошибкой: так программа роняла бы ядро ОС. Снимаем предел: сосед просто дождётся очереди.
// Проверено на плате 23.12.2026: в миг падения стоит бит CORE0_DBUS_TIMEOUT, без предела падений нет.
static void remove_wait_limit() {
  REG_CLR_BIT(HP_SYSTEM_CORE_DBUS_TIMEOUT_CONF_REG, HP_SYSTEM_CORE_DBUS_TIMEOUT_PROTECT_EN);  // данные
  REG_CLR_BIT(HP_SYSTEM_CORE_IBUS_TIMEOUT_CONF_REG, HP_SYSTEM_CORE_IBUS_TIMEOUT_PROTECT_EN);  // команды
}

bool PagePool::begin(uint32_t bytes) {
  constexpr uint32_t bus_step = 8192;  // точность границ APM
  base_ = reinterpret_cast<uint32_t>(heap_caps_aligned_alloc(bus_step, bytes, MALLOC_CAP_SPIRAM));
  total_ = bytes / page_size;
  list_ = static_cast<uint16_t*>(heap_caps_malloc(total_ * sizeof *list_, MALLOC_CAP_SPIRAM));
  if (!base_ || !list_) return false;
  for (uint32_t i = 0; i < total_; ++i) list_[i] = total_ - 1 - i;
  free_ = total_;
  open_bus(base_, base_ + bytes);
  remove_wait_limit();
  return true;
}

uint32_t PagePool::take(uint32_t keep) {
  uint32_t page = 0;
  portENTER_CRITICAL(&lock_);
  if (free_ > keep) {
    free_ = free_ - 1;
    page = base_ + list_[free_] * page_size;
  }
  portEXIT_CRITICAL(&lock_);
  if (page) memset(reinterpret_cast<void*>(page), 0, page_size);  // чужих данных в новой странице быть не должно
  return page;
}

void PagePool::give(uint32_t page) {
  portENTER_CRITICAL(&lock_);
  list_[free_] = (page - base_) / page_size;
  free_ = free_ + 1;
  portEXIT_CRITICAL(&lock_);
}

bool kernel_has_room(uint32_t threads) {
  constexpr uint32_t internal = 32 * 1024, external = 2 * 1024 * 1024;  // столько остаётся драйверам, службам и самому ядру
  const uint32_t fast = internal_free(), slow = heap_caps_get_free_size(MALLOC_CAP_SPIRAM);
  constexpr uint32_t thread_internal = 200, thread_external = 9 * 1024;  // во что обходится один поток: описания; стек ядра и регистры
  if (fast > internal && slow > external) return (fast - internal) / 3 >= threads * thread_internal && (slow - external) / 3 >= threads * thread_external;
  static std::atomic<uint32_t> told;                 // об этом в журнал — не чаще раза в 10 секунд
  const uint32_t now = xTaskGetTickCount() | 1, last = told;
  if (!last || now - last > 10000) {
    told = now;
    ESP_LOGW(tag, "kernel memory is low, programs get no more of it: internal %lu KB, external %lu KB", fast / 1024, slow / 1024);
  }
  return false;
}

// ---- Кэш и TLB ----

static void IRAM_ATTR flush_this_core(void*) { __asm__ volatile("sfence.vma"); }

void flush_translations() {
  // Между двумя шагами поток может перейти на другое ядро процессора. Поэтому «своё, чужое, снова
  // своё»: в любом случае оба ядра забудут старое.
  flush_this_core(nullptr);
  esp_ipc_isr_call_blocking(flush_this_core, nullptr);
  flush_this_core(nullptr);
}

// Команды процессор берёт через свой кэш, а записаны они были через кэш данных. Поэтому сначала отправляем записанное в память, потом
// велим кэшу забыть это место: за командами он сходит в память заново.
//
// ПОЧЕМУ ПАМЯТЬ — ТОЛЬКО ЦЕЛЫМИ СТРОКАМИ КЭША. Кэш хранит память строками и забывает тоже строками, а ESP-IDF при этом забывает и данные,
// хотя просим о командах. Если в последней строке лежит начало чужой памяти и второе ядро процессора успело туда что-то записать
// между двумя шагами, запись пропадала. 29.12.2026 так пропала метка на дне стека потока, который запускался, пока рядом загружался
// драйвер, и ядро остановилось: «stack overflow in task formats». Поэтому вся строка должна принадлежать тому, кто нас позвал.
void make_executable(void* memory, uint32_t bytes) {
  assert(!((reinterpret_cast<uint32_t>(memory) | bytes) & code_line - 1));
  if (!esp_ptr_external_ram(memory)) return;  // внутренняя память кэша не знает
  ESP_ERROR_CHECK(esp_cache_msync(memory, bytes, ESP_CACHE_MSYNC_FLAG_DIR_C2M));
  ESP_ERROR_CHECK(esp_cache_msync(memory, bytes, ESP_CACHE_MSYNC_FLAG_DIR_M2C | ESP_CACHE_MSYNC_FLAG_TYPE_INST));
}

// ---- Адресное пространство ----

static portMUX_TYPE numbers_lock = portMUX_INITIALIZER_UNLOCKED;
static uint32_t numbers[16];  // занятые ASID: 9 битов, 512 номеров; номер 0 — ядро

static int take_number() {
  int found = 0;
  portENTER_CRITICAL(&numbers_lock);
  for (int i = 1; i < 512 && !found; ++i) {
    if (!(numbers[i / 32] & 1u << i % 32)) {
      numbers[i / 32] |= 1u << i % 32;
      found = i;
    }
  }
  portEXIT_CRITICAL(&numbers_lock);
  return found;
}

bool AddressSpace::begin(uint32_t page_limit, uint32_t keep) {
  limit_ = page_limit;
  keep_ = keep;
  uint32_t root;
  number_ = take_number();
  if (!number_ || !take_page(root)) return false;
  root_ = reinterpret_cast<uint32_t*>(root);
  satp_ = 0x80000000u | static_cast<uint32_t>(number_) << 22 | root >> 12;
  return true;
}

AddressSpace::~AddressSpace() {
  if (root_) {
    // Сначала оба ядра забывают страницы, и только потом страницы отдаются: иначе новый хозяин
    // страницы делил бы её с тем, кого уже нет.
    flush_translations();
    for (int i = 0; i < 1024; ++i) {
      if (!(root_[i] & Valid)) continue;
      uint32_t* const leaf = reinterpret_cast<uint32_t*>(page_of(root_[i]));
      for (int k = 0; k < 1024; ++k) if (leaf[k] & Valid) drop_page(page_of(leaf[k]));
      drop_page(page_of(root_[i]));
    }
    drop_page(reinterpret_cast<uint32_t>(root_));
  }
  if (number_) {
    portENTER_CRITICAL(&numbers_lock);
    numbers[number_ / 32] &= ~(1u << number_ % 32);
    portEXIT_CRITICAL(&numbers_lock);
  }
}

bool AddressSpace::take_page(uint32_t& page) {
  if (used_ >= limit_ || !(page = pages.take(keep_))) return false;
  used_ = used_ + 1;
  return true;
}

uint32_t* AddressSpace::entry(uint32_t address, bool create) {
  uint32_t& upper = root_[address >> 22];
  if (!(upper & Valid)) {
    uint32_t table;
    if (!create || !take_page(table)) return nullptr;
    upper = table >> 12 << 10 | Valid;
  }
  return reinterpret_cast<uint32_t*>(page_of(upper)) + (address >> 12 & 1023);
}

int AddressSpace::map(uint32_t address, uint32_t bytes, uint32_t rights) {
  if (address & page_mask || !bytes || address + bytes < address) return OS_E_BAD_VALUE;
  const uint32_t end = address + (bytes + page_mask & ~page_mask);
  const uint32_t count = (end - address) / page_size;
  Guard guard(lock_);
  const bool borrows = left() < count;
  if (borrows && (!keep_ || !share_borrows(pages.free(), borrowed_, count))) return OS_E_NO_MEMORY;
  uint32_t at = address;
  int result = OS_OK;
  for (; at < end; at += page_size) {
    uint32_t* const slot = entry(at, true);
    uint32_t page;
    if (slot && *slot & Valid) { result = OS_E_EXISTS; break; }
    if (!slot || !take_page(page)) { result = OS_E_NO_MEMORY; break; }
    *slot = make_entry(page, rights);
  }
  // Записи таблицы должны дойти до памяти раньше, чем процессор пойдёт их читать.
  __asm__ volatile("sfence.vma");
  if (result != OS_OK) {
    for (uint32_t back = address; back < at; back += page_size) {
      uint32_t* const slot = entry(back, false);
      drop_page(page_of(*slot));  // страниц ещё никто не видел: сбрасывать TLB не нужно
      *slot = 0;
    }
  } else if (borrows) {
    borrowed_ = borrowed_ + count;
  }
  return result;
}

// Дождаться всех, кто читает таблицу прямо сейчас. Новые чтения считаются уже на другой стороне, так что
// их поток ждать не заставит. Раундов два: читатель мог узнать эпоху до её смены, а отметиться после.
void AddressSpace::wait_for_pins() {
  for (int round = 0; round < 2; ++round) {
    const uint32_t old = epoch_++ & 1;
    while (pins_[old]) vTaskDelay(1);
  }
}

void AddressSpace::unmap(uint32_t address, uint32_t bytes) {
  const uint32_t end = address + (bytes + page_mask & ~page_mask);
  Guard guard(lock_);
  // Два прохода. Первый закрывает страницы, но помнит их адреса. Потом о них забывают оба ядра процессора
  // и кончаются копирования, которые успели их найти. Второй отдаёт страницы в запас.
  for (uint32_t at = address; at < end; at += page_size) {
    uint32_t* const slot = entry(at, false);
    if (slot) *slot &= ~Valid;
  }
  flush_translations();
  wait_for_pins();
  for (uint32_t at = address; at < end; at += page_size) {
    uint32_t* const slot = entry(at, false);
    if (slot && *slot) { drop_page(page_of(*slot)); *slot = 0; }
  }
  const uint32_t count = (end - address) / page_size;
  borrowed_ -= borrowed_ < count ? borrowed_ : count;  // первым возвращается то, что было взято сверх доли
}

void AddressSpace::protect(uint32_t address, uint32_t bytes, uint32_t rights) {
  const uint32_t end = address + (bytes + page_mask & ~page_mask);
  Guard guard(lock_);
  for (uint32_t at = address; at < end; at += page_size) {
    uint32_t* const slot = entry(at, false);
    if (slot && *slot & Valid) *slot = make_entry(page_of(*slot), rights);
  }
  flush_translations();
}

uint32_t AddressSpace::find_free(uint32_t bytes, uint32_t from, uint32_t to) {
  const uint32_t need = (bytes + page_mask & ~page_mask) + 2 * page_size;
  if (need < bytes) return 0;
  Guard guard(lock_);
  uint32_t run = 0;
  for (uint32_t at = from; at < to; ) {
    const uint32_t upper = root_[at >> 22];
    if (!(upper & Valid)) {           // 4 МБ без единой страницы
      const uint32_t step = 0x400000 - (at & 0x3FFFFF);
      run += step; at += step;
    } else if (reinterpret_cast<uint32_t*>(page_of(upper))[at >> 12 & 1023] & Valid) {
      run = 0; at += page_size;
    } else {
      run += page_size; at += page_size;
    }
    if (run >= need) {
      const uint32_t begin = at - run + page_size;
      return begin + need - page_size <= to ? begin : 0;
    }
  }
  return 0;
}

uint8_t* AddressSpace::locate(uint32_t address, uint32_t right) const {
  const uint32_t upper = root_[address >> 22];
  if (!(upper & Valid)) return nullptr;
  const uint32_t leaf = reinterpret_cast<uint32_t*>(page_of(upper))[address >> 12 & 1023];
  if ((leaf & (Valid | right)) != (Valid | right)) return nullptr;
  return reinterpret_cast<uint8_t*>(page_of(leaf) | (address & page_mask));
}

bool AddressSpace::owns(uint32_t address, uint32_t bytes) {
  if (address & page_mask || !bytes || address + bytes < address) return false;
  Guard guard(lock_);
  for (uint32_t at = address; at < address + bytes; at += page_size) if (!locate(at, 0)) return false;
  return true;
}

// ---- Копирование ----

CopyResult copy(const Memory& to, uint32_t to_offset, const Memory& from, uint32_t from_offset, uint32_t bytes) {
  while (bytes) {
    const uint32_t target = to.address + to_offset, source = from.address + from_offset;
    uint32_t part = bytes;
    if (to.space && part > page_size - (target & page_mask)) part = page_size - (target & page_mask);
    if (from.space && part > page_size - (source & page_mask)) part = page_size - (source & page_mask);
    const Pin pin_target(to.space), pin_source(from.space);
    void* const out = to.space ? to.space->locate(target, Write) : reinterpret_cast<void*>(target);
    const void* const in = from.space ? from.space->locate(source, Read) : reinterpret_cast<const void*>(source);
    if (!in) return BadSource;
    if (!out) return BadTarget;
    memcpy(out, in, part);
    to_offset += part; from_offset += part; bytes -= part;
  }
  return Copied;
}

}  // namespace os
