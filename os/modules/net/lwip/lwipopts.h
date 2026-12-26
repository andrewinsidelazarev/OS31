/*
 * Настройки lwIP для службы net.
 *
 * Стек работает в одном потоке службы: ни потоков, ни замков lwIP не нужно (NO_SYS). Сокеты BSD из lwIP тоже не нужны:
 * вместо них — интерфейс net (abi/net.h). Память — обычная malloc службы: сколько её всего, решает предел в module.txt.
 */
#pragma once

#define NO_SYS 1
#define SYS_LIGHTWEIGHT_PROT 0
#define LWIP_SOCKET 0
#define LWIP_NETCONN 0

#define MEM_LIBC_MALLOC 1
#define MEMP_MEM_MALLOC 1
#ifdef _WIN64
#define MEM_ALIGNMENT 8
#else
#define MEM_ALIGNMENT 4
#endif

#define LWIP_IPV4 1
#define LWIP_IPV6 0
#define LWIP_ARP 1
#define LWIP_ETHERNET 1
#define LWIP_ICMP 1                 /* отвечать на ping */
/* Группы. Посылку на адрес 224.0.0.0–239.255.255.255 получает не одна машина и не все, а те, кто в эту группу
 * вступил. Так Windows ищет компьютеры для раздела «Сеть»: спрашивает группу 239.255.255.250. Вступает в группу
 * сокет UDP — NET_SET с NET_JOIN (abi/net.h); IGMP сообщает об этом роутеру, чтобы тот слал нам её посылки. */
#define LWIP_IGMP 1
#define LWIP_RAW 0
#define LWIP_UDP 1
#define LWIP_TCP 1
#define LWIP_DHCP 1
#define ARP_QUEUEING 1              /* пока узнаём MAC соседа, хранить все кадры для него, а не один последний */
#define ARP_QUEUE_LEN 48            /* столько частей у самой длинной посылки UDP */
#define LWIP_ACD 0
#define LWIP_DHCP_DOES_ACD_CHECK 0  /* проверка «не занят ли адрес» длится секунды; за неё отвечает сервер DHCP */
#define LWIP_DNS 1
#define DNS_TABLE_SIZE 96           /* столько имён ищем сразу; как их делят программы — sockets.cpp */
#define DNS_MAX_NAME_LENGTH 256
#define DNS_MAX_SERVERS 2
#define LWIP_DHCP_MAX_DNS_SERVERS DNS_MAX_SERVERS
#define IP_REASSEMBLY 1
#define IP_FRAG 1

/* В пачке адаптера (link.h) перед кадром — два байта длины. На том же месте lwIP держит два байта для
 * выравнивания: запись пачки и память lwIP совпадают байт в байт. */
#define ETH_PAD_SIZE 2

/* Окно — сколько собеседник может прислать, не дожидаясь ответа. Скорость с далёким сервером не выше «окно / время
 * туда и обратно»: 128 КБ и 50 мс — это 2,5 МБ/с. */
#define LWIP_WND_SCALE 1
#define TCP_RCV_SCALE 2
#define TCP_MSS 1460
#define TCP_WND (128 * 1024)
#define TCP_SND_BUF (64 * 1024)
#define TCP_SND_QUEUELEN 192
#define TCP_QUEUE_OOSEQ 1
#define TCP_OOSEQ_BYTES_LIMIT(pcb) net_early_limit(pcb)  /* сколько хранить пришедшего раньше времени */
#define LWIP_TCP_SACK_OUT 1         /* сказать собеседнику, каких именно кусков не хватает */
#define TCP_LISTEN_BACKLOG 1
#define LWIP_TCP_KEEPALIVE 1
#define SO_REUSE 1

#define LWIP_NETIF_HOSTNAME 1
#define LWIP_NETIF_STATUS_CALLBACK 1
#define LWIP_HAVE_LOOPIF 1          /* 127.0.0.1: программы одной ОС говорят друг с другом */
#define LWIP_NETIF_LOOPBACK 1
#define LWIP_LOOPBACK_MAX_PBUFS 128

#define LWIP_CHKSUM_ALGORITHM 3     /* складывать словами по четыре байта */
#define LWIP_STATS 0
#define LWIP_HOOK_FILENAME "hooks.h"
