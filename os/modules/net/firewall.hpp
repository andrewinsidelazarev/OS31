// Кому можно в сеть: правила, которые дал человек, и память о том, кого не пустили.
//
// Правил два, и оба проверяются в одном месте — в службе net, мимо которой в сеть не выйти никому.
//
//   НАРУЖУ. У каждой программы свой доступ: в интернет и домашнюю сеть, только в домашнюю или никуда. Судим по
//   адресу, а не по имени сервера: имя, которое обещает быть домашним, может указывать куда угодно.
//   ВНУТРЬ. Начать разговор с платой можно только из домашней сети. Из интернета приходят лишь ответы тем, кому
//   программа написала первой.
//
// Настройка — net.access.<программа>: home или none. Нет её — можно всё.
#pragma once
#include "flows.hpp"
#include "lwip/ip_addr.h"
#include "net.h"

struct pbuf;

void firewall_configure(int settings);    // прочитать настройки net.access.*
uint8_t firewall_access(const char* client);          // NET_ACCESS_…: что можно этой программе
bool firewall_home(const ip_addr_t& address);         // адрес домашней сети: в интернете таких не бывает
// Какой доступ нужен, чтобы говорить с этим адресом и с этим именем: NET_ACCESS_HOME или NET_ACCESS_ALL.
uint8_t firewall_wanted(const ip_addr_t& address, uint16_t port);
uint8_t firewall_wanted(const char* host);
bool firewall_stranger(const pbuf* packet);           // из интернета просятся к нам сами: посылку выбросить молча

// Не пустили: запомнить, кого и куда. wanted — доступ, которого не хватило; host — пусто, если известен только адрес.
void firewall_note(const char* client, uint8_t wanted, const char* host, const net_address* to);
bool firewall_block(uint32_t index, net_block& block);  // запомненное по порядку; false — больше нет
bool firewall_news();                     // пора сказать подписчикам, что кого-то не пустили
uint32_t firewall_wait();                 // через сколько мс будет пора; 0xFFFFFFFF — говорить не о чем
