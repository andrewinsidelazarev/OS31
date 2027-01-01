// Кто и что сейчас передаёт по сети: для человека, а не для сокетов.
#pragma once
#include <cstdint>
#include "net.h"

// Сколько байтов прошло через один сокет: это видит сама служба, даже если программа о своей передаче ничего не рассказала.
struct Counter {
  char client[OS_NAME_SIZE];
  char host[64];                          // имя сервера, если соединялись по имени
  uint64_t came, went;
  uint32_t since, last;                   // когда прошли первые и последние байты этой передачи; since 0 — передачи нет
  uint32_t looked;                        // когда мерили скорость в последний раз
  uint64_t seen;                          // сколько было тогда
  uint32_t speed;
};
void flows_name(Counter& counter, const char* client);
void flows_count(Counter& counter, bool comes, uint32_t bytes);

// Рассказ программы: NET_FLOW. Ответ — номер передачи или ошибка меньше нуля.
int flows_tell(uint32_t client, const char* name, const net_flow& flow);
void flows_forget(uint32_t client);       // программа ушла: её передачи оборвались
bool flows_explained(const char* client); // программа сейчас рассказывает о себе сама — её сокеты показывать ни к чему
// Рассказанные передачи по порядку. false — больше нет.
bool flows_at(uint32_t index, net_flow& flow);
// Передача сокета, о которой никто не рассказал. false — показывать нечего: он молчит.
bool flows_guess(Counter& counter, uint32_t socket, const net_address& peer, net_flow& flow);
// Пора сказать подписчикам, что данные пошли.
bool flows_news();
