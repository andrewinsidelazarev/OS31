; OS.SPG — программа Z80 операционной системы VDAC4 («агент ОС»). Лежит в /zifi/ загрузочного
; устройства Evo, запускает её загрузчик ОС (boot.asm).
;
; ЧТО ДЕЛАЕТ. Сама ОС работает в ESP32-S31. Агент отдаёт ей всё, что есть только у Evo:
;   - диски: карты SD, диски IDE Nemo и SMUC — чтение и запись секторов (os_disk.asm, blk_serve.asm);
;   - клавиатуру PS/2, мышь и джойстик Kempston (evo_input.asm);
;   - часы Evo и память настроек NVRAM (os_ports.asm);
;   - звуковые карты Evo: AY, TurboSound, TurboSound FM, SAA1099, MoonSound, General Sound
;     (os_sound.asm — музыка по прерыванию, os_ports.asm — всё остальное);
;   - экран: у VDAC4 он или у Evo; текстовый экран Evo с консолью ОС (os_text.asm);
;   - запуск Wild Commander и программ Evo (os_run.asm).
; ПРАВИЛО: агент знает порты, а не форматы. Папки, файлы, форматы музыки разбирает ESP.
;
; ПРОТОКОЛ — evo/PROTOCOL.md: кадры, коды, ответы, что бывает при сбоях.
;
; ПОРЯДОК РАБОТЫ
;   1. прерывания раз в кадр (по ним — время и музыка), загрузочное устройство — из NVRAM;
;   2. связь с ESP и HELLO — повторять, пока ESP не ответит (Connect). Долго молчит — сообщение на
;      экране Evo;
;   3. главный цикл (Main): приказ от ESP — исполнить; нет — опросить клавиатуру и мышь; раз в секунду —
;      ALIVE: ESP жива? Нет — музыку остановить, экран — Evo, снова к шагу 2.
;
; ПАМЯТЬ. Всё своё — в странице 2 (окно #8000): код, переменные, таблица прерываний, стек. Окно #C000 —
; рабочие страницы: BUF_PAGE — сектора, SND_PAGE — буфер музыки, TXT_PAGE и соседняя — текстовый экран, SYS_KEEP — то, что
; TS-BIOS оставил для программ. Все они — в участке OWN_FIRST…OWN_LAST: ни SPG, ни эмулятор дисковода (os_run.asm) его не
; занимают, поэтому программу можно собрать в памяти, пока агент ещё работает. Окна #0000 (ПЗУ Бейсика 48 с буквами) и #4000
; (экран) — для сообщений.
;
; ПРЕРЫВАНИЯ РАЗРЕШЕНЫ ВСЁ ВРЕМЯ, кроме запуска WC. Запрещать их нельзя даже ненадолго: импульс INT у
; TS-Conf длится 32 такта, и если он придётся на запрет — тик музыки пропал. Поэтому:
;   - канал SPI собран с ключом ZIFI_SPI_EI;
;   - окно #C000 переключается только так: сначала номер страницы — в ячейку SpgPage3, потом — в порт.
;     Обработчик прерывания переключает окно на свою страницу, а уходя, возвращает по ячейке;
;   - запасные регистры и IX обработчик не трогает.

        device zxspectrum128
        DEFINE ZIFI_SPI                 ; канал до ESP — SPI платы VDAC4
        DEFINE ZIFI_SPI_DMA             ; порции DMA
        DEFINE ZIFI_OS_SD               ; READ карты в blk_serve.asm через DMA
        DEFINE ZIFI_OS_NEMO             ; только READ Nemo в буфер агента
        DEFINE ZIFI_SPI_EI              ; прерывания в канале не запрещаются
        DEFINE IDE_SUM                  ; чтение с IDE считает сумму сектора
WC_PAGE2        equ SpgPage2            ; из этих ячеек DMA узнаёт страницы окон #8000 и #C000
WC_PAGE3        equ SpgPage3

        INCLUDE "evo_ports.inc"         ; порты TS-Conf (shared/z80)

PROTO_VERSION   equ 1                   ; версия протокола (evo/PROTOCOL.md)
OS_VERSION_HI   equ 0                   ; версия агента: 0.2 — приказ TEXT, 0.3 — PUT, FETCH, CALL, START,
OS_VERSION_LO   equ 16                  ; 0.4 — долгая запись не обрывается (приказ обнуляет счёт пропусков ALIVE),
                                        ; 0.5 — приказ STORE (записать и сверить) и быстрые циклы диска Nemo,
                                        ; 0.6 — музыка: «забыть несыгранное»; 0.7 — синтезатор MIDI; 0.8 — STORE_SD,
                                        ; 0.9 — STORE_SD до 32 секторов; 0.10 — RAM_READ и RAM_WRITE
                                        ; 0.11 — чтение Nemo IDE через DMA с проверкой против PIO
                                        ; 0.12 — INFO с чтением S.M.A.R.T. на IDE
                                        ; 0.13 — READ сериями и поток Nemo для плеера
                                        ; 0.14 — завершение DMA и раздельные причины перехода на порты
                                        ; 0.15 — проверка наличия IDE в TS-Conf до первой пробы DMA
                                        ; 0.16 — STORE_NEMO с записью и обратным чтением сериями

; --- коды кадров (evo/PROTOCOL.md) -----------------------------------------------------------
C_HELLO         equ #47                 ; Z80 → ESP
C_ALIVE         equ #48
C_PULL          equ #49
C_INPUT         equ #4A
C_BLK_DATA      equ #4B
C_BLK_DONE      equ #4C                 ; DONE — ответ на любой приказ
R_HELLO         equ #C7                 ; ESP → Z80: ответы
R_ALIVE         equ #C8
R_PULL          equ #C9
E_BLK_READ      equ #CA                 ; приказы
E_BLK_WRITE     equ #CB
E_ORDER_1       equ #CC                 ; SYNC — первый из тех, что в таблице Orders
E_BLK_STORE     equ #DB                 ; записать и сверить одним приказом (0.5)
E_BLK_STORE_SD  equ #DC                 ; карта SD, вся порция с проверкой одним обменом DMA (0.8)
E_RAM_READ      equ #DD                 ; страница кэша Evo → ESP (0.10)
E_RAM_WRITE     equ #DE                 ; страница кэша ESP → Evo (0.10)
E_BLK_STORE_NEMO equ #DF                ; Nemo IDE, до 32 секторов с полной сверкой (0.16)
E_RUN_WC        equ #D5
PULL_BLK        equ 2                   ; вид данных в C_PULL: сектора записи

ERR_ORDER       equ #D5                 ; итоги DONE: приказ непонятен,
ERR_PORT_WAIT   equ #D6                 ; сценарий портов не дождался,
ERR_FULL        equ #D7                 ; в буфере музыки нет места,
ERR_WC          equ #D8                 ; WC не загрузился
                                        ; (остальные — blk_serve.asm, drv_sd.asm, drv_ide.asm)

; --- память ----------------------------------------------------------------------------------
OWN_FIRST       equ #E8                 ; рабочие страницы агента: с этой
OWN_LAST        equ #EF                 ; по эту (os_run.asm не даёт их программам)
TXT_PAGE        equ #E8                 ; текстовый экран; буквы — в #E9 (номер XOR 1)
SYS_KEEP        equ #EA                 ; системные переменные Бейсика (sysvars.asm)
BUF_PAGE        equ #EC                 ; буфер секторов
SND_PAGE        equ #ED                 ; буфер музыки
        ASSERT TXT_PAGE >= OWN_FIRST && SND_PAGE <= OWN_LAST && !(TXT_PAGE & 1)
STACK_TOP       equ #C000
INT_TABLE       equ #BC00               ; таблица прерываний, 257 байтов #BD,
INT_JUMP        equ #BDBD               ; поэтому обработчик — всегда здесь (jp IntHandler)
CLOCK_14        equ 2                   ; SYSCONFIG: 14 МГц
INT_FRAME       equ #01                 ; INTMASK: только кадровое прерывание

; --- время — в кадрах: 48,83 в секунду ---------------------------------------------------------
FRAMES_SECOND   equ 49
HELLO_FRAMES    equ 2*FRAMES_SECOND     ; ждать ответа на HELLO
QUIET_FRAMES    equ 5*FRAMES_SECOND     ; столько ждать ESP молча: после включения ей нужно время
ALIVE_MISSES    equ 3                   ; столько ALIVE подряд без ответа — ESP пропала

; Почему нет связи (для сообщения)
WHY_SILENT      equ 1                   ; ESP не отвечает
WHY_NO_OS       equ 2                   ; отвечает, но в прошивке нет ОС
WHY_VERSION     equ 3                   ; версии не подходят

        org #8000
Start:
        di
        ld sp,STACK_TOP
        call IntStart                   ; прерывания (os_sound.asm)
        ld a,NV_CPU_CACHE               ; частота — 14 МГц, кэш — как выбрал пользователь в TS-BIOS:
        call NvRead                     ; с ним же работает и WC
        and 1
        rlca
        rlca
        or CLOCK_14
        ld (SysClock),a
        ld bc,SYSCONFIG
        out (c),a
        ld a,NV_BOOT_DEVICE
        call NvRead
        ld (HelloDevice),a
        call SysKeep                    ; sysvars.asm: копию загрузчика — в свою страницу
        ei

; --- связь с ESP -----------------------------------------------------------------------------
; Сюда — при старте и каждый раз, когда ESP пропала. Уходит отсюда только в Main.
Connect:
        ld sp,STACK_TOP
        call SndClose                   ; музыку играть некому
        call TextOff                    ; и писать на текстовом экране
        ld bc,VCONFIG                   ; монитор — Evo: ядро ОС в Tang без ESP не нужно
        ld a,VID_ZX
        out (c),a
        xor a
        ld (ScreenVdac),a
        out (#FE),a                     ; чёрный бордюр
        ld (WhyShown),a
        ld hl,(FrameCount)
        ld (ConnectAt),hl
.again:
        call ZiFi_Init
        ld a,WHY_SILENT
        jr c,.explain
        call Proto_ResetRx              ; недобранный кадр прошлой связи — выбросить
        call MediaProbe
        call Hello
        or a
        jr z,.connected
.explain:
        call Explain
        ld b,FRAMES_SECOND/2            ; передышка: полсекунды
.rest:
        halt
        djnz .rest
        jr .again
.connected:
        ld (LastSeq),a                  ; A = 0: приказов ещё не было
        ld (AliveMiss),a
        ld (Ps2Ready),a                 ; очередь клавиатуры начать заново
        ld (InKept),a
        ld hl,(FrameCount)
        ld (AliveAt),hl
        ld a,(WhyShown)                 ; было сообщение — стереть
        or a
        call nz,ScreenClear

; --- главный цикл ----------------------------------------------------------------------------
; Чужие кадры (то, что прошивка шлёт сама) пропускаются.
Main:
        call Proto_Poll
        jr nc,.idle
        cp R_ALIVE
        jr z,.alive
        cp E_RUN_WC
        jp z,RunWc
        ld hl,.served                   ; куда вернутся процедуры приказов
        push hl
        cp E_BLK_READ
        jr z,.read
        cp E_BLK_WRITE
        jr z,.write
        cp E_BLK_STORE
        jr z,.store
        cp E_BLK_STORE_SD
        jr z,.store
        cp E_BLK_STORE_NEMO
        jr z,.store
        cp E_RAM_READ
        jp z,RamRequest
        cp E_RAM_WRITE
        jp z,RamRequest
        sub E_ORDER_1
        cp ORDERS
        jr c,.order
        pop hl
        jr Main
; Приказ — значит, ESP жива и нас знает: без сеанса она приказов не шлёт. Счёт пропусков ALIVE начинается заново (три метки ниже).
; Без этого долгая запись обрывалась: ServeWrite ждёт от ESP секторы и прочие кадры в это время выбрасывает — и ответ на ALIVE, если
; он стоял в очереди за приказом. Три таких пропажи подряд — и агент «терял» живую ESP и здоровался заново, а запись кончалась
; ошибкой (плата, 27.12.2026, OS.SPG 0.3: файл с карты SD не копировался на диск Nemo).
.order:
        ld hl,AliveMiss
        ld (hl),0
        jp Order
.read:
        xor a                           ; эти два повторяются без вреда, поэтому номер приказа для
        ld (LastSeq),a                  ; них не запоминается
        ld (AliveMiss),a
        jp ServeRead
.write:
        xor a
        ld (LastSeq),a
        ld (AliveMiss),a
        jp ServeWrite
.store:
        ld (StoreCommand),a
        xor a
        ld (LastSeq),a
        ld (AliveMiss),a
        jp ServeStore
.served:
        call InputPoll                  ; и среди потока приказов клавиатура не должна ждать
        jr Main
.alive:
        ld hl,(ProtoRxLen)
        ld a,h
        or l
        jr z,Main
        ld a,(ProtoBuf)                 ; 0 — работаем; иначе ESP нас не знает: она перезапустилась
        or a
        jp nz,Connect
        ld (AliveMiss),a
        jr Main
.idle:
        call InputPoll
        ld hl,(FrameCount)              ; прошла секунда — ALIVE
        ld de,(AliveAt)
        or a
        sbc hl,de
        ld de,FRAMES_SECOND
        sbc hl,de
        jp c,Main
        ld hl,(FrameCount)
        ld (AliveAt),hl
        ld hl,AliveMiss
        ld a,(hl)
        cp ALIVE_MISSES
        jp nc,Connect
        inc (hl)                        ; ответ придёт — обнулится
        ld a,C_ALIVE
        call Proto_SendEmpty            ; не ушёл — тоже пропуск
        jp Main

; HELLO и ответ на него. Выход: A = 0 — ESP приняла, иначе причина WHY_….
Hello:
        ld a,(RamClosed)                ; разряд 1 — запуск программ закрыл кэш до перезагрузки OS.SPG
        add a,a
        ld hl,MediaOk
        or (hl)                         ; разряд 0 — порции DMA есть
        ld (HelloCaps),a
        ld hl,HelloData
        ld bc,HelloEnd-HelloData
        ld a,C_HELLO
        call Proto_Send
        ld a,WHY_SILENT
        ret c
        ld hl,(FrameCount)
        ld (HelloAt),hl
.wait:
        call Proto_Poll
        jr nc,.time
        cp R_HELLO
        jr z,.answer
        cp RESP_ERROR                   ; «unsupported»: такой команды прошивка не знает
        ld a,WHY_NO_OS
        ret z
.time:
        ld hl,(FrameCount)
        ld de,(HelloAt)
        or a
        sbc hl,de
        ld de,HELLO_FRAMES
        sbc hl,de
        jr c,.wait
        ld a,WHY_SILENT
        ret
.answer:
        ld a,(ProtoBuf)
        or a
        ret z
        ld a,WHY_VERSION
        ret

; Сообщение на экране Evo: A — причина WHY_…. Молчание ESP объясняется не сразу, остальное — сразу.
; То же сообщение второй раз не рисуется, чтобы экран не мигал.
Explain:
        cp WHY_SILENT
        jr nz,.show
        ld hl,(FrameCount)
        ld de,(ConnectAt)
        or a
        sbc hl,de
        ld de,QUIET_FRAMES
        sbc hl,de
        ret c
.show:
        ld hl,WhyShown
        cp (hl)
        ret z
        ld (hl),a
        add a,a                         ; строка таблицы — адрес текста
        ld e,a
        ld d,0
        ld hl,WhyTexts-2
        add hl,de
        ld e,(hl)
        inc hl
        ld d,(hl)
        push de
        call ScreenClear
        ld hl,SCREEN_ATTR+4*32          ; строка причины, 4, — красным
        ld de,SCREEN_ATTR+4*32+1
        ld bc,31
        ld (hl),INK_ERROR
        ldir
        ld de,SCREEN+1*32+1
        ld hl,MsgTitle
        call Print
        ld de,SCREEN+4*32+1
        pop hl
        call Print
        ld de,SCREEN+6*32+1
        ld hl,MsgWait
        call Print
        ld de,SCREEN+#0800+1*32+1       ; вторая треть экрана: строка 9
        ld hl,MsgNoWc
        call Print
        jp ScreenShow

WhyTexts:       dw MsgSilent,MsgNoOs,MsgVersion
MsgTitle:       db "OS31: OS.SPG 0.16",0
MsgSilent:      db "ESP32 DOES NOT ANSWER!",0
MsgNoOs:        db "ESP32 FIRMWARE HAS NO OS!",0
MsgVersion:     db "OS.SPG DOES NOT FIT ESP32!",0
MsgWait:        db "Trying again...",0
MsgNoWc:        db "To run WC: RESET, hold SPACE",0

; --- приказы -----------------------------------------------------------------------------------
; A — номер в таблице. В ProtoBuf: [номер приказа][данные…]. Процедура приказа получает HL — данные, BC — их
; длину; прочитанное кладёт через AnsPut; возвращает A — итог. Повтор прежнего приказа (тот же номер)
; не исполняется: ESP не дождалась ответа — ей посылается прежний ответ.
Order:
        cp #D7-E_ORDER_1                ; PUT, FETCH, CALL и START отзывают кэш до обработки
        call nc,RamSeal
        ld e,a
        ld bc,(ProtoRxLen)
        ld a,b
        or c
        ret z
        ld a,(ProtoBuf)
        or a
        ret z                           ; номера 0 не бывает
        ld hl,LastSeq
        cp (hl)
        jr z,.answer
        ld (hl),0                       ; пока приказ исполняется, прежний ответ уже негоден
        ld (AnsBuf),a
        ld hl,AnsData
        ld (AnsPtr),hl
        ld d,0
        ld hl,Orders
        add hl,de
        add hl,de
        ld a,(hl)
        inc hl
        ld h,(hl)
        ld l,a
        ld (.call+1),hl
        ld hl,ProtoBuf+1
        dec bc                          ; без номера приказа
.call:
        call 0
        ld (AnsBuf+1),a
        ld a,(AnsBuf)
        ld (LastSeq),a
.answer:
        ld hl,(AnsPtr)
        ld de,AnsBuf
        or a
        sbc hl,de
        ld b,h
        ld c,l
        ex de,hl                        ; HL = AnsBuf
        ld a,C_BLK_DONE
        jp Proto_Send

Orders:                                 ; по порядку кодов, с E_ORDER_1
        dw DoSync                       ; #CC   os_disk.asm
        dw DoInfoExt                    ; #CD   os_smart.asm, os_disk.asm
        dw DoCellsGet                   ; #CE   os_ports.asm
        dw DoCellsSet                   ; #CF
        dw DoPorts                      ; #D0
        dw DoSndOpen                    ; #D1   os_sound.asm
        dw DoSndPut                     ; #D2
        dw DoSndCtl                     ; #D3
        dw DoScreen                     ; #D4
        dw OrderBad                     ; #D5 — RUN_WC: до таблицы он не доходит
        dw DoText                       ; #D6   os_text.asm
        dw DoPut                        ; #D7   os_run.asm
        dw DoFetch                      ; #D8
        dw DoCall                       ; #D9
        dw DoStart                      ; #DA
ORDERS          equ ($-Orders)/2

; Байт A — в ответ. Выход: CF=1 — ответ полон. Портит DE.
AnsPut:
        push hl
        ld hl,(AnsPtr)
        ld de,AnsEnd
        or a
        sbc hl,de
        add hl,de
        ccf
        jr c,.full
        ld (hl),a
        inc hl
        ld (AnsPtr),hl
.full:
        pop hl
        ret

; SCREEN: [0 — экран Evo, 1 — экран VDAC4].
DoScreen:
        ld a,(hl)
        dec bc
        ld d,a
        ld a,b
        or c
        jr nz,OrderBad
        ld a,d
        cp 2
        jr nc,OrderBad
        ld (ScreenVdac),a
        or a
        ld a,(VidEvo)                   ; экран Evo — обычный или текстовый
        jr z,.set
        ld a,VID_VDAC
.set:
        ld bc,VCONFIG
        out (c),a
        xor a
        ret

OrderBad:
        ld a,ERR_ORDER
        ret

; --- запуск Wild Commander -----------------------------------------------------------------------
; RUN_WC: [номер][устройство][кусков][куски…]. Файл сначала читается целиком (HobRead кладёт его в страницы 5 и
; 0, а то, что должно лечь на место агента, — в тень #F6), и только потом ESP получает «исполнено»: не
; прочитался — агент цел и работает дальше.
RunWc:
        call RamSeal
        ld a,(ProtoBuf)
        ld (DoneBuf),a
        ld a,(ProtoBuf+2)
        ld (RunsLeft),a
        ld e,a
        xor a
        ld (LastSeq),a                  ; AnsBuf сейчас займёт HobRead: прежнего ответа больше нет
        ld a,e
        or a
        jr z,.bad
        cp RUNS_MAX+1
        jr nc,.bad
        ld l,a                          ; длина: 3 + кусков × 6
        ld h,0
        ld d,h
        ld e,l
        add hl,hl
        add hl,de
        add hl,hl
        ld de,3
        add hl,de
        ld de,(ProtoRxLen)
        or a
        sbc hl,de
        jr nz,.bad
        ; RunTable уже в ProtoBuf+3. До конца HobRead нет ни одного Proto_Poll.
        ld a,(ProtoBuf+1)
        call BLK_OPEN
        or a
        jr nz,.done
        call SndClose
        di                              ; дальше окно #C000 переключает HobRead, а не агент
        call HobRead
        xor a
        call RunDone
        ; Evo — как после TS-BIOS (ts-bios.asm, метки RESET2 и RES_BD_XX). Что агент и запуск SPG не
        ; трогают (палитра, место прерывания в строке), то и так от него.
        call SysRestore                 ; sysvars.asm: системные переменные Бейсика
        ld a,VID_ZX
        call EvoLeave                   ; os_run.asm: экран и прерывания
        call WcWindow0                  ; wc_run.asm: окно #0000
        jp WcStart                      ; wc_run.asm: частота и кэш — из NVRAM, окна, стек, запуск
.bad:
        ld a,ERR_ORDER
.done:
        call RunDone
        jp Main

; Сюда приходят HobRead и ReadSectors: файл негоден или сектор не прочитался. Стек — любой.
Fail:
        ld sp,STACK_TOP
        ld a,(SpgPage3)                 ; окно #C000 — как было
        ld bc,PAGE3
        out (c),a
        ei
        ld a,ERR_WC
        call BLK_FAILED                 ; устройство на всякий случай включить заново
        ld a,ERR_WC
        call RunDone
        jp Main

RunDone:                                ; A — итог
        ld (DoneBuf+1),a
        ld hl,DoneBuf
        ld bc,2
        ld a,C_BLK_DONE
        jp Proto_Send


; --- переменные ----------------------------------------------------------------------------------
HelloData:      db PROTO_VERSION,OS_VERSION_HI,OS_VERSION_LO
HelloDevice:    db 0                    ; загрузочное устройство — число из NVRAM
HelloCaps:      db 0
HelloEnd:
HelloAt:        dw 0                    ; кадр, когда послан HELLO
ConnectAt:      dw 0                    ; когда начали искать ESP
WhyShown:       db 0                    ; какое сообщение на экране
AliveAt:        dw 0                    ; когда послан ALIVE
AliveMiss:      db 0                    ; сколько ALIVE подряд без ответа
LastSeq:        db 0                    ; номер приказа, ответ на который лежит в AnsBuf (0 — никакого)
AnsPtr:         dw 0                    ; куда класть следующий байт ответа
SpgPage2:       db 2                    ; страница окна #8000 — сам агент
SpgPage3:       db 0                    ; страница окна #C000
                ALIGN 2                 ; ответ с чётного адреса может забрать DMA
AnsBuf:         ds 2                    ; ответ: [номер приказа][итог][данные]
AnsData:        ds 1+512                ; самый длинный — INFO диска IDE
AnsEnd:

        INCLUDE "os_disk.asm"           ; диски
        INCLUDE "os_store.asm"          ; порция секторов от ESP с проверкой до записи
        INCLUDE "os_ram.asm"            ; RAM_READ и RAM_WRITE
        INCLUDE "os_sd.asm"             ; SD: многосекторные команды и DMA
        INCLUDE "os_nemo.asm"           ; Nemo IDE: чтение секторов через DMA
        INCLUDE "os_nemo_store.asm"     ; Nemo IDE: запись и обратное чтение сериями
        INCLUDE "os_ports.asm"          ; часы, NVRAM, сценарии портов
        INCLUDE "os_sound.asm"          ; прерывание и музыка
        INCLUDE "os_text.asm"           ; текстовый экран
        INCLUDE "os_run.asm"            ; запуск программ Evo
        INCLUDE "screen.asm"            ; сообщения на экране Evo
        INCLUDE "bootdev.asm"           ; устройства по номерам TS-BIOS
        INCLUDE "drv_ide.asm"
HOB_BUF         equ AnsBuf              ; буфер сектора для hob_load.asm
        INCLUDE "wc_run.asm"            ; WcStart
        INCLUDE "sysvars.asm"           ; SysRestore
        ; общее с коммандером и другими программами — shared/z80
        INCLUDE "blk_serve.asm"         ; ServeRead, ServeWrite
        INCLUDE "esp_media.asm"         ; порции DMA в ESP
        INCLUDE "evo_input.asm"         ; InputPoll
        DEFINE RUNS_IN_REQUEST          ; RUN_WC работает прямо со списком в кадре
        INCLUDE "file_runs.asm"         ; чтение файла по списку кусков
        INCLUDE "hob_load.asm"          ; HobRead
        INCLUDE "drv_sd.asm"
        INCLUDE "zifi_link.asm"
        INCLUDE "proto.asm"
CodeEnd:
        ASSERT RUNS_MAX*6+3 <= PROTO_MAX
        ASSERT CodeEnd <= INT_TABLE
        ; IntStart заполняет только 257 байтов IM2 и три байта JP в #BDBD.
        ds INT_TABLE+257-$              ; между таблицей и JP остаётся 188 байтов
        INCLUDE "os_smart.asm"
SmartEnd:
        ASSERT SmartEnd <= INT_JUMP
        ds INT_JUMP+3-$                 ; оставить JP обработчика IM2
        INCLUDE "os_ide_end.asm"
        ASSERT STACK_TOP-$ >= 448
