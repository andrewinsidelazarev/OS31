; Загрузчик ОС VDAC4: boot.$C в корне загрузочного устройства ZX Evolution.
;
; ЧТО ДЕЛАЕТ. TS-BIOS при включении и сбросе грузит boot.$C с устройства, выбранного в NVRAM (пункт
; «Boot Device» в TS-BIOS Setup), и передаёт ему управление. Загрузчик читает тот же выбор, находит
; на том же устройстве файл /ZIFI/OS.SPG и запускает его. OS.SPG — программа Z80 операционной
; системы: она держит связь с ESP и отдаёт ей карту, клавиатуру и мышь. Нет OS.SPG — загрузчик сам
; загружает Wild Commander из /WC/BOOT.$C (решение пользователя 22.12.2026). Нет и его — сообщение на
; экране и остановка.
;
; ПРОБЕЛ. Держат при загрузке пробел — загрузчик спрашивает, что запустить: OS или Wild Commander (решение
; пользователя 24.12.2026). Клавишу он смотрит всё время, пока ищет OS.SPG, — между секторами. У TS-BIOS свои
; клавиши: Symbol Shift — Setup, Caps Shift — запасной способ загрузки; пробел ей не нужен.
;
; ИЗ ЧЕГО СОСТОИТ:
;   bootdev.asm            — какое устройство выбрано в NVRAM, чтение секторов с него;
;   drv_ide.asm            — диск IDE: контроллеры Nemo и SMUC;
;   shared/z80/drv_sd.asm  — карта SD (первая и вторая);
;   fat32_find.asm         — найти файл и список его секторов;
;   shared/z80/spg_load.asm — загрузить SPG и запустить, как Wild Commander;
;   wc_run.asm, shared/z80/hob_load.asm — загрузить и запустить WC;
;   sysvars.asm            — сохранить для WC то, что TS-BIOS оставил в странице 5.
;
; ЧТО ОСТАВЛЯЕТ TS-BIOS (ts-bios.asm, метка RES_BD_XX): окна #4000 — страница 5, #8000 — 2, #C000 — 0;
; в окне #0000 — ПЗУ Бейсика 48; экран — страница 5, режим ZX; частота — из NVRAM. Прерывания после
; карты SD запрещены, а после диска IDE — разрешены: первым делом — di. Файл он грузит по адресу из
; заголовка hobeta (#8000) и дочитывает его последний кластер целиком, поэтому за концом загрузчика — мусор:
; рабочие ячейки надо заполнять самим.
;
; ПАМЯТЬ: всё — в странице 2 (окно #8000): код, буферы за ним, стек под #C000. Остальные окна
; меняет загрузка SPG.

        INCLUDE "evo_ports.inc"         ; порты TS-Conf (shared/z80)
CLOCK_14        equ 2                   ; SYSCONFIG: 14 МГц
STACK_TOP       equ #C000

        org #8000
Start:
        di
        ld sp,STACK_TOP
        ld bc,SYSCONFIG                 ; дальше — на полной частоте; программе её поставит
        ld a,CLOCK_14                   ; загрузка SPG по заголовку
        out (c),a
        ld a,255                        ; для SpgLoad: устройство ещё не включено
        ld (DevState),a
        xor a
        ld (Asked),a
        call BootDevSelect
        ld (DevName),hl
        ld de,MsgNoDisk
        jp c,StopDevice
        ld hl,(DevRead+1)               ; чтение сектора — через нас: заодно посмотрим на пробел
        ld (LookAndRead.driver+1),hl
        ld hl,LookAndRead
        ld (DevRead+1),hl
        call LookSpace
        ld b,DEV_TRIES
.init:
        push bc
        call DevInit
        pop bc
        ld (DevState),a
        or a
        jr z,.ready
        djnz .init
        jr NotReady
.ready:
        ld hl,PathOs
        ld (PathNow),hl
        ld hl,NameZifi
        ld de,NameOsSpg
        call FindFile
        jr z,OsFound
        ld (OsWhy),a
        cp FE_NO_FAT                    ; раздела нет — нет на нём и WC: выбирать не из чего
        jr z,Explain
        cp FE_NO_FILE
        jr nz,OsFound                   ; файл есть, но негоден: с пробелом WC всё равно запустится
        ld a,1                          ; ОС на диске нет — грузим Wild Commander
        ld (NoOs),a
FindWc:
        ld hl,PathWc
        ld (PathNow),hl
        ld hl,NameWc
        ld de,NameBootC
        call FindFile
        jp z,WcLoad                     ; обратно не возвращается: ошибка — на Fail
        jr Explain
OsFound:                                ; файл ОС есть; годен ли он — в OsWhy
        call LookSpace
        ld a,(Asked)
        or a
        jp nz,Menu
RunOs:
        ld a,(OsWhy)
        or a
        jr nz,Explain
        call SysSave                    ; для WC, если ОС его запустит
        jp SpgLoad                      ; тоже не возвращается

; Почему не вышло: A — причина FE_… от FindFile.
Explain:
        dec a                           ; FE_READ
        jr z,NotReady
        ld de,MsgNoFat
        dec a
        jr z,StopDevice
        ld de,MsgMissing
        dec a
        jr z,StopFile
        ld de,MsgDamaged
        dec a
        jr z,StopFile
        ld de,MsgPieces
        jr StopFile
NotReady:
        ld de,MsgNotReady
StopDevice:                             ; дело в устройстве: имени файла в строке нет
        ld hl,MsgNone
        jr Stop

; Ошибка в загрузке файла: сектор не прочитался или файл — не то. Окна уже переключены — вернуть.
Fail:
        ld sp,STACK_TOP
        ld de,MsgDamaged
StopFile:
        ld hl,(PathNow)

; Сообщение на экране Evo и остановка: HL — первая часть строки, DE — вторая.
Stop:
        push de
        push hl
        call ScreenHead
        ld de,INK_ERROR*257             ; строки ошибки, 6 и 7, — красным
        call Paint67
        ld de,SCREEN+6*32+1
        ld a,(NoOs)                     ; искали уже WC — значит, и ОС не нашлась: сказать про обоих
        or a
        jr z,.one
        ld hl,PathOs
        call Print
        ld hl,MsgMissing
        call Print
        ld de,SCREEN+7*32+1
.one:
        pop hl
        call Print
        pop hl
        call Print
        ld de,SCREEN+#0800+1*32+1       ; вторая треть экрана, строка 9
        ld hl,MsgReset
        call Print
        call ScreenShow
        ld a,2                          ; красный бордюр
        out (#FE),a
Halt:
        jr Halt

; Начало экрана, у сообщения и у выбора одно: заголовок и название устройства.
ScreenHead:
        call ScreenClear
        ld de,SCREEN+1*32+1             ; строка 1 экрана, позиция 1
        ld hl,MsgTitle
        call Print
        ld de,SCREEN+4*32+1
        ld hl,MsgDevice
        call Print
        ld hl,(DevName)
        jp Print

; Цвет строк 6 и 7: D и E.
Paint67:
        ld hl,SCREEN_ATTR+6*32
        call .line
        ld d,e
.line:
        ld b,32
.cell:
        ld (hl),d
        inc hl
        djnz .cell
        ret

; --- пробел: что загрузить ------------------------------------------------------------------------

; Пробел нажат — запомнить. Клавиатура ZX: 8 полурядов по 5 клавиш; полуряд выбирает ноль в старшем байте
; порта #FE, нажатая клавиша читается нулём. Пробел — разряд 0 полуряда #7F. Портит только A и флаги.
LookSpace:
        ld a,#7F
        in a,(#FE)
        rrca
        ret c
        ld a,1
        ld (Asked),a
        ret

LookAndRead:                            ; сюда ведёт DevRead
        call LookSpace
.driver:
        jp 0                            ; драйвер устройства

; Выбор. Стрелки (на клавиатуре ZX — 6 и 7) и Enter либо сразу 1 или 2.
Menu:
        call ScreenHead
        ld de,SCREEN+6*32+1
        ld hl,MsgItemOs
        call Print
        ld de,SCREEN+7*32+1
        ld hl,MsgItemWc
        call Print
        ld de,SCREEN+#0800+1*32+1
        ld hl,MsgKeys
        call Print
        ld c,0                          ; что выбрано: 0 — ОС, 1 — WC
.paint:
        ld de,INK_CHOSEN*256+INK_TEXT
        ld a,c
        or a
        jr z,.colours
        ld de,INK_TEXT*256+INK_CHOSEN
.colours:
        call Paint67
        push bc
        call ScreenShow
        pop bc
.keys:
        ld a,#F7                        ; полуряд 1 2 3 4 5
        in a,(#FE)
        ld b,0
        rrca
        jr nc,.take                     ; 1
        inc b
        rrca
        jr nc,.take                     ; 2
        ld a,#EF                        ; полуряд 0 9 8 7 6
        in a,(#FE)
        bit 4,a
        jr z,.move                      ; вниз
        dec b
        bit 3,a
        jr z,.move                      ; вверх
        ld a,#BF                        ; полуряд Enter L K J H
        in a,(#FE)
        rrca
        jr c,.keys
        ld b,c
.take:
        xor a                           ; все полуряды сразу: клавишу отпустили — иначе она достанется программе
        in a,(#FE)
        cpl
        and #1F
        jr nz,.take
        ld a,b
        or a
        jp z,RunOs
        ld hl,SCREEN                    ; погасить выбор: дальше экран рисует WC
        ld de,SCREEN+1
        ld bc,#1AFF
        ld (hl),l
        ldir
        call WcWindow0                  ; wc_run.asm
        jp FindWc
.move:
        ld a,b
        cp c
        jr z,.keys
        ld c,a
        jr .paint

MsgTitle:       db "OS31 loader",0
MsgDevice:      db "Boot device: ",0
MsgNoDisk:      db "NOT A DISK DEVICE!",0
MsgNotReady:    db "DEVICE NOT READY!",0
MsgNoFat:       db "FAT32 NOT FOUND!",0
MsgMissing:     db " NOT FOUND!",0      ; эти три — после имени файла
MsgDamaged:     db " IS DAMAGED!",0
MsgPieces:      db ": TOO MANY PIECES!",0
MsgReset:       db "Fix it and press RESET",0
MsgNone:        db 0
MsgItemOs:      db "1 OS31",0
MsgItemWc:      db "2 Wild Commander",0
MsgKeys:        db "Arrows and Enter, or 1, 2",0
PathOs:         db "/zifi/OS.SPG",0
PathWc:         db "/wc/boot.$C",0
NameZifi:       db "ZIFI       "        ; имена — как в папках FAT32: 8 букв и 3
NameOsSpg:      db "OS      SPG"
NameWc:         db "WC         "
NameBootC:      db "BOOT    $C "

PathNow:        dw 0                    ; какой файл грузим — для сообщения

DevName:        dw 0
Asked:          db 0                    ; 1 — при загрузке нажимали пробел
OsWhy:          db 0                    ; почему /zifi/OS.SPG не прочитать (FE_…); 0 — он годен
NoOs:           db 0                    ; 1 — /zifi/OS.SPG не нашёлся, грузим WC
DevState:       db 0                    ; 0 — устройство включено (для spg_load.asm)

        INCLUDE "screen.asm"            ; сообщения на экране Evo
        INCLUDE "bootdev.asm"
        INCLUDE "drv_ide.asm"
        INCLUDE "fat32_find.asm"
SPG_DEV_READ    equ DevRead             ; устройство для spg_load.asm
SPG_DEV_INIT    equ DevInit
SPG_DEV_STATE   equ DevState
        INCLUDE "file_runs.asm"         ; чтение файла по списку кусков (shared/z80)
        INCLUDE "spg_load.asm"          ; SpgLoad (shared/z80)
HOB_BUF         equ SecBuf              ; буфер сектора для hob_load.asm
        INCLUDE "hob_load.asm"          ; HobRead (shared/z80)
        INCLUDE "wc_run.asm"            ; WcLoad
        INCLUDE "sysvars.asm"           ; SysSave
        INCLUDE "drv_sd.asm"            ; SD_INIT, SD_READ (shared/z80)
CodeEnd:

; Буферы секторов — за кодом, в файл они не входят
MbrBuf          equ (CodeEnd+511)&#FE00 ; таблица разделов: нужна до конца поиска
SecBuf          equ MbrBuf+512          ; BPB и папки
FatBuf          equ SecBuf+512          ; сектор таблицы FAT
        ASSERT FatBuf+512 <= STACK_TOP-256
