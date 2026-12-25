; Загрузочное устройство ZX Evolution: какое выбрано в NVRAM и как с него читать.
;
; ОТКУДА ИЗВЕСТНО УСТРОЙСТВО. Его выбирает пользователь в TS-BIOS Setup, пункт «Boot Device».
; Выбор лежит в NVRAM — памяти часов Evo, которую питает батарейка, — в ячейке #B2. С этого
; устройства TS-BIOS грузит boot.$C, с него же и мы берём остальное. Ту же ячейку читает
; Wild Commander (MD20.ASM, метка GBD). Вызвать для этого сам TS-BIOS нельзя: его функция
; «Get Boot Device» описана, но не написана (в ts-bios.asm biosapi — это просто ret).
;
; ЧИСЛА В ЯЧЕЙКЕ — порядок пунктов меню TS-BIOS (ts-bios.asm, таблица SEL_BDV):
;   0 — карта SD (Z-Controller)      4 — IDE SMUC, ведущий диск
;   1 — IDE Nemo, ведущий диск       5 — IDE SMUC, ведомый диск
;   2 — IDE Nemo, ведомый диск       6 — вторая карта SD
;   3 — RS-232: диска там нет, и boot.$C TS-BIOS оттуда не грузит.
;
; КТО ВКЛЮЧАЕТ: загрузчик ОС (boot.asm) — ему нужно одно устройство, загрузочное; агент ОС (os_disk.asm) —
; ему нужны все.
;
; КАК ПОЛЬЗОВАТЬСЯ:
;   BootDevSelect — прочитать ячейку и выбрать драйвер. Выход: CF=1 — устройство не годится;
;                   HL — его название для сообщений (строка с нулём на конце) в любом случае;
;   DevSelect     — то же, но номер — в A;
;   DevInit       — включить устройство. Выход: A = 0 — готово, иначе код ошибки;
;   DevRead       — сектор: DE:HL — номер (LBA), BC — куда. Выход: A = 0 — прочитан;
;   DevReadTry    — то же, но с повторами (DEV_TRIES попыток, между ними DevInit).
;                   Выход: CF=1 — не прочитан.
; DevInit и DevRead портят все основные регистры.

NV_CTRL         equ #EFF7               ; разряд 7: 1 — порты часов открыты
NV_ADDR         equ #DFF7               ; номер ячейки
NV_DATA         equ #BFF7               ; её содержимое
NV_OPEN         equ #80
NV_BOOT_DEVICE  equ #B2                 ; ячейка «Boot Device»
BOOT_DEVICES    equ 7                   ; чисел в ней — 0…6

DEV_NONE        equ 0                   ; вид устройства: диска нет (RS-232)
DEV_SD          equ 1                   ; карта SD: число рядом — номер карты (0 или 1)
DEV_NEMO        equ 2                   ; IDE Nemo: число — байт выбора диска (#E0 / #F0)
DEV_SMUC        equ 3                   ; IDE SMUC: то же
DEV_TRIES       equ 3

BootDevSelect:
        ld a,NV_BOOT_DEVICE
        call NvRead
DevSelect:
        cp BOOT_DEVICES
        jr c,.known
        ld hl,NameUnknown               ; такого пункта в меню TS-BIOS нет
        scf
        ret
.known:
        ld l,a                          ; строка таблицы — 4 байта
        ld h,0
        add hl,hl
        add hl,hl
        ld de,DevTable
        add hl,de
        ld a,(hl)                       ; вид
        ld (DevKind),a
        inc hl
        ld c,(hl)                       ; номер карты или байт выбора диска
        ld b,a
        ld a,c
        ld (DevUnit),a
        inc hl
        ld a,(hl)                       ; название
        inc hl
        ld h,(hl)
        ld l,a
        ld a,b
        cp DEV_NONE
        scf
        ret z
        cp DEV_SD
        jr z,.sd
        push hl                         ; IDE: порты своего контроллера — в драйвер
        ld hl,IdePortsNemo
        cp DEV_NEMO
        jr z,.ports
        ld hl,IdePortsSmuc
.ports:
        call IdeSetPorts
        ld hl,IdeInit
        ld (DevInit.driver+1),hl
        ld hl,IdeRead
        ld (DevRead+1),hl
        pop hl
        or a
        ret
.sd:
        push hl
        ld hl,SD_INIT
        ld (DevInit.driver+1),hl
        ld hl,SD_READ
        ld (DevRead+1),hl
        pop hl
        or a
        ret

; Ячейка NVRAM: A — номер. Выход: A — содержимое. Портит BC, E.
NvRead:
        ld e,a
        ld bc,NV_CTRL                   ; открыть порты часов
        ld a,NV_OPEN
        out (c),a
        ld b,high NV_ADDR
        out (c),e
        ld b,high NV_DATA
        in a,(c)
        ld e,a
        ld b,high NV_CTRL               ; закрыть: иначе порты часов мешают программе
        xor a
        out (c),a
        ld a,e
        ret

; Записать ячейку: A — номер, D — что. Порядок тот же, что у чтения. Портит A, BC, E.
        IFUSED NvWrite
NvWrite:
        ld e,a
        ld bc,NV_CTRL
        ld a,NV_OPEN
        out (c),a
        ld b,high NV_ADDR
        out (c),e
        ld b,high NV_DATA
        out (c),d
        ld b,high NV_CTRL
        xor a
        out (c),a
        ret
        ENDIF

DevInit:
        ld a,(DevUnit)                  ; драйверу SD — номер карты, драйверу IDE — байт диска
.driver:
        jp 0                            ; адрес вписал BootDevSelect

DevRead:
        jp 0                            ; и здесь

        IFUSED DevReadTry
DevReadTry:
        ld (TryLba),hl
        ld (TryLba+2),de
        ld (TryDest),bc
        ld a,DEV_TRIES
        ld (TryLeft),a
.again:
        ld hl,CrcScratch                ; драйвер SD кладёт сюда CRC сектора от карты: нам она
        ld (SD_CRC_PTR),hl              ; не нужна, поэтому — каждый раз в одно место
        ld hl,(TryLba)
        ld de,(TryLba+2)
        ld bc,(TryDest)
        call DevRead
        or a
        ret z                           ; CF = 0
        ld hl,TryLeft
        dec (hl)
        scf
        ret z
        call DevInit
        jr .again
        ENDIF

; По строке на число из ячейки: вид, номер карты или байт диска, название
DevTable:
        db DEV_SD,0     : dw NameSd1
        db DEV_NEMO,#E0 : dw NameNemoM
        db DEV_NEMO,#F0 : dw NameNemoS
        db DEV_NONE,0   : dw NameRs232
        db DEV_SMUC,#E0 : dw NameSmucM
        db DEV_SMUC,#F0 : dw NameSmucS
        db DEV_SD,1     : dw NameSd2

NameSd1:        db "SD card",0
NameNemoM:      db "IDE Nemo Master",0
NameNemoS:      db "IDE Nemo Slave",0
NameRs232:      db "RS-232",0
NameSmucM:      db "IDE Smuc Master",0
NameSmucS:      db "IDE Smuc Slave",0
NameSd2:        db "SD card 2",0
NameUnknown:    db "unknown",0

DevKind:        db 0
DevUnit:        db 0
TryLba:         ds 4
TryDest:        dw 0
TryLeft:        db 0
