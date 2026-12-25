; Последний шаг запуска файла hobeta ($C) — готовый код для службы evorun (os/modules/evorun).
;
; К этому времени ОС уже положила код программы на места: #6000–#7FFF — в страницу 5, #8000–#BFFF — в тень SHADOW2
; (в странице 2 живёт агент), #C000–#FFFF — в страницу 0. Этот шаг лежит в странице, которая стоит в окне #0000, и
; запускает его приказ START. Делает он то же, что конец HOBAT у Wild Commander (pentevo, RUNNERS.ASM), а код взят из
; запуска hobeta в коммандере (Commander/z80/hob_run.asm), проверенного на плате.
;
; Адрес запуска ОС вписывает в FinStart — он всегда на смещении 2.

HOB_TAIL        equ #5B00               ; хвост — в страницу 5 (у WC там HOBAT)
HOB_STACK       equ #6000               ; стек при запуске (у WC тот же)
SHADOW2         equ #F6                 ; тень страницы 2

        INCLUDE "evo_ports.inc"

        ORG 0
FinHob:
        jr FinHobGo
FinStart:       dw 0                    ; адрес запуска
        ASSERT FinStart == 2
FinHobGo:
        ld sp,HOB_STACK                 ; стек — #6000, как у WC
        ld hl,(FinStart)
        push hl                         ; адрес запуска: его снимет RET в конце хвоста
        ld bc,PAGE2                     ; тень (окно #8000) → страница 2 (окно #C000)
        ld a,SHADOW2
        out (c),a
        ld b,high PAGE3
        ld a,2
        out (c),a
        ld hl,#8000
        ld de,#C000
        ld bc,#4000
        ldir
        ld bc,PAGE3                     ; окна: #C000 — страница 0, #8000 — 2 (WC: PW4 = 0, PW2 = 2)
        xor a
        out (c),a
        ld b,high PAGE2
        ld a,2
        out (c),a
        ld bc,PORT_EFF7                 ; частота и кэш — как TURBOof у WC: #EFF7 = 0, 3,5 МГц, кэш выключен
        xor a
        out (c),a
        ld bc,SYSCONFIG
        out (c),a
        ld bc,CACHECONF
        out (c),a
        ld bc,VPAGE                     ; экран — страница 5
        ld a,5
        out (c),a
        ld hl,TailCode                  ; хвост — на #5B00: окно #0000 сейчас станет ПЗУ
        ld de,HOB_TAIL
        ld bc,TailCodeEnd-TailCode
        ldir
        jp HOB_TAIL

; Хвост (WC: конец HOBAT) — исполняется по адресу #5B00, в странице 5.
TailCode:
        DISP HOB_TAIL
        di
        ld a,63                         ; I = 63, IM 1 — как у Бейсика
        ld i,a
        im 1
        ld iy,#5C3A                     ; IY — на системные переменные Бейсика
        ld hl,#5800                     ; атрибуты экрана — нули: экран чёрный, и что лежит в картинке, не видно
        ld de,#5801
        ld bc,#02FF
        ld (hl),l
        ldir
        ld bc,VCONFIG                   ; экран ZX (у WC: Vmod = 0)
        xor a
        out (c),a
        ld bc,MEMCONFIG                 ; в окне #0000 — ПЗУ, какое — выбирает #7FFD (PE0 = 1)
        inc a
        out (c),a
        ld bc,PAGE0                     ; PW0 = 0
        xor a
        out (c),a
        ld bc,#7FFD                     ; 16: ПЗУ Бейсика 48, в окне #C000 — страница 0, экран — 5
        ld a,16
        out (c),a
        ret                             ; на адрес запуска: он на стеке
        ENT
TailCodeEnd:
        ASSERT TailCodeEnd-TailCode <= #100
