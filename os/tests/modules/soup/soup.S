/*
 * «Суп» из случайных команд. Программа check перед каждым запуском заливает случайными числами два места — за метками SOUPREGS и
 * SOUPCODE — и смотрит, как программа кончилась. Кончиться она может как угодно, лишь бы ядро и остальные этого не заметили.
 */
    .option norvc
    .option norelax
    .section .text.soup, "ax"
    .global soup
soup:
    la    x31, registers
    .irp n, 1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30
    lw    x\n, \n*4(x31)          /* и указатель стека тоже: ядро не должно на него полагаться */
    .endr
    lw    x31, 0(x31)
    j     code
    .balign 8
    .ascii "SOUPREGS"
registers:
    .space 32 * 4
    .balign 8
    .ascii "SOUPCODE"
code:
    .space 256
    j     code
