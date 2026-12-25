/*
 * Вход в программу и выход из неё — единственное место ядра на ассемблере.
 *
 * Процессор работает в двух режимах:
 *   Machine (M) — ядро и драйверы: доступна вся память и все регистры;
 *   User    (U) — службы и программы: доступны только страницы из таблицы своего процесса.
 *
 * Каждый поток программы — это задача FreeRTOS. Она вызывает enter_user(ctx), и процессор уходит в код
 * программы. Обратно в задачу управление возвращается, когда программа вызвала ядро (ecall) или
 * ошиблась: enter_user() просто заканчивается, как обычная функция, а причина лежит в ctx->cause.
 *
 * Прерывания обслуживает ESP-IDF, и её код мы не меняем. Но её обработчик складывает регистры на
 * текущий стек. Если прерывание пришло посреди программы, sp указывает на стек программы, а это адрес
 * чужой, виртуальный. Поэтому входы прерываний у ядра свои:
 *   - прерван код ядра      → сразу в обработчик ESP-IDF, как обычно;
 *   - прервана программа    → сохранить её регистры в ctx, перейти на стек ядра и показать ESP-IDF
 *                             картину «прервана задача ядра на строке user_resume». ESP-IDF обслужит
 *                             прерывание, при надобности переключит задачи, а потом «вернётся» в
 *                             user_resume — и уже та вернёт программу.
 *
 * Где был процессор, говорит регистр mscratch: 0 — в ядре, иначе — в программе, и там адрес ctx.
 */
#include "sdkconfig.h"

#if CONFIG_ESP_SYSTEM_HW_STACK_GUARD
#error "Аппаратная охрана стека следит за sp в любом режиме и примет стек программы за ошибку"
#endif

/* Поля struct UserContext (trap.hpp). Совпадение проверяет static_assert в trap.cpp. */
    .equ CTX_PC,      0        /* x[0] всегда ноль, поэтому его место занимает адрес команды */
    .equ CTX_CAUSE,   128
    .equ CTX_VALUE,   132
    .equ CTX_SATP,    136
    .equ CTX_STACK,   140
    .equ CTX_ILLEGAL, 144
    .equ CTX_STOP,    148

    .equ CSR_EXT_ILL,    0x7F0 /* почему команда неверна: FPU выключен и т. п. */
    .equ CSR_HWLP_STATE, 0x7F1 /* аппаратные циклы: 0 — выключены, 1 — включены и не тронуты */

    .equ MIE,            8          /* mstatus: прерывания разрешены */
    .equ RETURN_TO_USER, 0x08000000 /* mcause: прежний режим User, прерывания были разрешены, уровень 0 */
    .equ RETURN_TO_KERNEL, 0x38000000 /* то же, но прежний режим Machine */
    .equ CAUSE_KEEP,     0x80000FFF /* mcause: признак прерывания и номер причины */

    .equ FRAME, 64

    .option push
    .option norvc
    .section .iram1.kernel_entry, "ax"

/* uint32_t enter_user(UserContext* ctx) */
    .global enter_user
    .type enter_user, @function
enter_user:
    addi  sp, sp, -FRAME
    sw    ra, 0(sp)
    sw    s0, 4(sp)
    sw    s1, 8(sp)
    sw    s2, 12(sp)
    sw    s3, 16(sp)
    sw    s4, 20(sp)
    sw    s5, 24(sp)
    sw    s6, 28(sp)
    sw    s7, 32(sp)
    sw    s8, 36(sp)
    sw    s9, 40(sp)
    sw    s10, 44(sp)
    sw    s11, 48(sp)
    sw    gp, 52(sp)
    sw    tp, 56(sp)

to_user:                                /* a0 = ctx, sp — стек ядра с кадром выше */
    csrci mstatus, MIE                  /* от этой строки до mret прерываний нет */
    sw    sp, CTX_STACK(a0)
    lw    t0, CTX_STOP(a0)              /* процесс снимают или потоком должно заняться ядро */
    bnez  t0, stopped
    /* Аппаратный цикл хранит адрес конца. Включённый программой, он сработал бы и в коде ядра. */
    csrwi CSR_HWLP_STATE, 0
    lw    t0, CTX_SATP(a0)
    csrw  satp, t0
    /* Программа могла быть прервана между lr и sc. Чужой lr этого же ядра процессора не должен достаться
       её sc, поэтому пометка снимается: любой sc её снимает. Пишется то же, что там и было. */
    addi  t1, a0, CTX_SATP
    sc.w  t1, t0, (t1)
    lw    t0, CTX_PC(a0)
    csrw  mepc, t0
    li    t0, RETURN_TO_USER
    csrw  mcause, t0
    csrw  mscratch, a0
    lw    x1, 1*4(a0)
    lw    x2, 2*4(a0)
    lw    x3, 3*4(a0)
    lw    x4, 4*4(a0)
    lw    x5, 5*4(a0)
    lw    x6, 6*4(a0)
    lw    x7, 7*4(a0)
    lw    x8, 8*4(a0)
    lw    x9, 9*4(a0)
    lw    x11, 11*4(a0)
    lw    x12, 12*4(a0)
    lw    x13, 13*4(a0)
    lw    x14, 14*4(a0)
    lw    x15, 15*4(a0)
    lw    x16, 16*4(a0)
    lw    x17, 17*4(a0)
    lw    x18, 18*4(a0)
    lw    x19, 19*4(a0)
    lw    x20, 20*4(a0)
    lw    x21, 21*4(a0)
    lw    x22, 22*4(a0)
    lw    x23, 23*4(a0)
    lw    x24, 24*4(a0)
    lw    x25, 25*4(a0)
    lw    x26, 26*4(a0)
    lw    x27, 27*4(a0)
    lw    x28, 28*4(a0)
    lw    x29, 29*4(a0)
    lw    x30, 30*4(a0)
    lw    x31, 31*4(a0)
    lw    x10, 10*4(a0)
    mret

stopped:
    li    t0, -1
    sw    t0, CTX_CAUSE(a0)
to_kernel:                              /* a0 = ctx, sp — стек ядра с кадром; прерывания запрещены */
    /* Выйти надо командой mret, а не ret: до неё процессор считает исключение незаконченным, и
       следующее — даже обычное «FPU ещё выключен» — останавливает чип (CPU_LOCKUP). */
    li    t0, RETURN_TO_KERNEL
    csrw  mcause, t0
    lw    ra, 0(sp)
    csrw  mepc, ra
    lw    s0, 4(sp)
    lw    s1, 8(sp)
    lw    s2, 12(sp)
    lw    s3, 16(sp)
    lw    s4, 20(sp)
    lw    s5, 24(sp)
    lw    s6, 28(sp)
    lw    s7, 32(sp)
    lw    s8, 36(sp)
    lw    s9, 40(sp)
    lw    s10, 44(sp)
    lw    s11, 48(sp)
    lw    gp, 52(sp)
    lw    tp, 56(sp)
    addi  sp, sp, FRAME
    lw    a0, CTX_CAUSE(a0)
    mret                                /* к тому, кто вызвал enter_user, и прерывания снова разрешены */
    .size enter_user, .-enter_user

/* Программа прервана: сохранить все её регистры в ctx. На входе sp = ctx, mscratch = sp программы.
   На выходе a0 = ctx, sp, gp и tp — ядра, mscratch = 0. */
    .macro save_user
    sw    x1, 1*4(sp)
    sw    x3, 3*4(sp)
    sw    x4, 4*4(sp)
    sw    x5, 5*4(sp)
    sw    x6, 6*4(sp)
    sw    x7, 7*4(sp)
    sw    x8, 8*4(sp)
    sw    x9, 9*4(sp)
    sw    x10, 10*4(sp)
    sw    x11, 11*4(sp)
    sw    x12, 12*4(sp)
    sw    x13, 13*4(sp)
    sw    x14, 14*4(sp)
    sw    x15, 15*4(sp)
    sw    x16, 16*4(sp)
    sw    x17, 17*4(sp)
    sw    x18, 18*4(sp)
    sw    x19, 19*4(sp)
    sw    x20, 20*4(sp)
    sw    x21, 21*4(sp)
    sw    x22, 22*4(sp)
    sw    x23, 23*4(sp)
    sw    x24, 24*4(sp)
    sw    x25, 25*4(sp)
    sw    x26, 26*4(sp)
    sw    x27, 27*4(sp)
    sw    x28, 28*4(sp)
    sw    x29, 29*4(sp)
    sw    x30, 30*4(sp)
    sw    x31, 31*4(sp)
    csrrw t0, mscratch, zero
    sw    t0, 2*4(sp)
    csrr  t0, mepc
    sw    t0, CTX_PC(sp)
    csrwi CSR_HWLP_STATE, 1
    mv    a0, sp
    lw    sp, CTX_STACK(a0)
    lw    gp, 52(sp)
    lw    tp, 56(sp)
    .endm

/* Исключения: ecall, запретный адрес, неверная команда. Сюда указывает mtvec. */
    .global kernel_exception_entry
    .balign 64
kernel_exception_entry:
    csrrw sp, mscratch, sp
    bnez  sp, 1f
    csrrw sp, mscratch, sp              /* исключение в самом ядре: его разбирает ESP-IDF */
    j     _panic_handler
1:  save_user
    csrr  t0, mcause
    li    t1, CAUSE_KEEP
    and   t0, t0, t1
    sw    t0, CTX_CAUSE(a0)
    csrr  t0, mtval
    sw    t0, CTX_VALUE(a0)
    csrrw t0, CSR_EXT_ILL, zero
    sw    t0, CTX_ILLEGAL(a0)
    j     to_kernel

/* Прерывания: по одному входу на каждый обработчик ESP-IDF. */
    .macro interrupt_entry name, handler
    .global \name
    .balign 4
\name:
    csrrw sp, mscratch, sp
    bnez  sp, 1f
    csrrw sp, mscratch, sp              /* прервано ядро: дальше всё как обычно */
    j     \handler
1:  save_user
    mv    s0, a0                        /* s0 ESP-IDF вернёт нетронутым: по нему найдём ctx */
    la    t0, user_resume
    csrw  mepc, t0
    csrr  t0, mcause
    li    t1, CAUSE_KEEP
    and   t0, t0, t1
    li    t1, RETURN_TO_KERNEL
    or    t0, t0, t1
    csrw  mcause, t0
    j     \handler
    .endm

    interrupt_entry kernel_interrupt_entry, _interrupt_handler
    interrupt_entry kernel_fatal_entry, _panic_handler
    interrupt_entry kernel_ipc_entry, esp_ipc_isr_handler

    .balign 4
user_resume:
    mv    a0, s0
    j     to_user

/* Таблица прерываний CLIC: номера и обработчики — как в vectors_clic.S у ESP-IDF 6.1.1. */
    .global kernel_interrupt_table
    .balign 64
kernel_interrupt_table:
    .rept 16
    .word kernel_fatal_entry            /* 0–15: системные, ESP-IDF их не использует */
    .endr
    .rept 24
    .word kernel_interrupt_entry        /* 16–39: обычные */
    .endr
    .word kernel_fatal_entry            /* 40: сторож прерываний */
    .word kernel_fatal_entry            /* 41: ошибка кэша */
    .word kernel_interrupt_entry        /* 42: защита памяти */
    .word kernel_interrupt_entry        /* 43: отладчик */
    .word kernel_ipc_entry              /* 44: срочный вызов с другого ядра */
    .word kernel_interrupt_entry        /* 45–47: обычные */
    .word kernel_interrupt_entry
    .word kernel_interrupt_entry
    .option pop
