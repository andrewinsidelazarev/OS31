/*
 * Атомарные операции для программ и служб.
 *
 * Операция атомарна, если второе ядро процессора и другие потоки видят её целиком: до или после, но не
 * посередине. Обычно компилятор сам ставит для этого команды amoadd, amoswap или пару lr/sc с пометкой rl.
 * На ESP32-S31 (кристалл v0.0) в программах, то есть при включённых таблицах страниц, такие команды теряют
 * данные: прерывание посреди команды — и изменение, сделанное вторым ядром процессора, пропадает. На плате
 * при частых прерываниях с миллиона сложений терялось до 830. Пара lr/sc без пометок цела — но только если она
 * и команды сразу за ней лежат в одной странице памяти, см. os_swap_word.
 *
 * Поэтому программы собираются для процессора «без атомарных команд» (-march=rv32imfcb_zicsr_zifencei_zcb).
 * Тогда на месте каждой такой операции компилятор вызывает функцию __atomic_…, а все они — здесь. Писать
 * в программе ничего особенного не надо: std::atomic, _Atomic и __atomic_… работают как всегда.
 */
#include "os.h"

/* Записать next, если в слове всё ещё лежит old. Вернуть 1, если записано. Единственное место с lr/sc во всём SDK.
 *   lr.w — прочитать слово и поставить на него пометку;
 *   sc.w — записать, если пометка цела; если слово успели тронуть, записи нет и в t1 не ноль.
 * fence не даёт процессору перенести соседние чтения и записи через эту границу.
 *
 * Почему отдельной функцией и с .balign 64. Память команд, как и память данных, поделена на страницы по 4 КБ, и перевод
 * адреса каждой страницы процессор берёт из таблицы. Если между lr.w и концом страницы меньше 24 байтов, то следующие
 * команды лежат уже в другой странице — и процессор изредка отвечает «записано», хотя второе ядро успело поменять слово
 * раньше. Его изменение пропадает: на плате — от одного до четырёх с миллиона-двух сложений. Компилятор о такой границе не
 * знает и ставит функции где придётся. Здесь вся функция — 36 байтов, а начало её кратно 64, поэтому границы внутри не бывает. */
int os_swap_word(volatile unsigned* word, unsigned old, unsigned next);
__asm__(
    ".section .text.os_swap_word, \"ax\", @progbits\n"
    ".balign 64\n"
    ".global os_swap_word\n"
    ".type os_swap_word, @function\n"
    "os_swap_word:\n"                   /* a0 = word, a1 = old, a2 = next */
    ".option push\n"
    ".option arch, +zalrsc\n"
    "   fence rw, rw\n"
    "1: lr.w  t0, (a0)\n"
    "   bne   t0, a1, 2f\n"
    "   sc.w  t1, a2, (a0)\n"
    "   bnez  t1, 1b\n"
    "2: fence rw, rw\n"
    "   sub   a0, t0, a1\n"
    "   seqz  a0, a0\n"
    "   ret\n"
    ".option pop\n"
    ".size os_swap_word, .-os_swap_word\n"
    ".text\n");

enum change { Set, Add, Sub, And, Or, Xor, Nand };
static inline __attribute__((always_inline)) unsigned long long changed(enum change what, unsigned long long old, unsigned long long value) {
  switch (what) {
    case Set: return value;
    case Add: return old + value;
    case Sub: return old - value;
    case And: return old & value;
    case Or: return old | value;
    case Xor: return old ^ value;
    default: return ~(old & value);
  }
}

/* Байт и полуслово меняются вместе со словом, в котором лежат: sc умеет только слова. */
static inline __attribute__((always_inline)) unsigned update(volatile void* at, unsigned bytes, enum change what, unsigned value) {
  const uintptr_t address = (uintptr_t)at;
  volatile unsigned* const word = (volatile unsigned*)(address & ~(uintptr_t)3);
  const unsigned shift = (address & 3) * 8, mask = bytes == 4 ? ~0u : (1u << bytes * 8) - 1;
  for (;;) {
    const unsigned whole = *word, old = whole >> shift & mask, next = (unsigned)changed(what, old, value) & mask;
    if (os_swap_word(word, whole, (whole & ~(mask << shift)) | next << shift)) return old;
  }
}
static inline __attribute__((always_inline)) _Bool compare(volatile void* at, unsigned bytes, unsigned expected, unsigned next, unsigned* seen) {
  const uintptr_t address = (uintptr_t)at;
  volatile unsigned* const word = (volatile unsigned*)(address & ~(uintptr_t)3);
  const unsigned shift = (address & 3) * 8, mask = bytes == 4 ? ~0u : (1u << bytes * 8) - 1;
  for (;;) {
    const unsigned whole = *word;
    *seen = whole >> shift & mask;
    if (*seen != expected) { __atomic_thread_fence(__ATOMIC_SEQ_CST); return 0; }
    if (os_swap_word(word, whole, (whole & ~(mask << shift)) | next << shift)) return 1;
  }
}

/* Имена функций задаёт компилятор: __atomic_<действие>_<сколько байтов>. Порядок (последний параметр) не
 * нужен: функции всегда соблюдают самый строгий. */
#define NAMED(name) __asm__(name)
#define ONE(bytes, type, action, what)                                                                    \
  type atomic_##action##bytes(volatile void* at, type value, int order) NAMED("__atomic_" #action "_" #bytes); \
  type atomic_##action##bytes(volatile void* at, type value, int order) { (void)order; return (type)update(at, bytes, what, value); }
#define ALL(bytes, type)                                                                                  \
  ONE(bytes, type, exchange, Set) ONE(bytes, type, fetch_add, Add) ONE(bytes, type, fetch_sub, Sub)       \
  ONE(bytes, type, fetch_and, And) ONE(bytes, type, fetch_or, Or) ONE(bytes, type, fetch_xor, Xor)        \
  ONE(bytes, type, fetch_nand, Nand)                                                                      \
  type atomic_load##bytes(const volatile void* at, int order) NAMED("__atomic_load_" #bytes);             \
  type atomic_load##bytes(const volatile void* at, int order) {                                           \
    (void)order;                                                                                          \
    __atomic_thread_fence(__ATOMIC_SEQ_CST);                                                              \
    const type value = *(const volatile type*)at;                                                         \
    __atomic_thread_fence(__ATOMIC_SEQ_CST);                                                              \
    return value;                                                                                         \
  }                                                                                                       \
  void atomic_store##bytes(volatile void* at, type value, int order) NAMED("__atomic_store_" #bytes);     \
  void atomic_store##bytes(volatile void* at, type value, int order) {                                    \
    (void)order;                                                                                          \
    __atomic_thread_fence(__ATOMIC_SEQ_CST);                                                              \
    *(volatile type*)at = value;                                                                          \
    __atomic_thread_fence(__ATOMIC_SEQ_CST);                                                              \
  }                                                                                                       \
  _Bool atomic_compare##bytes(volatile void* at, void* expected, type next, int good, int bad) NAMED("__atomic_compare_exchange_" #bytes); \
  _Bool atomic_compare##bytes(volatile void* at, void* expected, type next, int good, int bad) {          \
    (void)good; (void)bad;                                                                                \
    unsigned seen;                                                                                        \
    const _Bool same = compare(at, bytes, *(type*)expected, next, &seen);                                 \
    if (!same) *(type*)expected = (type)seen;                                                             \
    return same;                                                                                          \
  }
ALL(1, unsigned char)
ALL(2, unsigned short)
ALL(4, unsigned)

/* Восемь байтов одной командой не поменять, поэтому их защищает замок. Он свой у каждой программы. */
typedef unsigned long long wide;
static os_mutex wide_lock;
#define WIDE(action, what)                                                                                \
  wide atomic_##action##8(volatile void* at, wide value, int order) NAMED("__atomic_" #action "_8");      \
  wide atomic_##action##8(volatile void* at, wide value, int order) {                                     \
    (void)order;                                                                                          \
    os_lock(&wide_lock);                                                                                  \
    const wide old = *(volatile wide*)at;                                                                 \
    *(volatile wide*)at = changed(what, old, value);                                                      \
    os_unlock(&wide_lock);                                                                                \
    return old;                                                                                           \
  }
WIDE(exchange, Set) WIDE(fetch_add, Add) WIDE(fetch_sub, Sub) WIDE(fetch_and, And) WIDE(fetch_or, Or) WIDE(fetch_xor, Xor) WIDE(fetch_nand, Nand)

wide atomic_load8(const volatile void* at, int order) NAMED("__atomic_load_8");
wide atomic_load8(const volatile void* at, int order) {
  (void)order;
  os_lock(&wide_lock);
  const wide value = *(const volatile wide*)at;
  os_unlock(&wide_lock);
  return value;
}
void atomic_store8(volatile void* at, wide value, int order) NAMED("__atomic_store_8");
void atomic_store8(volatile void* at, wide value, int order) { atomic_exchange8(at, value, order); }

_Bool atomic_compare8(volatile void* at, void* expected, wide next, int good, int bad) NAMED("__atomic_compare_exchange_8");
_Bool atomic_compare8(volatile void* at, void* expected, wide next, int good, int bad) {
  (void)good; (void)bad;
  os_lock(&wide_lock);
  const wide seen = *(volatile wide*)at;
  const _Bool same = seen == *(wide*)expected;
  if (same) *(volatile wide*)at = next;
  os_unlock(&wide_lock);
  if (!same) *(wide*)expected = seen;
  return same;
}

_Bool atomic_is_lock_free(size_t bytes, const volatile void* at) NAMED("__atomic_is_lock_free");
_Bool atomic_is_lock_free(size_t bytes, const volatile void* at) { (void)at; return bytes == 1 || bytes == 2 || bytes == 4; }
