// Каждый вызов, который не кончился сразу, становится ожиданием, и после любого события attempt() пробует довести его
// до конца. Как ждут — в common/waits.hpp.
#include "flows.hpp"
#include "sockets.hpp"
#include <cstdlib>
#include <new>
#include "fair.hpp"
#include "firewall.hpp"
#include "light.hpp"
#include "links.hpp"
#include "proxy.hpp"
#include "stranger.hpp"
#include "lwip/dns.h"
#include "lwip/etharp.h"
#include "lwip/icmp.h"
#include "lwip/inet_chksum.h"
#include "lwip/ip4.h"
#include "lwip/igmp.h"
#include "lwip/priv/tcp_priv.h"
#include "lwip/sys.h"
#include "lwip/tcp.h"
#include "lwip/udp.h"
#include "net.h"
#include "waits.hpp"

namespace {

using namespace waits;

// Сокеты, запросы имён и подписки программы делят между собой (fair.hpp). То, что сверх их доли, — службам: ftp, smb, tls и обновлению
// сеть нужна и тогда, когда программы взяли всё, что могли.
constexpr int socket_limit = 240, program_sockets = 96;
constexpr int program_searches = 48;      // из DNS_TABLE_SIZE
constexpr int watcher_limit = 64, program_watchers = 32;
constexpr int remembered_limit = 256;     // закрытых соединений в TIME_WAIT
// Данных, которые служба держит за всех: пришло, но не прочитано; отдано службе, но не дошло. Их делят все, по тому же правилу.
constexpr uint32_t store_limit = 3 << 20;
// Столько в каждую сторону у сокета есть всегда, даже если доля исчерпана. Иначе программа, которая забыла прочитать одни соединения и
// ждёт данных из другого, не дождалась бы их никогда.
constexpr uint32_t socket_least = 16 * 1024;
constexpr uint32_t first_window = 0xFFFF;  // столько собеседник может прислать, пока программа ничего не прочла; потом — до TCP_WND
constexpr uint32_t piece_cost = 128;      // и пустая посылка занимает память: заголовки, запись о ней
uint32_t cost_of(const pbuf* data) { return data->tot_len + pbuf_clen(data) * piece_cost; }
constexpr uint32_t datagram_store = 128 * 1024;  // столько непрочитанного держит сокет UDP
constexpr int backlog_limit = 16;
Light light;                              // светодиод: программы принимают и отдают данные

struct Piece { Piece* next; pbuf* data; net_address from; };  // принятое: кусок потока TCP или посылка UDP

struct Socket {
  Socket* next;
  uint32_t id, client;
  Holder holder;
  tcp_pcb* tcp;
  udp_pcb* udp;
  uint8_t kind, failure;                  // NET_TCP …; NET_E_…, 0 — всё в порядке
  uint16_t detail;                        // у NET_E_PROXY — что он ответил; у NET_E_FORBIDDEN — какого доступа не хватило
  uint8_t access;                         // куда его хозяину можно: NET_ACCESS_…
  uint8_t limit;                          // и дальше чего ему нельзя, что бы ни выбрал человек: так сказано в описании модуля
  bool came;                              // соединение начали не мы: пришли к нам
  bool outside;                           // соединён через прокси: собеседник — в интернете, какой бы адрес ни был у прокси
  uint32_t written[8];                    // UDP: кому писали, последние адреса. Из интернета ответить могут только они
  uint8_t written_at;
  bool listening, connecting, connected;
  uint32_t finding;                       // узнаём адрес по имени: номер запроса; потом соединимся
  uint16_t port;                          // с этим портом
  Tunnel* tunnel;                         // соединяемся через прокси: разговор с ним ещё не кончен
  bool ended;                             // собеседник больше ничего не пришлёт
  bool finished;                          // мы больше ничего не отправим
  Piece *first, *last;                    // непрочитанное
  uint32_t window;                        // сколько собеседник может прислать, не дожидаясь, пока мы прочтём
  uint32_t stored, offset;                // сколько памяти оно заняло; сколько из первого куска уже отдано
  net_address own, peer;
  ip4_addr_t group;                       // UDP: группа, в которую сокет вступил (NET_JOIN)
  bool joined;
  Socket* owner;                          // соединение ещё в очереди этого слушающего сокета
  Watch watch;
  Counter counter;                        // сколько прошло и чьё это соединение: для NET_FLOWS
};
Socket* sockets;
uint32_t next_id;           // начинается со случайного: номер, оставшийся у программы от прежнего запуска службы, к чужому сокету не подойдёт

struct Lookup : Wait {                    // ждёт клиент; у NET_FIND — ещё и ответ сервера имён
  uint32_t find;                          // номер запроса
  uint8_t found;                          // 0 — ответа ещё нет, 1 — есть, 2 — отказ
  ip_addr_t address;
  uint32_t sent, took, ttl;               // NET_PING: когда ушла проба; сколько мс шёл ответ и его TTL. find — метка пробы
};
Queue<Lookup, OS_CALL_LIMIT> waiting;
uint32_t next_find = 1;
bool untold;                              // событие не поместилось в очередь клиента: сказать позже

struct Watcher { int port; uint32_t client; Holder holder; } network_watchers[watcher_limit];
struct Search { uint32_t number; Holder holder; } searches[DNS_TABLE_SIZE];  // запросы, на которые сервер имён ещё не ответил; number 0 — нет
bool tight;                               // данных набралось много: проверять доли (решает sockets_advance)

// ---- Мелочи ----

net_address address_of(const ip_addr_t* ip, uint16_t port) {
  net_address a = {};
  if (ip) memcpy(a.ip, ip, 4);
  a.port = port;
  a.family = 4;
  return a;
}
bool address_from(const uint8_t* input, uint32_t size, ip_addr_t& ip, uint16_t& port) {
  net_address a;
  if (size < sizeof a) return false;
  memcpy(&a, input, sizeof a);
  if (a.family != 4) return false;
  memcpy(&ip, a.ip, 4);
  port = a.port;
  return true;
}

Socket* find(uint32_t id, uint32_t client) {
  for (Socket* s = sockets; s; s = s->next) if (s->id == id && s->client == client && !s->owner) return s;
  return nullptr;
}
Socket* find_any(uint32_t id) {
  for (Socket* s = sockets; s; s = s->next) if (s->id == id) return s;
  return nullptr;
}

// ---- Кому можно ----
//
// Правила и память об отказах — в firewall.cpp, здесь только вопросы к ним. Доступ сокет помнит сам: его дают при открытии по имени
// программы, для которой он открыт, а sockets_judge() обновляет, когда человек сменил правила.

// Докуда пускает право модуля: net — до интернета, net.home — только по дому. NET_ACCESS_NONE — нет ни того, ни другого.
uint8_t limit_of(const os_request& r) {
  return os_right(r.token, "net") == 1 ? NET_ACCESS_ALL : os_right(r.token, "net.home") == 1 ? NET_ACCESS_HOME : NET_ACCESS_NONE;
}
uint8_t access_within(const char* client, uint8_t limit) {
  const uint8_t rule = firewall_access(client);
  return rule < limit ? rule : limit;
}
// Человеку говорим об отказе, только если дело в его правиле: предел из описания модуля он сменить не может.
void note(const char* client, uint8_t wanted, const char* host, const net_address* to) {
  if (firewall_access(client) < wanted) firewall_note(client, wanted, host, to);
}
Answer forbidden(const char* client, uint8_t wanted, const char* host, const net_address* to) {
  note(client, wanted, host, to);
  return refused(NET_E_FORBIDDEN, wanted);
}
// Нельзя ли сокету к этому адресу. Доступ, которого не хватило; 0 — можно.
uint8_t barred(const Socket& s, const ip_addr_t& ip, uint16_t port) {
  const uint8_t wanted = s.outside ? static_cast<uint8_t>(NET_ACCESS_ALL) : firewall_wanted(ip, port);
  if (s.access >= wanted) return 0;
  const net_address to = address_of(&ip, port);
  note(s.counter.client, wanted, s.counter.host, &to);
  return wanted;
}

// ---- Доли ----

// Соединение, которое программа закрыла, lwIP доводит до конца сам: досылает последнее, ждёт прощания. Память оно ещё занимает, и чья
// она, помнит callback_arg (let_go).
template <class Action> void each_leaving(Action action) {
  for (tcp_pcb* pcb = tcp_active_pcbs; pcb; ) {
    tcp_pcb* const next = pcb->next;
    if (!pcb->errf && pcb->state > ESTABLISHED) action(pcb, static_cast<Holder>(reinterpret_cast<uintptr_t>(pcb->callback_arg)));
    pcb = next;
  }
}

// Место для ещё одного сокета. Если его нет, программа расплачивается соединением, которое сама закрыла раньше всех.
bool make_room(Holder holder) {
  for (;;) {
    Taken taken;
    tcp_pcb* oldest = nullptr;            // новые lwIP ставит в начало списка
    for (const Socket* s = sockets; s; s = s->next) taken.add(s->holder, holder);
    each_leaving([&](tcp_pcb* pcb, Holder whose) { taken.add(whose, holder); if (whose == holder) oldest = pcb; });
    if (taken.room(holder, program_sockets, socket_limit)) return true;
    if (!oldest) return false;
    tcp_abort(oldest);
  }
}

// Закрытое соединение lwIP помнит ещё две минуты (TIME_WAIT). Программа, которая без конца соединяется и закрывает, заняла бы так всю
// память и все номера портов, поэтому самые старые забываем раньше.
void forget_old() {
  int count = 0;
  for (tcp_pcb* pcb = tcp_tw_pcbs; pcb; ) {
    tcp_pcb* const next = pcb->next;
    if (++count > remembered_limit) tcp_abort(pcb);
    pcb = next;
  }
}

uint32_t early(const tcp_pcb& pcb) {      // пришло раньше времени: перед этими кусками один пропал
  uint32_t bytes = 0;
  for (const tcp_seg* part = pcb.ooseq; part; part = part->next) bytes += part->len + piece_cost;
  return bytes;
}
uint32_t inside(const tcp_pcb& pcb) {     // всё, что держит сам lwIP; refused_data — кусок, для которого в прошлый раз не нашлось места
  return TCP_SND_BUF - tcp_sndbuf(&pcb) + early(pcb) + (pcb.refused_data ? cost_of(pcb.refused_data) : 0);
}
struct Stored { uint32_t his, all; };
Stored count_stored(Holder holder) {
  Stored stored = {};
  const auto add = [&](Holder whose, uint32_t bytes) { stored.all += bytes; if (whose == holder) stored.his += bytes; };
  for (const Socket* s = sockets; s; s = s->next) add(s->holder, s->stored + (s->tcp && !s->listening ? inside(*s->tcp) : 0));
  each_leaving([&](const tcp_pcb* pcb, Holder whose) { add(whose, inside(*pcb)); });
  return stored;
}
// Сколько ещё данных можно держать за этого клиента. Программе — не больше трети свободного, службе — не больше, чем свободно.
uint32_t store_room(Holder holder) {
  const Stored stored = count_stored(holder);
  const uint32_t times = holder & 1 ? 3 : 1, used = times * stored.his + stored.all;
  return used < store_limit ? (store_limit - used) / (times + 1) : 0;
}

Socket* add_socket(uint32_t client, Holder holder, uint8_t kind) {
  forget_old();
  if (!make_room(holder)) return nullptr;
  Socket* const s = static_cast<Socket*>(calloc(1, sizeof(Socket)));
  if (!s) return nullptr;
  while (!next_id || find_any(next_id)) ++next_id;
  s->id = next_id++;
  s->client = client;
  s->holder = holder;
  s->kind = kind;
  s->own = s->peer = address_of(nullptr, 0);
  s->next = sockets;
  sockets = s;
  return s;
}

void drop_piece(Socket& s) {
  Piece* const piece = s.first;
  s.first = piece->next;
  if (!s.first) s.last = nullptr;
  s.stored -= cost_of(piece->data);
  s.offset = 0;
  pbuf_free(piece->data);
  free(piece);
}
bool add_piece(Socket& s, pbuf* data, const net_address& from) {
  Piece* const piece = static_cast<Piece*>(malloc(sizeof(Piece)));
  if (!piece) return false;
  *piece = {nullptr, data, from};
  (s.last ? s.last->next : s.first) = piece;
  s.last = piece;
  s.stored += cost_of(data);
  waiting.dirty = true;
  return true;
}

// ---- Что сообщает TCP ----

// Соединением дальше управляет сам lwIP: доведёт до конца и освободит память.
void let_go(Socket& s) {
  tcp_pcb* const pcb = s.tcp;
  s.tcp = nullptr;
  if (!pcb) return;
  tcp_arg(pcb, reinterpret_cast<void*>(static_cast<uintptr_t>(s.holder)));  // чьё оно: each_leaving()
  if (s.listening) { tcp_accept(pcb, nullptr); return; }
  tcp_recv(pcb, nullptr);
  tcp_sent(pcb, nullptr);
  tcp_err(pcb, nullptr);
}

// Прокси не пустил. detail — его ответ; 0 — он молчит.
void proxy_refused(Socket& s, uint32_t detail) {
  s.failure = NET_E_PROXY;
  s.detail = detail;
  s.connecting = false;
  waiting.dirty = true;
}
void say_to_proxy(Socket& s, const uint8_t* text, uint32_t size) { if (tcp_write(s.tcp, text, size, TCP_WRITE_FLAG_COPY) != ERR_OK) proxy_refused(s, 0); }
// Пришло от прокси. Кончил он говорить — дальше в том же куске могут лежать уже данные сервера.
void hear_proxy(Socket& s, pbuf* data) {
  static uint8_t say[tunnel_say];
  uint32_t at = 0;
  while (at < data->tot_len && s.connecting) {
    uint32_t size = 0, why = 0;
    switch (tunnel_take(*s.tunnel, pbuf_get_at(data, at++), say, size, why)) {
      case Told::More: break;
      case Told::Say: say_to_proxy(s, say, size); break;
      case Told::No: proxy_refused(s, why); break;
      case Told::Open:
        free(s.tunnel);
        s.tunnel = nullptr;
        s.connecting = false;
        s.connected = waiting.dirty = true;
    }
  }
  if (!s.connected) at = data->tot_len;
  tcp_recved(s.tcp, at);
  data = pbuf_free_header(data, at);
  if (data && !add_piece(s, data, {})) { pbuf_free(data); s.failure = NET_E_LOST; }
}

err_t on_receive(void* argument, tcp_pcb*, pbuf* data, err_t) {
  Socket& s = *static_cast<Socket*>(argument);
  if (s.tunnel) {
    if (data) hear_proxy(s, data);
    else if (s.connecting) proxy_refused(s, 0);  // положил трубку, не ответив
    return ERR_OK;
  }
  if (!data) {
    s.ended = waiting.dirty = true;
    // Обе стороны закончили. Ссылку на соединение отпускаем: из состояния TIME_WAIT lwIP удалит его молча.
    if (s.finished) let_go(s);
    return ERR_OK;
  }
  // При ERR_MEM lwIP оставит этот кусок у себя и предложит позже, а новые принимать перестанет: собеседник пришлёт их ещё раз.
  return (s.stored < socket_least || store_room(s.holder) >= cost_of(data)) && add_piece(s, data, {}) ? ERR_OK : ERR_MEM;
}
err_t on_sent(void*, tcp_pcb*, uint16_t) { waiting.dirty = true; return ERR_OK; }
void on_error(void* argument, err_t error) {  // соединения уже нет, память lwIP освободил
  Socket& s = *static_cast<Socket*>(argument);
  s.tcp = nullptr;
  waiting.dirty = true;
  if (error == ERR_CLSD) { s.ended = true; return; }  // закрылось обычным порядком
  if (s.tunnel) { if (s.connecting) proxy_refused(s, 0); return; }
  s.failure = error != ERR_RST ? NET_E_LOST : s.connecting ? NET_E_REFUSED : NET_E_RESET;
  s.connecting = false;
}
void remember_addresses(Socket& s) {
  s.own = address_of(&s.tcp->local_ip, s.tcp->local_port);
  s.peer = address_of(&s.tcp->remote_ip, s.tcp->remote_port);
}
void attach(Socket& s, tcp_pcb* pcb) {
  s.tcp = pcb;
  tcp_arg(pcb, &s);
  tcp_recv(pcb, on_receive);
  tcp_sent(pcb, on_sent);
  tcp_err(pcb, on_error);
}
// Окно. lwIP открывает его сразу целиком, 128 КБ, и десяток соединений, из которых никто не читает, занял бы больше мегабайта. Поэтому
// начинаем с половины и прибавляем, когда программа читает: сколько прочла, на столько окно и выросло.
void set_window(Socket& s, uint32_t size) {
  s.window = size;
  s.tcp->rcv_wnd = s.tcp->rcv_ann_wnd = size;
  s.tcp->rcv_ann_right_edge = s.tcp->rcv_nxt + size;
}
void open_window(Socket& s, uint32_t given) {
  flows_count(s.counter, true, given);
  uint32_t more = TCP_WND_MAX(s.tcp) - s.window;
  if (more > given) more = given;
  if (store_room(s.holder) < s.window + more) more = 0;
  s.window += more;
  for (uint32_t left = given + more; left; ) {
    const uint16_t part = left > 0xFFFF ? 0xFFFF : left;
    tcp_recved(s.tcp, part);
    left -= part;
  }
}

err_t on_connected(void* argument, tcp_pcb*, err_t) {
  Socket& s = *static_cast<Socket*>(argument);
  if (s.tcp->rcv_wnd > first_window) set_window(s, first_window);
  else s.window = s.tcp->rcv_wnd;
  remember_addresses(s);
  if (s.tunnel) {                         // это ответил прокси. Программе скажем, когда ответит сам сервер
    uint8_t say[tunnel_say];
    say_to_proxy(s, say, tunnel_hello(*s.tunnel, say));
    return ERR_OK;
  }
  s.connecting = false;
  s.connected = waiting.dirty = true;
  return ERR_OK;
}
err_t on_accept(void* argument, tcp_pcb* pcb, err_t error) {
  Socket* const listener = static_cast<Socket*>(argument);
  if (error != ERR_OK || !pcb || !listener) return ERR_VAL;
  if (!firewall_home(pcb->remote_ip) || listener->access < NET_ACCESS_HOME) return ERR_VAL;  // из интернета к нам не ходят: lwIP оборвёт
  Socket* const s = add_socket(listener->client, listener->holder, NET_TCP);
  if (!s) return ERR_MEM;                 // lwIP оборвёт соединение
  s->owner = listener;
  s->limit = listener->limit;
  s->access = listener->access;
  s->came = true;
  flows_name(s->counter, listener->counter.client);  // соединение пришло к той же программе
  s->connected = true;
  attach(*s, pcb);
  if (pcb->rcv_wnd > first_window) set_window(*s, first_window);
  else s->window = pcb->rcv_wnd;
  remember_addresses(*s);
  tcp_backlog_delayed(pcb);               // место в очереди занято, пока программа его не примет
  waiting.dirty = true;
  return ERR_OK;
}

void on_datagram(void* argument, udp_pcb*, pbuf* data, const ip_addr_t* from, uint16_t port) {
  Socket& s = *static_cast<Socket*>(argument);
  // Из интернета слушаем только тех, кому писали сами; кому нельзя в сеть вовсе, тот не слышит никого.
  bool known = firewall_home(*from);
  for (const uint32_t ip : s.written) known |= ip && ip == ip4_addr_get_u32(from);
  if (!known || s.access < NET_ACCESS_HOME) { pbuf_free(data); return; }
  const uint32_t cost = cost_of(data);
  if (s.stored + cost > datagram_store || (s.stored >= socket_least && store_room(s.holder) < cost) || !add_piece(s, data, address_of(from, port))) pbuf_free(data);
}

uint32_t begin_connect(Socket& s, const ip_addr_t& ip, uint16_t port) {  // 0 — началось, иначе NET_E_...
  if (s.tunnel && proxy_met(ip)) sockets_judge();  // с этим адресом кто-то мог уже говорить как с домашним
  if (const uint8_t wanted = barred(s, ip, port)) { s.detail = wanted; return NET_E_FORBIDDEN; }
  if (!links_reach(ip)) return NET_E_NO_WAY;
  if (!s.tcp) return s.failure ? s.failure : static_cast<uint32_t>(NET_E_NOT_CONNECTED);
  const err_t error = tcp_connect(s.tcp, &ip, port, on_connected);
  s.connecting = error == ERR_OK;
  return error == ERR_OK ? 0 : error == ERR_USE ? NET_E_PORT_BUSY : NET_E_NO_WAY;
}

Answer begun(const Socket& s, uint32_t why) { return why ? refused(why, why == NET_E_FORBIDDEN ? s.detail : 0) : pending; }  // что сказать после begin_connect

void on_found(const char*, const ip_addr_t* address, void* argument) {
  const uint32_t number = static_cast<uint32_t>(reinterpret_cast<uintptr_t>(argument));
  for (Search& search : searches) if (search.number == number) search = {};
  for (Socket* s = sockets; s; s = s->next) {
    if (s->finding != number) continue;
    s->finding = 0;
    s->connecting = false;
    if (!address && s->tunnel) proxy_refused(*s, 0);
    else s->failure = address ? begin_connect(*s, *address, s->port) : static_cast<uint32_t>(NET_E_NO_NAME);
    waiting.dirty = true;
    return;
  }
  waiting.each([&](Lookup& w) {
    if (w.code != NET_FIND || w.find != number) return;
    w.found = address ? 1 : 2;
    if (address) w.address = *address;
    waiting.dirty = true;
  });
}

void close_socket(Socket* s) {
  for (Socket* child = sockets; child; ) {
    Socket* const next = child->next;
    if (child->owner == s) { child->owner = nullptr; close_socket(child); child = sockets; }  // список изменился: сначала
    else child = next;
  }
  for (Socket** link = &sockets; *link; link = &(*link)->next) if (*link == s) { *link = s->next; break; }
  if (s->tcp) {
    tcp_pcb* const pcb = s->tcp;
    let_go(*s);
    // Полное ли окно, lwIP сверяет с TCP_WND: по этому он судит, всё ли прочитано.
    if (!s->listening && !s->first && !pcb->refused_data) pcb->rcv_wnd = TCP_WND_MAX(pcb);
    // Непрочитанное осталось — lwIP оборвёт соединение: собеседник узнает, что его слова пропали.
    if (tcp_close(pcb) != ERR_OK) tcp_abort(pcb);
  }
  if (s->udp && s->joined) igmp_leavegroup(IP4_ADDR_ANY4, &s->group);
  if (s->udp) udp_remove(s->udp);
  while (s->first) drop_piece(*s);
  s->watch.close();
  free(s->tunnel);
  free(s);
  waiting.dirty = true;                   // кто ждал этот сокет — получит отказ
}

// ---- Готовность ----

bool has_connection(const Socket& s) {
  for (const Socket* child = sockets; child; child = child->next) if (child->owner == &s) return true;
  return false;
}
uint32_t send_room(const Socket& s) {     // сколько ещё взять на отправку
  const uint32_t taken = TCP_SND_BUF - tcp_sndbuf(s.tcp), least = taken < socket_least ? socket_least - taken : 0, room = store_room(s.holder);
  const uint32_t share = room > least ? room : least;
  return share < tcp_sndbuf(s.tcp) ? share : tcp_sndbuf(s.tcp);
}
bool may_send(const Socket& s) { return s.tcp && s.connected && !s.finished && tcp_sndbuf(s.tcp) && tcp_sndqueuelen(s.tcp) < TCP_SND_QUEUELEN - 4 && (!tight || send_room(s)); }
uint32_t ready(const Socket& s) {
  uint32_t mask = 0;
  if (s.failure) return NET_CAN_RECEIVE | NET_CAN_SEND | NET_FAILED;
  if (s.listening ? has_connection(s) : s.first || s.ended) mask |= NET_CAN_RECEIVE;
  if (s.kind == NET_UDP || may_send(s)) mask |= NET_CAN_SEND;
  return mask;
}

// ---- Попытки ----

Answer connect_more(Wait&, Socket& s) {
  if (s.connected) return done();
  if (s.failure) return refused(s.failure, s.detail);
  return s.connecting ? pending : refused(NET_E_NOT_CONNECTED);
}

Answer accept_more(Wait& w, Socket& s) {
  Socket* oldest = nullptr;               // новые сокеты встают в начало списка: последний найденный — самый старый
  for (Socket* child = sockets; child; child = child->next) if (child->owner == &s) oldest = child;
  if (s.failure) return refused(s.failure, s.detail);
  if (!oldest) return s.listening ? pending : failed(OS_E_BAD_VALUE);
  if (os_store(w.token, 0, &oldest->peer, sizeof oldest->peer) < 0) return failed(OS_E_BAD_HANDLE);
  oldest->owner = nullptr;
  if (oldest->tcp) tcp_backlog_accepted(oldest->tcp);
  return done(oldest->id);
}

Answer send_more(Wait& w, Socket& s) {
  static uint8_t part[8192];
  if (waiting.sending_before(w)) return pending;
  if (s.failure) return w.done ? done(w.done) : refused(s.failure, s.detail);
  if (!s.connected) return s.connecting ? pending : refused(NET_E_NOT_CONNECTED);
  if (s.finished || !s.tcp) return refused(NET_E_NOT_CONNECTED);
  while (w.done < w.size && may_send(s)) {
    uint32_t size = w.size - w.done;
    if (size > sizeof part) size = sizeof part;
    if (const uint32_t room = send_room(s); size > room) size = room;
    if (!size) break;
    const int got = os_fetch(w.token, w.done, part, size);
    if (got <= 0) return failed(OS_E_BAD_HANDLE);  // клиент не дождался и ушёл
    if (tcp_write(s.tcp, part, got, TCP_WRITE_FLAG_COPY | (w.done + got < w.size ? TCP_WRITE_FLAG_MORE : 0)) != ERR_OK) break;
    w.done += got;
    flows_count(s.counter, false, got);
    light.show(LIGHT_SENT);
  }
  tcp_output(s.tcp);
  return w.done == w.size ? done(w.done) : pending;
}

// Скопировать клиенту кусок данных с его места offset. Возвращает, сколько отдано, или ошибку.
int store(uint32_t token, uint32_t at, const pbuf* data, uint32_t offset, uint32_t limit) {
  uint32_t given = 0;
  for (const pbuf* part = data; part && given < limit; part = part->next) {
    if (offset >= part->len) { offset -= part->len; continue; }
    uint32_t size = part->len - offset;
    if (size > limit - given) size = limit - given;
    const int stored = os_store(token, at + given, static_cast<const uint8_t*>(part->payload) + offset, size);
    if (stored < 0) return stored;
    given += size;
    offset = 0;
  }
  return given;
}

// Данные пропадать не должны: сначала клиент получает ответ, и только потом они уходят из очереди.
Answer receive_tcp(Wait& w, Socket& s) {
  if (!s.first) {
    if (s.ended) return done(0);
    if (s.failure) return refused(s.failure, s.detail);
    return s.connected || s.connecting ? pending : refused(NET_E_NOT_CONNECTED);
  }
  if (!w.size) return failed(OS_E_BAD_VALUE);
  uint32_t given = 0, offset = s.offset;
  for (const Piece* piece = s.first; piece && given < w.size; piece = piece->next) {
    const int stored = store(w.token, given, piece->data, offset, w.size - given);
    if (stored < 0) return failed(OS_E_BAD_HANDLE);
    given += stored;
    offset = 0;
  }
  light.show(LIGHT_RECEIVED);
  const uint32_t ret[4] = {given};
  if (os_reply(w.token, OS_OK, ret, nullptr, 0) < 0 || w.flags & NET_PEEK) return answered;
  uint32_t left = given;
  while (left) {
    const uint32_t rest = s.first->data->tot_len - s.offset;
    if (left < rest) { s.offset += left; break; }
    left -= rest;
    drop_piece(s);
  }
  if (s.tcp) open_window(s, given);
  if (s.tcp && s.tcp->refused_data) tcp_process_refused_data(s.tcp);  // раньше для этого куска не было места
  return answered;
}
Answer receive_udp(Wait& w, Socket& s) {
  if (!s.first) {                          // запретили сеть — ждать больше нечего
    const uint8_t wanted = s.connected ? firewall_wanted(s.udp->remote_ip, s.udp->remote_port) : static_cast<uint8_t>(NET_ACCESS_HOME);
    return s.access < wanted ? refused(NET_E_FORBIDDEN, wanted) : pending;
  }
  const uint32_t head = w.code == NET_RECEIVE_FROM ? sizeof(net_address) : 0;
  const pbuf* const data = s.first->data;
  const uint32_t whole = data->tot_len;
  if (w.size < head) return failed(OS_E_BAD_VALUE);
  if (head && os_store(w.token, 0, &s.first->from, head) < 0) return failed(OS_E_BAD_HANDLE);
  const int stored = store(w.token, head, data, 0, w.size - head);
  if (stored < 0) return failed(OS_E_BAD_HANDLE);
  light.show(LIGHT_RECEIVED);
  const uint32_t ret[4] = {static_cast<uint32_t>(stored), whole};
  if (os_reply(w.token, OS_OK, ret, nullptr, 0) >= 0 && !(w.flags & NET_PEEK)) drop_piece(s);
  return answered;
}

Answer find_more(Lookup& w) {
  if (!w.found) return pending;
  if (w.found == 2) return refused(NET_E_NO_NAME);
  const net_address a = address_of(&w.address, 0);
  return os_store(w.token, 0, &a, sizeof a) < 0 ? failed(OS_E_BAD_HANDLE) : done(1);
}

// ---- Проба связи: «эхо» ICMP, то, что делает команда ping ----
//
// Плата шлёт машине посылку «эхо» и ждёт её же обратно: вернулась — машина жива и дорога до неё есть, а время в пути видно.
// В каждой пробе — наш номер (случайный: по нему свои ответы отличаются от чужих) и номер самой пробы; вместе они — метка, по
// которой ответ находит того, кто его ждёт.
//
// Посылка уходит обычным выводом IP (ip4_output). Ответ стек сам никому не отдаёт — он его молча выбрасывает, — поэтому ловим
// его на входе, крючком LWIP_HOOK_IP4_INPUT (lwip/hooks.h): через net_echo_reply проходит каждая пришедшая посылка IP.

uint16_t echo_id;                         // 0 — проб ещё не было

Answer start_ping(Lookup& w, const os_request& r, const uint8_t* input, uint32_t size) {
  ip_addr_t to;
  uint16_t port;
  const uint8_t limit = limit_of(r);
  if (!limit) return failed(OS_E_DENIED);
  if (!address_from(input, size, to, port)) return failed(OS_E_BAD_VALUE);
  if (const uint8_t wanted = firewall_wanted(to, 0); access_within(r.from, limit) < wanted) {
    const net_address there = address_of(&to, 0);
    return forbidden(r.from, wanted, "", &there);
  }
  while (!echo_id) os_random(&echo_id, sizeof echo_id);
  constexpr uint16_t body = 32;           // столько же байтов шлёт ping в Windows
  const uint16_t sequence = static_cast<uint16_t>(r.arg[1]);
  pbuf* const p = pbuf_alloc(PBUF_IP, sizeof(icmp_echo_hdr) + body, PBUF_RAM);
  if (!p) return failed(OS_E_NO_MEMORY);
  icmp_echo_hdr* const request = static_cast<icmp_echo_hdr*>(p->payload);
  ICMPH_TYPE_SET(request, ICMP_ECHO);
  ICMPH_CODE_SET(request, 0);
  request->chksum = 0;
  request->id = lwip_htons(echo_id);
  request->seqno = lwip_htons(sequence);
  uint8_t* const letters = static_cast<uint8_t*>(p->payload) + sizeof *request;
  for (uint16_t i = 0; i < body; ++i) letters[i] = static_cast<uint8_t>('a' + i % 23);
  request->chksum = inet_chksum(request, sizeof *request + body);
  // Адрес отправителя стек подставит сам — того адаптера, через который лежит дорога.
  const err_t error = ip4_output(p, IP4_ADDR_ANY4, &to, 64, 0, IP_PROTO_ICMP);
  pbuf_free(p);
  if (error != ERR_OK) return error == ERR_MEM ? failed(OS_E_NO_MEMORY) : refused(NET_E_NO_WAY);
  w.find = static_cast<uint32_t>(echo_id) << 16 | sequence;
  w.sent = sys_now();
  return pending;
}

// Сосед по сети из таблицы ARP: адрес и MAC. Спрашивают по счёту: нулевой, первый… — пока не кончатся.
Answer neighbour(const os_request& r) {
  if (stranger(r) && !limit_of(r)) return failed(OS_E_DENIED);  // кто ещё есть в доме, без права на сеть знать незачем
  uint32_t left = r.arg[0];
  for (size_t i = 0; i < ARP_TABLE_SIZE; ++i) {
    ip4_addr_t* ip;
    netif* card;
    eth_addr* mac;
    if (!etharp_get_entry(i, &ip, &card, &mac)) continue;
    if (left--) continue;
    net_neighbour n = {};
    memcpy(n.ip, ip, 4);
    memcpy(n.mac, mac->addr, 6);
    return os_store(r.token, 0, &n, sizeof n) < 0 ? failed(OS_E_BAD_ADDRESS) : done();
  }
  return failed(OS_E_NOT_FOUND);
}

Answer attempt(Lookup& w) {
  if (w.code == NET_PING) return w.found ? done(w.took, w.ttl) : pending;
  if (w.code == NET_READY) return ready_more(w, sys_now(), [&](uint32_t id) {
    const Socket* const s = find(id, w.client);
    return s ? ready(*s) : static_cast<uint32_t>(NET_FAILED);
  });
  if (w.code == NET_FIND) return find_more(w);
  Socket* const s = find_any(w.socket);
  if (!s) return failed(OS_E_BAD_HANDLE);
  switch (w.code) {
    case NET_CONNECT: case NET_CONNECT_TO: return connect_more(w, *s);
    case NET_ACCEPT: return accept_more(w, *s);
    case NET_SEND: return send_more(w, *s);
    default: return s->kind == NET_UDP ? receive_udp(w, *s) : receive_tcp(w, *s);
  }
}

// ---- Операции ----

Answer open(const os_request& r, const uint8_t* input, uint32_t input_size) {
  const uint8_t limit = limit_of(r);
  if (!limit) return failed(OS_E_DENIED);
  // Посредник — служба tls — открывает соединения для других и говорит, для кого: иначе всё, что зашифровано, принадлежало бы ей одной.
  char whose[OS_NAME_SIZE] = {};
  if (input_size && (input_size >= sizeof whose || os_right(r.token, "net.relay") != 1)) return failed(OS_E_DENIED);
  if (input_size) memcpy(whose, input, input_size); else strncpy(whose, r.from, sizeof whose - 1);
  if (r.arg[0] != NET_TCP && r.arg[0] != NET_UDP) return failed(OS_E_BAD_VALUE);
  Socket* const s = add_socket(r.client, holder_of(r), r.arg[0]);
  if (!s) return failed(OS_E_FULL);
  if (r.arg[0] == NET_UDP) {
    s->udp = udp_new();
    if (s->udp) udp_recv(s->udp, on_datagram, s);
  } else if (tcp_pcb* const pcb = tcp_new()) {
    attach(*s, pcb);
  }
  if (!s->udp && !s->tcp) { close_socket(s); return failed(OS_E_NO_MEMORY); }
  flows_name(s->counter, whose);
  s->limit = limit;
  s->access = access_within(whose, limit);
  return done(s->id);
}

// ---- Передачи, как их видит человек ----

Answer tell_flow(const os_request& r, const uint8_t* input, uint32_t input_size) {
  if (!limit_of(r)) return failed(OS_E_DENIED);
  net_flow flow;
  if (input_size != sizeof flow) return failed(OS_E_BAD_VALUE);
  memcpy(&flow, input, sizeof flow);
  const int number = flows_tell(r.client, r.from, flow);
  return number < 0 ? failed(number) : done(static_cast<uint32_t>(number));
}
Answer list_flows(const os_request& r) {
  uint32_t index = 0, count = 0, at = 0;
  net_flow flow;
  const auto give = [&] {
    if (index++ < r.arg[0]) return true;
    if (at + sizeof flow > r.out_size) return false;
    if (os_store(r.token, at, &flow, sizeof flow) < 0) return false;
    at += sizeof flow;
    ++count;
    return true;
  };
  bool all = true;
  for (uint32_t i = 0; all && flows_at(i, flow); ++i) all = give();
  // Своя же плата, разговоры внутри неё — не сеть.
  for (Socket* s = sockets; all && s; s = s->next) {
    if (!s->connected || s->peer.ip[0] == 127 || flows_explained(s->counter.client)) continue;
    if (flows_guess(s->counter, s->id & 0x7FFFFFFF, s->peer, flow)) all = give();
  }
  Answer answer = done(count);
  answer.ret[1] = all ? 0 : r.arg[0] + count;
  return answer;
}

// Два списка для «Настроек» и панели отдаются одинаково: сколько поместилось и с какого продолжить. one(номер, запись) — false, если больше нет.
template <class Record, class One> Answer list_all(const os_request& r, One one) {
  if (os_right(r.token, "settings.write") != 1) return failed(OS_E_DENIED);
  Record record;
  uint32_t count = 0;
  for (; one(r.arg[0] + count, record); ++count) {
    if ((count + 1) * sizeof record > r.out_size) {
      Answer part = done(count);
      part.ret[1] = r.arg[0] + count;
      return part;
    }
    if (os_store(r.token, count * sizeof record, &record, sizeof record) < 0) return failed(OS_E_BAD_ADDRESS);
  }
  return done(count);
}
bool talk_at(uint32_t index, net_talk& talk) {
  const Socket* s = sockets;
  while (s && index) { s = s->next; --index; }
  if (!s) return false;
  talk = {};
  memcpy(talk.client, s->counter.client, sizeof talk.client);
  memcpy(talk.host, s->counter.host, sizeof talk.host);
  talk.own = s->own;
  talk.peer = s->peer;
  talk.kind = s->kind;
  talk.state = s->listening ? NET_TALK_LISTENS : s->connecting ? NET_TALK_CONNECTS : s->connected && !s->failure ? NET_TALK_RUNS : NET_TALK_OPEN;
  talk.came = s->came;
  talk.access = s->access;
  return true;
}

Answer bind(const os_request& r, Socket& s) {
  if (r.arg[1] > 0xFFFF) return failed(OS_E_BAD_VALUE);
  if (r.arg[1] && os_right(r.token, "net.listen") != 1) return failed(OS_E_DENIED);
  if (s.access < NET_ACCESS_HOME) return forbidden(s.counter.client, NET_ACCESS_HOME, "", nullptr);
  if (s.connected || s.connecting || s.listening || (s.kind == NET_TCP && !s.tcp)) return failed(OS_E_BAD_VALUE);
  if (s.tcp) ip_set_option(s.tcp, SOF_REUSEADDR);  // порт прежнего сервера, чьи соединения ещё закрываются
  const err_t error = s.udp ? udp_bind(s.udp, IP4_ADDR_ANY, r.arg[1]) : tcp_bind(s.tcp, IP4_ADDR_ANY, r.arg[1]);
  if (error != ERR_OK) return refused(NET_E_PORT_BUSY);
  s.own = address_of(nullptr, s.udp ? s.udp->local_port : s.tcp->local_port);
  return done();
}

Answer connect(Socket& s, const uint8_t* input, uint32_t size) {
  ip_addr_t ip;
  uint16_t port;
  if (s.connecting) return pending;       // программа вернулась подождать ещё
  if (!address_from(input, size, ip, port) || !port || s.listening) return failed(OS_E_BAD_VALUE);
  if (s.connected && s.kind == NET_TCP) return failed(OS_E_EXISTS);
  if (s.udp) {
    if (const uint8_t wanted = barred(s, ip, port)) return refused(NET_E_FORBIDDEN, wanted);
    if (!links_reach(ip)) return refused(NET_E_NO_WAY);
    if (udp_connect(s.udp, &ip, port) != ERR_OK) return refused(NET_E_NO_WAY);
    s.connected = true;
    s.peer = address_of(&ip, port);
    s.own = address_of(&s.udp->local_ip, s.udp->local_port);
    return done();
  }
  s.outside = false;
  return begun(s, begin_connect(s, ip, port));
}

// Узнать адрес по имени. Ответ придёт в on_found() с номером number, а может найтись и сразу: тогда — ERR_OK.
err_t look_up(Holder holder, const char* name, ip_addr_t* address, uint32_t& number) {
  Taken taken;
  Search* free_place = nullptr;
  for (Search& search : searches) if (search.number) taken.add(search.holder, holder); else free_place = &search;
  if (!free_place || !taken.room(holder, program_searches, DNS_TABLE_SIZE)) return ERR_MEM;
  while (!next_find) ++next_find;
  number = next_find++;
  const err_t error = dns_gethostbyname(strcmp(name, "localhost") ? name : "127.0.0.1", address, on_found, reinterpret_cast<void*>(static_cast<uintptr_t>(number)));
  if (error == ERR_INPROGRESS) *free_place = {number, holder};
  return error;
}
bool good_name(char (&name)[DNS_MAX_NAME_LENGTH], const os_request& r, const uint8_t* input, uint32_t size) {
  if (!size || size >= sizeof name || r.in_size != size || memchr(input, 0, size)) return false;
  memcpy(name, input, size);
  name[size] = 0;
  return true;
}
// Домашние имена знает сервер имён в роутере. Назначен сервер из интернета — спрашивать его за программу, которой в интернет нельзя, не будем:
// имени он всё равно не знает, а в самом вопросе из дома можно вынести что угодно.
bool asks_home(const char* name) {
  ip_addr_t ip;
  return ip4addr_aton(name, &ip) || !strcmp(name, "localhost") || !links_have_dns() || firewall_home(*dns_getserver(0));
}
uint32_t why_not_found() { return links_have_dns() ? NET_E_NO_NAME : NET_E_NO_DNS; }

Answer connect_to(const os_request& r, Socket& s, const uint8_t* input, uint32_t size) {
  char name[DNS_MAX_NAME_LENGTH];
  if (s.connecting) return pending;
  if (s.kind != NET_TCP || s.listening || !r.arg[2] || r.arg[2] > 0xFFFF || !good_name(name, r, input, size)) return failed(OS_E_BAD_VALUE);
  if (s.connected) return failed(OS_E_EXISTS);
  if (s.failure) return refused(s.failure, s.detail);
  uint16_t port = r.arg[2];
  strncpy(s.counter.host, name, sizeof s.counter.host - 1);
  free(s.tunnel);
  s.tunnel = nullptr;
  // По имени видно и то, что спрашивать адрес незачем. К прокси идут только те, кому можно в интернет: туда он и ведёт.
  s.outside = s.access == NET_ACCESS_ALL && proxy_for(name);
  if (const uint8_t wanted = firewall_wanted(name); s.access < wanted) return forbidden(s.counter.client, wanted, name, nullptr);
  if (s.access < NET_ACCESS_ALL && !asks_home(name)) return refused(NET_E_NO_NAME);
  if (s.outside) {                        // соединяемся с прокси, а к серверу соединит он
    s.tunnel = tunnel_new(name, port);
    if (!s.tunnel) return failed(OS_E_NO_MEMORY);
    strcpy(name, proxy_host());
    port = proxy_port();
  }
  ip_addr_t ip;
  uint32_t number;
  const err_t error = look_up(s.holder, name, &ip, number);
  if (error == ERR_OK) return begun(s, begin_connect(s, ip, port));
  if (error == ERR_MEM) return failed(OS_E_FULL);
  if (error != ERR_INPROGRESS || !links_have_dns()) return refused(links_have_dns() && s.tunnel ? static_cast<uint32_t>(NET_E_PROXY) : why_not_found());
  s.finding = number;
  s.port = port;
  s.connecting = true;
  return pending;
}

Answer listen(const os_request& r, Socket& s) {
  if (os_right(r.token, "net.listen") != 1) return failed(OS_E_DENIED);
  if (!s.tcp || s.connected || s.connecting || s.listening) return failed(OS_E_BAD_VALUE);
  if (s.access < NET_ACCESS_HOME) return forbidden(s.counter.client, NET_ACCESS_HOME, "", nullptr);
  const uint8_t length = r.arg[1] < 1 ? 1 : r.arg[1] > backlog_limit ? backlog_limit : r.arg[1];
  tcp_pcb* const old = s.tcp;
  err_t error;
  tcp_pcb* const pcb = tcp_listen_with_backlog_and_err(old, length, &error);
  if (!pcb) return error == ERR_USE ? refused(NET_E_PORT_BUSY) : failed(OS_E_NO_MEMORY);
  s.tcp = pcb;                            // прежнюю запись lwIP заменил короткой
  s.listening = true;
  s.own = address_of(nullptr, pcb->local_port);
  tcp_arg(pcb, &s);
  tcp_accept(pcb, on_accept);
  return done();
}

Answer send_datagram(const os_request& r, Socket& s, const uint8_t* input, uint32_t input_size) {
  if (!s.udp) return failed(OS_E_BAD_VALUE);
  const uint32_t head = r.code == NET_SEND_TO ? sizeof(net_address) : 0;
  ip_addr_t ip = s.udp->remote_ip;
  uint16_t port = s.udp->remote_port;
  if (head ? !address_from(input, input_size, ip, port) || !port : !s.connected) return head ? failed(OS_E_BAD_VALUE) : refused(NET_E_NOT_CONNECTED);
  const uint32_t size = r.in_size - head;
  if (size > 65507) return failed(OS_E_TOO_BIG);
  if (const uint8_t wanted = barred(s, ip, port)) return refused(NET_E_FORBIDDEN, wanted);
  if (!links_reach(ip)) return refused(NET_E_NO_WAY);
  pbuf* const data = pbuf_alloc(PBUF_TRANSPORT, size, PBUF_RAM);
  if (!data) return failed(OS_E_NO_MEMORY);
  const int got = size ? os_fetch(r.token, head, data->payload, size) : 0;
  const err_t error = got == static_cast<int>(size) ? udp_sendto(s.udp, data, &ip, port) : ERR_ARG;
  pbuf_free(data);
  if (error == ERR_RTE) return refused(NET_E_NO_WAY);
  if (error == ERR_ARG) return failed(OS_E_BAD_ADDRESS);
  s.own = address_of(&s.udp->local_ip, s.udp->local_port);
  bool written = false;
  for (const uint32_t one : s.written) written |= one == ip4_addr_get_u32(&ip);
  if (!written) s.written[s.written_at++ % (sizeof s.written / sizeof *s.written)] = ip4_addr_get_u32(&ip);
  light.show(LIGHT_SENT);
  return done(size);                      // не поместилась в адаптер — пропала, как пропадает и в сети
}

Answer finish(Socket& s) {
  if (s.kind != NET_TCP) return failed(OS_E_BAD_VALUE);
  if (s.failure) return refused(s.failure, s.detail);
  if (!s.connected) return refused(NET_E_NOT_CONNECTED);
  if (s.finished) return done();
  if (waiting.sending(s.id)) return failed(OS_E_BUSY);
  if (s.tcp && tcp_shutdown(s.tcp, 0, 1) != ERR_OK) return failed(OS_E_NO_MEMORY);
  s.finished = true;
  if (s.ended) let_go(s);
  return done();
}

Answer set(const os_request& r, Socket& s) {
  if (r.arg[1] == NET_JOIN) {
    // Вступить в группу — на всех адаптерах сразу: с какого придёт посылка, заранее не известно. lwIP сам скажет
    // роутеру, что группа здесь нужна, и повторит это, когда сеть пропадёт и вернётся.
    ip4_addr_t group;
    group.addr = r.arg[2];
    if (!s.udp || s.joined || !ip4_addr_ismulticast(&group)) return failed(OS_E_BAD_VALUE);
    if (s.access < NET_ACCESS_HOME) return forbidden(s.counter.client, NET_ACCESS_HOME, "", nullptr);
    if (igmp_joingroup(IP4_ADDR_ANY4, &group) != ERR_OK) return failed(OS_E_IO);  // ни одного адаптера или нет памяти
    s.group = group;
    s.joined = true;
    udp_set_multicast_ttl(s.udp, 1);      // свои посылки группе дальше местной сети не идут
    return done();
  }
  if (!s.tcp || s.listening) return failed(OS_E_BAD_VALUE);
  if (r.arg[1] == NET_KEEP_ALIVE) {
    if (!r.arg[2]) { ip_reset_option(s.tcp, SOF_KEEPALIVE); return done(); }
    if (r.arg[2] > 86400) return failed(OS_E_BAD_VALUE);
    ip_set_option(s.tcp, SOF_KEEPALIVE);
    s.tcp->keep_idle = r.arg[2] * 1000;
    s.tcp->keep_intvl = 5000;
    s.tcp->keep_cnt = 4;
    return done();
  }
  if (r.arg[1] != NET_NO_DELAY) return failed(OS_E_BAD_VALUE);
  if (r.arg[2]) tcp_nagle_disable(s.tcp); else tcp_nagle_enable(s.tcp);
  return done();
}

Answer watch(const os_request& r) {
  if (r.passed <= 0) return failed(OS_E_BAD_VALUE);
  if (!r.arg[0]) {
    Taken taken;
    for (const Watcher& w : network_watchers) if (w.port) taken.add(w.holder, holder_of(r));
    if (!taken.room(holder_of(r), program_watchers, watcher_limit)) return failed(OS_E_FULL);
    for (Watcher& w : network_watchers) if (!w.port) {
      w = {r.passed, r.client, holder_of(r)};
      const uint32_t arg[4] = {links_online() ? static_cast<uint32_t>(NET_ONLINE) : 0};
      os_post(w.port, NET_CHANGED, arg);  // сразу сказать, как дела сейчас
      return done();
    }
  }
  Socket* const s = find(r.arg[0], r.client);
  if (!s) return failed(OS_E_BAD_HANDLE);
  s->watch.set(r.passed, r.arg[1]);
  waiting.dirty = true;
  return done();
}

Answer start_find(Lookup& w, const os_request& r, const uint8_t* input, uint32_t size) {
  char name[DNS_MAX_NAME_LENGTH];
  const uint8_t limit = limit_of(r);
  if (!limit) return failed(OS_E_DENIED);
  if (!good_name(name, r, input, size)) return failed(OS_E_BAD_VALUE);
  const uint8_t access = access_within(r.from, limit);
  if (const uint8_t wanted = firewall_wanted(name); access < wanted) return forbidden(r.from, wanted, name, nullptr);
  if (access < NET_ACCESS_ALL && !asks_home(name)) return refused(NET_E_NO_NAME);
  const err_t error = look_up(holder_of(r), name, &w.address, w.find);
  if (error == ERR_OK) { w.found = 1; return pending; }
  if (error == ERR_INPROGRESS && links_have_dns()) return pending;
  return error == ERR_MEM ? failed(OS_E_FULL) : refused(why_not_found());
}

}  // namespace

// Каждая пришедшая посылка IP проходит здесь до того, как её разберёт стек. Наших дел два: не впустить чужих (firewall.cpp) и поймать
// ответ на пробу связи (ICMP, вид 0, наш номер) — отметить у того, кто ждёт, и забрать посылку. Всё остальное — не трогать: ответ 0
// значит «разбирай сам».
extern "C" int net_echo_reply(pbuf* p, netif*) {
  if (firewall_stranger(p)) { pbuf_free(p); return 1; }  // просятся из интернета: выбросить молча
  ip_hdr ip;
  if (!echo_id || p->tot_len < sizeof ip || pbuf_copy_partial(p, &ip, sizeof ip, 0) != sizeof ip) return 0;
  // Не ICMP или кусок разрезанной посылки — не наше.
  if (IPH_V(&ip) != 4 || IPH_PROTO(&ip) != IP_PROTO_ICMP || (IPH_OFFSET(&ip) & PP_HTONS(IP_OFFMASK | IP_MF))) return 0;
  icmp_echo_hdr reply;
  if (pbuf_copy_partial(p, &reply, sizeof reply, IPH_HL_BYTES(&ip)) != sizeof reply) return 0;
  if (ICMPH_TYPE(&reply) != ICMP_ER || lwip_ntohs(reply.id) != echo_id) return 0;
  const uint32_t mark = static_cast<uint32_t>(echo_id) << 16 | lwip_ntohs(reply.seqno);
  const uint32_t ttl = IPH_TTL(&ip);
  bool ours = false;
  waiting.each([&](Lookup& w) {
    if (w.code != NET_PING || w.find != mark || w.found) return;
    w.found = 1;
    w.took = sys_now() - w.sent;
    w.ttl = ttl;
    ours = waiting.dirty = true;
  });
  if (!ours) return 0;
  pbuf_free(p);
  return 1;                               // посылку забрали: стеку она больше не нужна
}

extern "C" u32_t net_early_limit(const tcp_pcb* pcb) {
  if (!pcb->errf) return 0;               // программа его закрыла: читать это некому
  return early(*pcb) + store_room(static_cast<const Socket*>(pcb->callback_arg)->holder);
}

void sockets_begin() {
  light.begin();
  os_random(&next_id, sizeof next_id);
}

void sockets_call(const os_request& r, const uint8_t* input, uint32_t input_size) {
  Lookup w = {wait_for(r)};
  uint32_t ms = r.arg[1];
  Answer answer = failed(OS_E_NO_OPERATION);
  bool keep_port = false;
  if (r.code == NET_OPEN) {
    answer = open(r, input, input_size);
  } else if (r.code == NET_WATCH) {
    answer = watch(r);
    keep_port = answer.status == OS_OK;
  } else if (r.code == NET_FIND) {
    ms = r.arg[0];
    answer = start_find(w, r, input, input_size);
  } else if (r.code == NET_READY) {
    ms = r.arg[0];
    answer = start_ready(w, r);
  } else if (r.code == NET_PING) {
    ms = r.arg[0];
    answer = start_ping(w, r, input, input_size);
  } else if (r.code == NET_NEIGHBOUR) {
    answer = neighbour(r);
  } else if (r.code == NET_FLOW) {
    answer = tell_flow(r, input, input_size);
  } else if (r.code == NET_FLOWS) {
    answer = list_flows(r);
  } else if (r.code == NET_BLOCKS) {
    answer = list_all<net_block>(r, firewall_block);
  } else if (r.code == NET_TALKS) {
    answer = list_all<net_talk>(r, talk_at);
  } else if (r.code == NET_INFO) {
    net_info info;
    answer = !links_info(r.arg[0], info) ? failed(OS_E_NOT_FOUND) : os_store(r.token, 0, &info, sizeof info) < 0 ? failed(OS_E_BAD_ADDRESS) : done();
  } else if ((r.code <= NET_SET && r.code) || r.code == NET_CONNECT_TO) {
    Socket* const found = find(r.arg[0], r.client);
    if (!found) {
      answer = failed(OS_E_BAD_HANDLE);
    } else {
      Socket& s = *found;
      switch (r.code) {
        case NET_CLOSE: close_socket(&s); answer = done(); break;
        case NET_BIND: answer = bind(r, s); break;
        case NET_CONNECT: answer = connect(s, input, input_size); break;
        case NET_CONNECT_TO: answer = connect_to(r, s, input, input_size); break;
        case NET_LISTEN: answer = listen(r, s); break;
        case NET_ACCEPT: answer = s.listening || s.failure ? pending : failed(OS_E_BAD_VALUE); break;
        case NET_SEND: w.size = r.in_size; answer = s.kind == NET_UDP ? send_datagram(r, s, input, input_size) : pending; break;
        case NET_SEND_TO: answer = send_datagram(r, s, input, input_size); break;
        case NET_RECEIVE: case NET_RECEIVE_FROM:
          w.size = r.out_size;
          w.flags = r.arg[2];
          answer = s.listening || (r.code == NET_RECEIVE_FROM && !s.udp) ? failed(OS_E_BAD_VALUE) : pending;
          break;
        case NET_FINISH: answer = finish(s); break;
        case NET_ADDRESS: {
          const net_address& a = r.arg[1] ? s.peer : s.own;
          answer = os_store(r.token, 0, &a, sizeof a) < 0 ? failed(OS_E_BAD_ADDRESS) : done();
          break;
        }
        case NET_SET: answer = set(r, s); break;
      }
    }
  }
  if (r.passed > 0 && !keep_port) os_close(r.passed);
  if (answer.status == pending.status) waiting.start(w, ms, sys_now());
  else reply(r.token, answer);
}

void sockets_forget(uint32_t client) {
  flows_forget(client);
  for (Socket* s = sockets; s; ) {
    if (s->client == client && !s->owner) { close_socket(s); s = sockets; }
    else s = s->next;
  }
  for (Watcher& w : network_watchers) if (w.port && w.client == client) { os_close(w.port); w = {}; }
}

// Соединение, которого новое правило не разрешает, обрываем: собеседник узнает об этом сразу, а программа — из отказа NET_E_FORBIDDEN.
// Ждущий гостей больше никого не ждёт. Пришедшее раньше программа дочитает: оно уже здесь.
void sockets_judge() {
  for (Socket* s = sockets; s; s = s->next) {
    s->access = access_within(s->counter.client, s->limit);
    if (s->kind == NET_UDP) {              // сам сокет цел: правило сменят снова — и он опять при деле. А ответов из интернета больше не ждём
      if (s->access < NET_ACCESS_ALL) for (uint32_t& ip : s->written) { ip_addr_t to; ip4_addr_set_u32(&to, ip); if (!firewall_home(to)) ip = 0; }
      waiting.dirty = true;
      continue;
    }
    if (s->kind != NET_TCP || s->failure || !(s->listening || s->connecting || s->connected)) continue;
    uint8_t wanted = NET_ACCESS_HOME;
    if (s->outside) wanted = NET_ACCESS_ALL;
    else if (s->finding) wanted = firewall_wanted(s->counter.host);
    else if (!s->listening && s->tcp) wanted = firewall_wanted(s->tcp->remote_ip, s->came ? 0 : s->tcp->remote_port);
    if (s->access >= wanted) continue;
    if (tcp_pcb* const pcb = s->tcp) {
      const bool listened = s->listening;
      let_go(*s);
      if (listened) tcp_close(pcb); else tcp_abort(pcb);
    }
    free(s->tunnel);
    s->tunnel = nullptr;
    s->finding = 0;
    s->listening = s->connecting = s->connected = false;
    s->failure = NET_E_FORBIDDEN;
    s->detail = wanted;
    waiting.dirty = true;
  }
}

void sockets_advance(bool network_changed, bool online) {
  if (network_changed) {
    const uint32_t arg[4] = {online ? static_cast<uint32_t>(NET_ONLINE) : 0};
    for (const Watcher& w : network_watchers) if (w.port) os_post(w.port, NET_CHANGED, arg);
  }
  const uint32_t none[4] = {};
  if (flows_news()) for (const Watcher& w : network_watchers) if (w.port) os_post(w.port, NET_FLOWING, none);
  if (firewall_news()) for (const Watcher& w : network_watchers) if (w.port) os_post(w.port, NET_BLOCKED, none);
  if (tight) waiting.dirty = true;        // место могло появиться и само: соединение, которое закрыли, дошло до конца
  while (waiting.dirty) {
    tight = count_stored(0).all > store_limit / 4;  // пока меньше, места хватает любому
    waiting.dirty = untold = false;
    waiting.attempt_all(attempt);
    for (Socket* s = sockets; s; s = s->next) if (!s->owner && !s->watch.tell(s->id, ready(*s))) untold = true;
  }
  waiting.expire(sys_now(), attempt);
  if (untold) waiting.dirty = true;
}

uint32_t sockets_wait() {
  const uint32_t least = waiting.left(sys_now()), news = firewall_wait(), soon = news < least ? news : least;
  return waiting.dirty && soon > 20 ? 20 : soon;
}
