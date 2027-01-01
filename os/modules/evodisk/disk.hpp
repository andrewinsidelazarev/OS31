// Диск Evo — карта SD или диск IDE: чтение и запись секторов приказами OS.SPG.
//
// КЭШ. Каждый приказ — это путь «ESP → Z80 → диск → ESP», миллисекунды при любом числе секторов. А файловая
// система читает папки и таблицу FAT по одному сектору подряд. Поэтому короткое чтение забирает с диска сразу
// 15 секторов, начиная с нужного: следующие уже под рукой. Длинное идёт полными приказами прямо к читающему.
//
// ПОВТОРЫ. Неверная сумма или сбой диска — ещё попытки, до трёх.
//
// ТОТ ЛИ ДИСК. После сбоя карту могли вынуть и вставить другую. Поэтому, прежде чем продолжить, диск спрашивают,
// кто он: серийный номер и размер. Другой — все обращения отвергаются, пока его не откроют заново.
//
// ЗАПИСЬ идёт на диск сразу, отложенной нет. Записанное читается обратно и сверяется побайтно; не совпало —
// пишется снова. По умолчанию запись закрыта.
//
// Замка внутри нет: диском пользуется один поток.
#pragma once
#include "block.h"
#include "orders.hpp"

namespace evo {

class Disk {
 public:
  explicit Disk(Orders& orders) : orders_(orders) {}
  ~Disk();
  Disk(const Disk&) = delete;
  Disk& operator=(const Disk&) = delete;

  // Узнать, что за диск, и начать с ним работать. Диск IDE после включения раскручивается: первые полминуты
  // сеанса его ждут.
  uint8_t open(uint8_t device);
  uint8_t check() { suspect_ = true; return guard(); }  // спросить диск ещё раз: тот ли он
  bool ready() { return opened_ && !changed_ && orders_.session() == session_; }

  uint8_t read(uint32_t sector, uint32_t count, uint8_t* data, bool direct = false, bool fast_read = false);
  uint8_t smart(block_smart& report);
  uint8_t write(uint32_t sector, uint32_t count, const uint8_t* data);
  uint8_t sync();

  void set_writable(bool on) { writable_ = on; }
  bool writable() const { return writable_; }
  uint32_t sectors() const { return identity_.sectors; }  // 0 — неизвестно
  const char* model() const { return model_; }
  uint32_t session() const { return session_; }
  uint32_t write_limit() const { return write_limit_; }  // секторов в приказе этого сеанса

  struct Stats { uint32_t read_orders, read_sectors, cache_hits, write_orders, write_sectors, rewrites, retries, errors, last_error; };
  const Stats& stats() const { return stats_; }
  bool has_cache() const { return cache_ != nullptr; }

  static constexpr uint32_t spin_up = 30000;              // мс
  static constexpr uint32_t slot_count = 32;              // кусков кэша по 15 секторов: 240 КБ

 private:
  struct Identity {
    uint8_t kind;                                         // 1 — SD, 2 — IDE
    uint8_t id[60];                                       // SD — CID, IDE — серийный номер и модель
    uint32_t sectors;
    bool flush;                                           // диск понимает SYNC
    bool smart, enabled;                                  // SMART заявлен и включён
  };
  struct Slot { uint32_t sector, count, used; };          // count = 0 — пуст

  uint8_t identify(uint8_t device, Identity& identity, uint32_t session);
  uint8_t guard();
  struct Tries { int disk = 0, line = 0; };          // сколько раз уже сорвалось из-за диска и из-за линии
  bool worth_retry(uint8_t error, Tries& tries);
  uint8_t read_device(uint32_t sector, uint32_t count, uint8_t* data, bool fast_read = false);
  uint8_t write_device(uint32_t sector, uint32_t count, const uint8_t* data);
  uint8_t fail(uint8_t error);
  bool inside(uint32_t sector, uint32_t count) const { return count && sector + count >= sector && (!identity_.sectors || sector + count <= identity_.sectors); }
  uint8_t* slot_data(uint32_t index) { return cache_ + index * EVO_SECTORS * EVO_SECTOR; }
  int find(uint32_t sector) const;
  uint32_t oldest() const;
  void update(uint32_t sector, uint32_t count, const uint8_t* data);

  Orders& orders_;
  bool supports_fast_ = false;
  uint8_t device_ = 0xFF;
  uint32_t session_ = 0;                                  // сеанс, в котором диск открыт
  uint32_t write_limit_ = EVO_SECTORS;
  bool opened_ = false, changed_ = false, writable_ = false;
  uint8_t told_ = 0;                                      // что о нём уже сказано в журнале: 0 — что он есть
  bool suspect_ = false;                                  // был сбой: проверить, тот ли диск
  bool dirty_ = false;                                    // писали после последнего SYNC
  Identity identity_ = {};
  char model_[41] = {};
  Slot slots_[slot_count] = {};
  uint32_t clock_ = 0;
  uint8_t* cache_ = nullptr;
  Stats stats_ = {};
};

}  // namespace evo
