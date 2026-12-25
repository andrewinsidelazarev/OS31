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
  bool good() const { return status == OS_OK; }
};
inline Result bad(uint32_t why, uint32_t more = 0) { return {OS_E_IO, why, more}; }
void describe(const Result& result, char* to, size_t room);  // словами

struct Numbers { uint32_t value[4]; };
extern int slots, settings, net, tls, files;      // ручки служб
// Вызвать службу. Перезапустилась — для драйвера и настроек просим ещё раз, для сети это отказ: соединений больше нет.
int ask(int handle, uint32_t code, Numbers arg, const void* in = nullptr, uint32_t in_size = 0, void* out = nullptr, uint32_t out_size = 0, uint32_t* ret = nullptr,
        uint32_t* got = nullptr);
Result ask_network(int handle, uint32_t code, Numbers arg, const void* in = nullptr, uint32_t in_size = 0, void* out = nullptr, uint32_t out_size = 0, uint32_t* ret = nullptr);

bool get_setting(const char* key, char* to, size_t room);  // false — нет
int put_setting(const char* key, const char* value, uint32_t flags = 0);  // nullptr — убрать

char* cut(char*& rest, char end = ' ');            // отрезать от строки кусок до end: слово или строчку; кончились — пусто
uint32_t now_ms();
bool online();                                    // есть ли у нас адрес в сети

// Дело у службы одно. claim: false — уже занята; finish — дело кончено, итог увидят в UPDATE_STATE.
bool claim(uint32_t phase);
void set_phase(uint32_t phase, uint32_t total = 0);
void progress(uint32_t done);
void finish(const Result& result);
uint32_t phase();
void fill_state(update_state& to);

void restart();                                   // сохранить диски и перезапустить плату
