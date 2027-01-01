// Общее для частей службы update: вызовы других служб, настройки, причины отказа и чем служба занята.
#pragma once
#include <cstdint>
#include <cstring>
#include "os.h"
#include "slots.h"
#include "update.h"

struct Result {                                   // чем кончилось дело
  int status = OS_OK;
  uint32_t why = 0, more = 0;                     // при OS_E_IO: UPDATE_E_..., NET_E_... или TLS_E_...
  bool core = false;                              // удача: поставлено ядро Tang, плату перезапускать не надо
  bool good() const { return status == OS_OK; }
};
inline Result bad(uint32_t why, uint32_t more = 0) { return {OS_E_IO, why, more}; }
inline bool no_room(const Result& r) { return r.why == UPDATE_E_FILE && r.more == static_cast<uint32_t>(-OS_E_NO_SPACE); }  // на диске нет места
void describe(const Result& result, char* to, size_t room);  // словами

struct Numbers { uint32_t value[4]; };
extern int slots, settings, net, tls, files, screen;  // ручки служб
// Вызвать службу. Перезапустилась — для драйвера и настроек просим ещё раз, для сети это отказ: соединений больше нет.
int ask(int handle, uint32_t code, Numbers arg, const void* in = nullptr, uint32_t in_size = 0, void* out = nullptr, uint32_t out_size = 0, uint32_t* ret = nullptr,
        uint32_t* got = nullptr);
Result ask_network(int handle, uint32_t code, Numbers arg, const void* in = nullptr, uint32_t in_size = 0, void* out = nullptr, uint32_t out_size = 0, uint32_t* ret = nullptr);

int read_setting(const char* key, char* to, size_t room);  // OS_E_NOT_FOUND — такой настройки нет; другой отказ — не прочлась
bool get_setting(const char* key, char* to, size_t room);  // false — нет
int put_setting(const char* key, const char* value, uint32_t flags = 0);  // nullptr — убрать

char* cut(char*& rest, char end = ' ');            // отрезать от строки кусок до end: слово или строчку; кончились — пусто
uint32_t now_ms();
uint32_t crc32(uint32_t sum, const uint8_t* data, uint32_t size);  // та же сумма CRC-32, что в архивах ZIP; считается и по частям, с нуля
bool online();                                    // есть ли у нас адрес в сети

// Дело у службы одно. claim: false — уже занята; finish — дело кончено, итог увидят в UPDATE_STATE.
bool claim(uint32_t phase);
// После claim, до подтверждения установки. При отказе сам завершает дело.
int protect(uint32_t reason);
Result still_protected();                         // прежний резерв жив, files не перезапускалась
void only_asking();                       // после claim(): дело — только спросить сервер, а не ставить
void set_phase(uint32_t phase, uint32_t total = 0);
void progress(uint32_t done);
void finish(const Result& result);
// Выпуск идёт по сети: рассказывать о нём службе net, чтобы человек видел виджет. from — от кого, nullptr — от сервера обновлений.
struct net_address;
void carry(const net_address* from, const char* host = "");
void carry_name(const char* name, uint32_t size);
void carried(const Result& result);
uint32_t phase();
void fill_state(update_state& to);

Result save_disks();                              // проверить запись до переключения копии или ядра
void restart();                                   // после переключения или при аварийном откате
