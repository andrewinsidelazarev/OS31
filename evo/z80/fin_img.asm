; Последний шаг запуска дискеты (TRD, SCL) — готовый код для службы evorun (os/modules/evorun).
;
; К этому времени ОС уже разложила всё, что нужно виртуальному дисководу (Commander/z80/img_run.asm — подробно, что это
; такое): эмулятор контроллера дисковода в странице #FF, «модуль 2» с описанием дисковода A в #FE, таблицу секторов
; образа в #FC или сам диск в #C0…#E7, а для способа BOOT — загрузчик QC в странице 7. Этот шаг лежит в странице, которая
; стоит в окне #0000, и запускает его приказ START. Делает он то же, что RINIT и RESIDE плагина WC «TR-DOS Mounter», а
; код взят из запуска образов в коммандере, проверенного на плате.
;
; ВЫБОР ПОЛЬЗОВАТЕЛЯ ОС вписывает в четыре байта с FinMode — они всегда на смещении 2, коды те же, что у WC:
;   FinMode  — 0 «RESET with BOOT» (загрузчик QC), 1 «RESET to TR-DOS», 2 «RESET to Basic128»;
;   FinFreq  — частота Z80: 0 — 3,5 МГц, 1 — 7, 2 — 14, 3 — «14+»;
;   FinCache — кэш: 0 — выключен, 1 — включён;
;   FinMem   — замок памяти: 0 — 512 КБ, 1 — 128 КБ, 2 — «авто», 3 — 1024 КБ.

FDD_VIRT        equ #29AF               ; TS-Conf: какие дисководы виртуальные (разряды 0–3 — A–D)
NVRAM_ON        equ #EFF7               ; #80 — открыть NVRAM (часы Evo), 0 — закрыть
NVRAM_REG       equ #DFF7               ; номер ячейки NVRAM
NVRAM_DATA      equ #BFF7               ; сама ячейка
NV_FDDVIRT      equ #B0                 ; ячейка: копия FDD_VIRT для BIOS (у WC — NV29AF)
NV_BOOTDRV      equ #10                 ; ячейка: дисковод загрузки (у WC — NVh10)
DRV_A           equ 1                   ; разряд дисковода A в FDD_VIRT
IMG_TAIL        equ #5B00               ; хвосты WC (RESIDE) — в страницу 5
IMG_TRDOS       equ 1                   ; способ «RESET to TR-DOS»

        INCLUDE "evo_ports.inc"

        ORG 0
FinImg:
        jr FinImgGo
FinMode:        db 0                    ; (эти четыре вписывает ОС)
FinFreq:        db 0
FinCache:       db 0
FinMem:         db 1
        ASSERT FinMode == 2 && FinMem == 5
FinImgGo:
        ; дисковод A — виртуальный: ячейка NVRAM для BIOS и сам порт (WC: MOO1, TMA)
        ld bc,NVRAM_ON
        ld a,#80
        out (c),a
        ld bc,NVRAM_REG
        ld a,NV_FDDVIRT
        out (c),a
        ld b,high NVRAM_DATA
        ld a,DRV_A
        out (c),a
        ld bc,FDD_VIRT
        out (c),a
        ld a,(FinMode)                  ; у BOOT — ещё и дисковод загрузки: A (WC: BOOTINIT)
        or a
        jr nz,.no_boot
        ld bc,NVRAM_REG
        ld a,NV_BOOTDRV
        out (c),a
        ld b,high NVRAM_DATA
        xor a
        out (c),a
.no_boot:
        ; пока держат клавишу — ждать (WC: USPO): иначе Enter, которым запустили, достанется меню QC или Бейсику.
        ; Перед TR-DOS WC не ждёт — и здесь так же. Порт #FE со старшим байтом 0 — вся клавиатура ZX разом
        ld a,(FinMode)
        cp IMG_TRDOS
        jr z,.no_keys
.keys:
        xor a
        in a,(#FE)
        or #E0                          ; разряды 0–4 — клавиши; все отпущены — #FF
        inc a
        jr nz,.keys
.no_keys:
        ; WC: RINIT
        di
        ld a,63                         ; I = 63, IM 1, IY — как у Бейсика
        ld i,a
        im 1
        ld iy,#5C3A
        ld a,(FinMode)                  ; цвет: у BOOT — 0, у TR-DOS и Бейсика 128 — 7
        or a
        jr z,.color
        ld a,7
.color:
        ld e,a
        out (#FE),a                     ; им — бордюр
        add a,a                         ; и атрибуты экрана: цвет × 9 — бумага и чернила одного цвета
        add a,a
        add a,a
        or e
        ld hl,#5800
        ld de,#5801
        ld bc,#02FF
        ld (hl),a
        ldir
        ld bc,NVRAM_ON                  ; NVRAM закрыть
        xor a
        out (c),a
        ld a,(FinCache)                 ; частота | кэш × 4 (WC: SYS). Запись SYSCONFIG сама ставит кэш всех четырёх
        and 1                           ; окон по своему разряду 2 (TS-Conf, zports.v), поэтому CACHECONF после неё
        add a,a                         ; не пишется: он стёр бы выбор «кэш включён»
        add a,a
        ld e,a
        ld a,(FinFreq)
        and 3
        or e
        ld bc,SYSCONFIG
        out (c),a
        ld bc,VCONFIG                   ; экран ZX, страница 5
        xor a
        out (c),a
        ld bc,VPAGE
        ld a,5
        out (c),a
        ld hl,Tails                     ; хвосты — на #5B00: окно #0000 сейчас станет ПЗУ
        ld de,IMG_TAIL
        ld bc,TailsEnd-Tails
        ldir
        exx
        ld hl,#2758                     ; HL' для калькулятора Бейсика
        exx
        ld hl,TailBoot                  ; HL — хвост по способу
        ld a,(FinMode)
        or a
        jr z,.tail
        ld hl,TailTrdos
        dec a
        jr z,.tail
        ld hl,TailBasic
.tail:
        ld a,(FinMem)                   ; замок памяти = выбор × 64 (WC: AND 3, RRCA, RRCA): 0 — 512 КБ, #40 — 128 КБ,
        and 3                           ; #80 — «авто», #C0 — 1024 КБ; остальные разряды 0 — в окне #0000 ПЗУ
        rrca
        rrca
        jp TailRom

; Хвосты исполняются в странице 5. Первые три — как у WC (RESIDE, RESID2, RESID3), байт в байт.
Tails:
        DISP IMG_TAIL
TailTrdos:                              ; «RESET to TR-DOS»: ПЗУ TR-DOS через #3D2F, возврат на 0
        ld bc,PAGE2
        ld a,2
        out (c),a
        ld bc,PAGE3
        xor a
        out (c),a
        ld bc,#7FFD
        ld a,16
        out (c),a
        ld hl,0
        push hl
        jp #3D2F
TailBasic:                              ; «RESET to Basic128»
        ld bc,PAGE2
        ld a,2
        out (c),a
        ld bc,PAGE3
        xor a
        out (c),a
        jp 0
TailBoot:                               ; «RESET with BOOT»: окно #C000 — 7 (#7FFD = 7), загрузчик QC
        ld bc,PAGE2
        ld a,2
        out (c),a
        ld bc,PAGE3
        xor a
        out (c),a
        ld bc,#7FFD
        ld a,7
        out (c),a
        jp #C000
TailRom:                                ; окно #0000 — ПЗУ; A — MEMCONFIG, HL — нужный хвост
        ld bc,MEMCONFIG
        out (c),a
        ld bc,PAGE0
        xor a
        out (c),a
        jp (hl)
        ENT
TailsEnd:
        ASSERT TailsEnd-Tails <= #100
