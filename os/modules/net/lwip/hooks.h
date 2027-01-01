/* Что lwIP просит у службы: первый номер соединения TCP — он не должен быть предсказуемым (RFC 6528) — и сколько байтов соединение
 * может держать в запасе, пока не дошёл пропавший кусок перед ними. */
#pragma once
#include "lwip/ip_addr.h"
#ifdef __cplusplus
extern "C" {
#endif
u32_t net_first_number(const ip_addr_t* local, u16_t local_port, const ip_addr_t* remote, u16_t remote_port);
struct tcp_pcb;
u32_t net_early_limit(const struct tcp_pcb* pcb);
struct pbuf;
struct netif;
int net_echo_reply(struct pbuf* p, struct netif* from);
#ifdef __cplusplus
}
#endif
#define LWIP_HOOK_TCP_ISN net_first_number
/* Каждая пришедшая посылка IP: служба ловит здесь ответы на свои пробы связи (NET_PING), sockets.cpp. */
#define LWIP_HOOK_IP4_INPUT net_echo_reply
