/*
 * Граница между ядром ОС и драйверами.
 *
 * Драйвер — отдельный файл модуля, но работает он с правами ядра: ему нужны прерывания, DMA и регистры
 * микросхемы. Поэтому ошибка драйвера может уронить ОС, и класть в драйвер надо только работу с
 * железом. Всё остальное — в службу.
 *
 * Драйвер собран как разделяемая библиотека (ELF, -shared -fPIC). При загрузке ядро связывает его с
 * функциями из списка kernel/main/exports.txt: это функции ниже и нужная часть ESP-IDF.
 *
 * Начало драйвера — функция int driver_start(void). Она готовит железо и объявляет интерфейсы через
 * os_driver_provide(). 0 — драйвер работает, меньше нуля — не запустился.
 */
#pragma once
#include "os_abi.h"

#ifdef __cplusplus
extern "C" {
#endif

struct os_driver_call;       /* идущий вызов; устройство знает только ядро */
struct os_driver_port;       /* порт клиента, куда драйвер шлёт события */

/* Ядро вызывает эту функцию прямо в потоке клиента, без переключения задач. Клиентов может быть
 * несколько сразу, поэтому общее состояние драйвер защищает сам. Результат уходит клиенту.
 * При request->code == OS_CODE_DISCONNECT клиент ушёл, call == NULL. */
typedef int (*os_driver_handler)(void* context, const struct os_request* request, struct os_driver_call* call);

int os_driver_provide(const char* interface_name, os_driver_handler handler, void* context);
/* Взять данные клиента и записать ему ответ. Результат — сколько байтов или ошибка. */
int os_driver_fetch(struct os_driver_call* call, uint32_t offset, void* to, uint32_t size);
int os_driver_store(struct os_driver_call* call, uint32_t offset, const void* from, uint32_t size);
void os_driver_result(struct os_driver_call* call, uint32_t r0, uint32_t r1, uint32_t r2, uint32_t r3);
/* Порт, который клиент отдал в этом вызове; NULL — не отдавал. Ненужный порт вернуть через release. */
struct os_driver_port* os_driver_passed(struct os_driver_call* call);
int os_driver_post(struct os_driver_port* port, uint32_t code, const uint32_t arg[4]);
void os_driver_release(struct os_driver_port* port);
void os_driver_log(int level, const char* text);

/* ---- Ожидание внутри вызова ----
 * Клиент ждёт, пока железо что-нибудь сделает: драйвер усыпляет его поток на своей очереди, а прерывание
 * или задача драйвера будит. Просто уснуть на семафоре FreeRTOS нельзя: ядро не смогло бы ни снять такую
 * программу, ни прервать вызов, когда выйдет его срок.
 *
 * Событие между проверкой и сном не потеряется, если делать так:
 *   for (;;) {
 *     const uint32_t mark = os_driver_queue_mark(queue);   — запомнить, сколько раз будили
 *     if (готово) break;
 *     const int status = os_driver_queue_wait(queue, mark, call);
 *     if (status < 0) return status;                       — OS_E_TIMEOUT или OS_E_STOPPED
 *   }
 * Разбудили после mark — wait вернётся сразу. */
struct os_driver_queue;
struct os_driver_queue* os_driver_queue_new(void);           /* NULL — нет памяти */
uint32_t os_driver_queue_mark(struct os_driver_queue* queue);
int os_driver_queue_wait(struct os_driver_queue* queue, uint32_t mark, struct os_driver_call* call);
void os_driver_queue_wake(struct os_driver_queue* queue);    /* можно и из прерывания */

/* Число из описания платы (папка boards): номер вывода GPIO, номер контроллера; -1 — на этой плате такой линии нет.
 * Своих номеров у драйвера нет: линии могут быть на любых выводах, и меняется тогда описание, а не драйвер. */
int os_driver_board(const char* name);

/* Журнал ОС: взять текст с места from, не больше room байтов. Возвращает, сколько взято. */
struct os_journal_place { uint32_t next, run, end; };        /* откуда читать дальше, номер журнала, где он сейчас кончается */
uint32_t os_driver_journal(uint32_t from, char* to, uint32_t room, struct os_journal_place* place);

/* Новая копия ОС прошла пробный запуск: снять сторожа, который ядро завело на это время (slots.h). */
void os_driver_trial_end(void);

#ifdef __cplusplus
}
#endif
