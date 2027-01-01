// Сетевые адаптеры службы net: кадры, адреса IP и выбор главной дороги.
#pragma once
#include "lwip/ip_addr.h"
#include "net.h"

void links_begin(int settings);           // открыть адаптеры, какие есть
void links_configure();                   // прочитать настройки net.* и применить
bool links_event(int port, uint32_t code, uint32_t arg);  // событие адаптера; false — порт не наш
bool links_take();                        // принять по одной пачке кадров; true — у кого-то есть ещё
void links_flush();                       // отдать адаптерам то, что накопили
uint32_t links_wait();                    // мс, через сколько попробовать отправить снова; OS_FOREVER — нечего
bool links_info(uint32_t index, net_info& info);
bool links_online();
bool links_reach(const ip_addr_t& address);  // есть ли туда дорога
bool links_near(const ip_addr_t& address);   // это адрес нашей же сети: дорога без роутера
bool links_beside(const ip_addr_t& address);  // и сеть эта — обычная домашняя: в маске не меньше шестнадцати единиц
bool links_changed();                     // с прошлого вызова сеть появилась, пропала или сменила адрес
bool links_have_dns();
void read_setting(const char* key, char* value, uint32_t size);  // настройка; нет её — пустая строка
