; Музыка на звуковых картах Evo — для агента ОС (os.asm).
;
; КАК ЭТО РАБОТАЕТ. Музыка для звуковой микросхемы — это записи в её регистры в нужные моменты. Записи
; готовит ESP: она разбирает файл (PT3, TFC, VGM, MIDI…) и присылает поток вида «записать то-то; ждать n
; тиков; записать то-то…». Агент складывает поток в кольцевой буфер (страница SND_PAGE), а играет его
; обработчик прерывания — точно по времени, что бы в этот момент ни делал главный цикл.
;
; КОЛЬЦЕВОЙ БУФЕР. Две стрелки: SndWrite — куда класть (двигает главный цикл), SndRead — откуда брать (двигает
; обработчик). Стрелки равны — буфер пуст. Дойдя до конца страницы, стрелка возвращается в начало.
; Каждую двигает только одна сторона и одной командой ld (адрес),hl — поэтому запрещать прерывания не
; нужно: обработчик видит либо прежнее место, либо новое, но не половину. SndWrite сдвигается, когда весь
; кусок уже лежит в буфере, а куски ESP присылает целыми записями — значит, обрывка записи обработчик
; не увидит.
;
; ТИКИ. Прерывание у TS-Conf возникает один раз за кадр, в строке VSINT. Обработчик тут же назначает
; следующую строку — на IntStep дальше, и прерывание приходит в том же кадре ещё раз. Так из одного
; кадрового прерывания получается до 16 тиков за кадр. Шаг 320 строк — один тик в кадр.
;
; ДОЛГИЙ ТИК. Записей в тике бывает много (начало мелодии на двух YM2203), и он может не успеть до следующего.
; Пропускать прерывания нельзя: следующую строку назначает именно обработчик. Поэтому он сразу разрешает
; прерывания снова. Второй обработчик, пришедший поверх первого, сам не играет, а только прибавляет
; единицу в SndDue («сколько тиков пора сыграть») и уходит; первый, закончив свой тик, видит, что есть
; ещё, и играет дальше.

SND_LINES       equ 320                 ; строк в кадре TS-Conf
SND_STEP_MIN    equ 20                  ; шаг тика — не меньше
SND_POLLS       equ 32                  ; столько раз спросить микросхему «занята?»: у исправной хватает

; состояния SndState (evo/PROTOCOL.md)
SND_CLOSED      equ 0
SND_PAUSE       equ 1
SND_PLAY        equ 2
SND_END         equ 3
SND_BAD         equ 4
SND_REPORT      equ 9                   ; байтов в ответе о состоянии

; виды записей потока
SND_WAIT        equ 0
SND_AY          equ 1
SND_FM          equ 2
SND_OUT         equ 3
SND_SAA         equ 4
SND_OPL0        equ 5
SND_OPL1        equ 6
SND_WAVE        equ 7
SND_MIDI        equ 8
SND_FINISH      equ #FF

; порты звуковых карт
AY_REG          equ #FFFD               ; номер регистра; у TurboSound FM чтение — занята ли микросхема
AY_DATA         equ #BFFD
SAA_REG         equ #01FF
SAA_DATA        equ #00FF
OPL_STATUS      equ #C4                 ; чтение: разряд 0 — занята, разряд 1 — читает заголовок волны
WAVE_PORT       equ #7E                 ; номер регистра волновой части OPL4
GS_COMMAND      equ #BB
AY_PORT_A       equ 14                  ; регистр AY: восемь выводов порта A
MIDI_LOW        equ #FB                 ; порт A: разряд 2 — провод MIDI, остальные — единицы

; какие карты глушить: разряды SndMask
SNDM_AY         equ 0
SNDM_FM         equ 1
SNDM_SAA        equ 2
SNDM_OPL        equ 3
SNDM_GS         equ 4
SNDM_MIDI       equ 5

; --- прерывание ------------------------------------------------------------------------------------
; Включить прерывания (само разрешение, ei, — у того, кто зовёт). Режим 2: процессор берёт адрес
; обработчика из таблицы — по старшему байту из регистра I и младшему, который выставила TS-Conf. Таблица из
; 257 одинаковых байтов годится для любого младшего.
IntStart:
        ld hl,INT_TABLE
        ld de,INT_TABLE+1
        ld bc,256
        ld (hl),high INT_JUMP
        ldir
        ld a,#C3                        ; jp IntHandler
        ld (INT_JUMP),a
        ld hl,IntHandler
        ld (INT_JUMP+1),hl
        ld a,high INT_TABLE
        ld i,a
        im 2
        ld bc,VSINTL
        xor a
        out (c),a
        inc b
        out (c),a
        ld bc,INTMASK
        ld a,INT_FRAME
        out (c),a
        ret

IntHandler:
        push af
        push bc
        push hl
        ; где прерывание возникнет в следующий раз: на шаг дальше, а за концом кадра — в строке 0
        ld hl,(IntLine)
        ld bc,(IntStep)
        add hl,bc
        ld bc,SND_LINES
        or a
        sbc hl,bc
        add hl,bc
        jr c,.same_frame
        ld hl,(FrameCount)              ; кадр кончился — часы агента
        inc hl
        ld (FrameCount),hl
        ld hl,0
.same_frame:
        ld (IntLine),hl
        ld bc,VSINTL
        out (c),l
        inc b                           ; VSINTH
        out (c),h
        ld hl,SndDue
        inc (hl)
        ld a,(hl)
        dec a
        jr nz,.leave                    ; под нами уже играет другой обработчик: тик сыграет он
        ld a,(SndState)
        cp SND_PLAY
        jr z,.play
        ld (hl),0
.leave:
        pop hl
        pop bc
        pop af
        ei
        ret
.play:
        ei                              ; следующее прерывание — не раньше чем через тик
        push de
        ld a,SND_PAGE                   ; окно #C000 — на буфер музыки
        ld bc,PAGE3
        out (c),a
.tick:
        call SndTick
        ld hl,SndDue
        dec (hl)
        jr nz,.tick                     ; пока играли, пришёл ещё тик
        ld a,(SpgPage3)                 ; окно — как было у главного цикла
        ld bc,PAGE3
        out (c),a
        pop de
        pop hl
        pop bc
        pop af
        ret                             ; прерывания уже разрешены

; Один тик музыки. Портит AF, BC, DE, HL.
SndTick:
        ld a,(SndState)                 ; музыка могла кончиться в прошлом тике этого же обработчика
        cp SND_PLAY
        ret nz
        ld a,(SndHold)                  ; ждём ещё?
        or a
        jr z,.play
        dec a
        ld (SndHold),a
        jr .count
.play:
        ld hl,(SndRead)
        call SndExec
        ld (SndRead),hl
        jr c,.stop                      ; чем кончилось — см. SndExec
        or a
        jr z,.empty
        dec a                           ; этот тик сыгран, ждать ещё A − 1
        ld (SndHold),a
.count:
        ld hl,(SndTicks)
        inc hl
        ld (SndTicks),hl
        ld a,h
        or l
        ret nz
        ld hl,(SndTicks+2)
        inc hl
        ld (SndTicks+2),hl
        ret
.empty:                                 ; ESP не успела: попробуем в следующем тике
        ld hl,(SndMissed)
        inc hl
        ld (SndMissed),hl
        ret
.stop:
        ld a,(SndLast)
        ld (SndState),a
        ret

; Следующий байт потока — в A. Стрелка HL за концом страницы (#FFFF → #0000) возвращается на #C000.
        MACRO SNDBYTE
        ld a,(hl)
        inc l
        jr nz,.sb_same
        inc h
        jr nz,.sb_same
        ld h,#C0
.sb_same:
        ENDM

; Исполнить записи потока с HL до конца тика. Выход: HL — за последней исполненной записью; чем кончилось:
; CF=1 — музыка кончилась (в SndLast — SND_END или SND_BAD); CF=0, A = 0 — записей в буфере больше нет;
; CF=0, A = 1…255 — ждать A тиков. Портит BC, DE.
SndExec:
        ld de,(SndWrite)
        or a
        sbc hl,de
        add hl,de
        ld a,0
        ret z                           ; буфер пуст
        SNDBYTE
        cp SND_FINISH
        jp z,.finish
        cp SND_MIDI+1
        jp nc,.bad
        ld c,a
        SNDBYTE                         ; второй байт: сколько пар, ожидание или порт
        ld e,a
        ld a,c
        cp SND_MIDI
        jp z,.midi
        or a
        jr z,.wait
        dec a
        jr z,.ay
        dec a
        jr z,.fm
        dec a
        jp z,.out
        dec a
        jp z,.saa
        dec a
        ld d,#C4
        jr z,.opl
        dec a
        ld d,#C6
        jr z,.opl
        ld d,WAVE_PORT
.opl:                                   ; D — порт номера регистра, следующий за ним — порт значения
        ld a,d
        cp WAVE_PORT
        jr z,.wave
        ld b,SND_POLLS
.opl_busy_reg:
        in a,(OPL_STATUS)
        rrca
        jr nc,.opl_reg
        djnz .opl_busy_reg
.opl_reg:
        ld c,d
        SNDBYTE
        out (c),a
        ld b,SND_POLLS
.opl_busy_value:
        in a,(OPL_STATUS)
        rrca
        jr nc,.opl_value
        djnz .opl_busy_value
.opl_value:
        inc c
        SNDBYTE
        out (c),a
        dec e
        jr nz,.opl
        jr SndExec
; Волновая часть: каналу дали другой звук (регистры #08–#1F) — OPL4 читает его заголовок из своей памяти, до 0,3 мс.
; Запись в это время она потеряет. Читает — в состоянии разряд 1. 256 опросов — 0,7 мс.
.wave:
        ld b,0
.wave_busy:
        in a,(OPL_STATUS)
        and %11
        jr z,.opl_reg
        djnz .wave_busy
        jr .opl_reg

.wait:
        ld a,e
        or a
        jp z,.bad
        ret

.ay:
        ld bc,AY_REG
        SNDBYTE
        out (c),a
        ld b,high AY_DATA
        SNDBYTE
        out (c),a
        dec e
        jr nz,.ay
        jp SndExec

.fm:
        ld bc,AY_REG
        call FmReady
        SNDBYTE
        out (c),a
        call FmReady
        ld b,high AY_DATA
        SNDBYTE
        out (c),a
        dec e
        jr nz,.fm
        jp SndExec

.out:                                   ; E — младший байт порта
        ld c,e
        SNDBYTE
        ld b,a
        SNDBYTE
        out (c),a
        jp SndExec

; Байты для синтезатора MIDI. Микросхему AY (YM1) уже выбрала запись #FE в порт #FFFD.
.midi:
        ld bc,AY_REG
        ld a,AY_PORT_A
        out (c),a
.midi_byte:
        SNDBYTE
        call MidiOut
        dec e
        jr nz,.midi_byte
        jp SndExec

.saa:
        ld bc,SAA_REG
        SNDBYTE
        out (c),a
        dec b                           ; SAA_DATA
        SNDBYTE
        out (c),a
        dec e
        jr nz,.saa
        jp SndExec

.bad:
        ld a,SND_BAD
        jr .last
.finish:
        ld a,SND_END
.last:
        ld (SndLast),a
        scf
        ret

; Послать байт A синтезатору MIDI. Портит A, BC и флаги; прерывания после неё разрешены.
;
; Синтезатор (SAM2695 на ZX-MultiSound) слушает один провод: разряд 2 порта A микросхемы AY. Байт идёт по нему
; разряд за разрядом, каждый — ровно 32 мкс (31250 в секунду): сначала 0 — «внимание, байт», потом восемь разрядов, младший
; первым, и 1 — «конец». Регистр порта (AY_PORT_A) уже выбран.
;
; Время отмеряем самими командами, поэтому на один байт (320 мкс) процессор переходит на 3,5 МГц: на этой частоте память
; отвечает без задержек, и команда всегда длится столько, сколько написано в справочнике. На 14 МГц — как повезёт. Один
; оборот цикла — 112 тактов, это и есть 32 мкс.
;
; Прерывания на это время запрещены, а запрос кадрового прерывания живёт всего 9 мкс: не успели — пропало. Поэтому ESP даёт
; на один тик не больше байтов, чем успевает уйти до следующего прерывания (os/modules/evosound/music.cpp).
MidiOut:
        push hl
        ld l,a
        ld h,10                         ; разрядов вместе с первым нулём и последней единицей
        di
        ld a,(SysClock)
        and %11111100                   ; 3,5 МГц; заодно CF = 0 — это первый ноль
        ld bc,SYSCONFIG
        out (c),a
        ld bc,AY_DATA
.bit:                                   ; CF — очередной разряд                    тактов
        sbc a,a                         ; 1 — #FF, 0 — 0                                4
        or MIDI_LOW                     ; 1 — #FF, 0 — #FB                              7
        out (c),a                       ;                                              12
        ld a,3                          ;                                               7
.hold:
        dec a                           ;                                      3 раза по 4
        jr nz,.hold                     ;                                12, 12 и напоследок 7
        ld a,0                          ; дотянуть до 112                               7
        nop                             ;                                               4
        scf                             ; сверху — единицы: из них выйдет последний разряд  4
        rr l                            ;                                               8
        dec h                           ; CF не меняет                                  4
        jr nz,.bit                      ;                                              12
        ld a,(SysClock)
        ld bc,SYSCONFIG
        out (c),a
        ei
        pop hl
        ret

; Ждать, пока YM2203 не занята: разряд 7 состояния (порт BC = AY_REG). Не дольше SND_POLLS опросов: без
; TurboSound FM в компьютере порт отдаёт что попало, а обработчик зависать не должен. Портит AF, D.
FmReady:
        ld d,SND_POLLS
.poll:
        in a,(c)
        ret p
        dec d
        jr nz,.poll
        ret

; --- приказы ESP -------------------------------------------------------------------------------------
; Закрыть музыку: обработчик больше не играет, карты молчат. Зовут и когда ESP пропала.
SndClose:
        xor a
        ld (SndState),a
        ld a,(SndMask)
        call SndSilence
        xor a
        ld (SndMask),a
        ld hl,SND_LINES                 ; прерывание — снова раз в кадр
        ld (IntStep),hl
        ret

; Заглушить карты по разрядам A. Списки записей — внизу, исполняет их тот же SndExec. Обработчик в это время
; потока не трогает: SndState — не «играет».
SndSilence:
        ld c,a
        ld hl,OffLists
        ld b,SNDM_MIDI+1
.next:
        ld e,(hl)
        inc hl
        ld d,(hl)
        inc hl
        rr c
        jr nc,.skip
        push bc
        push hl
        ex de,hl
        call SndExec
        pop hl
        pop bc
.skip:
        djnz .next
        ret

; SND_OPEN: [какие карты][шаг LE16].
DoSndOpen:
        push hl
        ld hl,3
        or a
        sbc hl,bc
        pop hl
        jp nz,OrderBad
        ld a,(hl)
        inc hl
        ld e,(hl)
        inc hl
        ld d,(hl)
        ld hl,SND_LINES                 ; шаг — от SND_STEP_MIN до SND_LINES
        or a
        sbc hl,de
        jp c,OrderBad
        ld hl,SND_STEP_MIN-1
        or a
        sbc hl,de
        jp nc,OrderBad
        push af
        push de
        call SndClose
        pop de
        pop af
        ld (SndMask),a
        ld (IntStep),de
        ld hl,#C000
        ld (SndRead),hl
        ld (SndWrite),hl
        ld hl,0
        ld (SndTicks),hl
        ld (SndTicks+2),hl
        ld (SndMissed),hl
        xor a
        ld (SndHold),a
        ld a,SND_PAUSE
        ld (SndState),a
        xor a
        ret

; SND_PUT: [записи…] — в буфер.
DoSndPut:
        ld a,(SndState)
        or a
        jp z,OrderBad                   ; сначала SND_OPEN
        ld a,b
        or c
        jr z,.done
        push hl
        call SndFree                    ; HL — сколько свободно
        or a
        sbc hl,bc
        pop hl
        ld a,ERR_FULL
        jp c,SndAnswer
        ld a,SND_PAGE                   ; окно #C000 — на буфер
        ld (SpgPage3),a
        push bc
        ld bc,PAGE3
        out (c),a
        pop bc
        ld de,(SndWrite)
        ld (PutLeft),bc
        push hl
        ld hl,0
        or a
        sbc hl,de                       ; HL — места до конца страницы
        or a
        sbc hl,bc
        jr nc,.whole
        add hl,bc                       ; весь кусок не влезает: сначала — столько, сколько влезет
        ld b,h
        ld c,l
        pop hl
        push bc
        ldir
        ex (sp),hl                      ; HL — сколько влезло, на стеке — остаток куска
        ex de,hl
        ld hl,(PutLeft)
        or a
        sbc hl,de
        ld b,h
        ld c,l
        ld de,#C000                     ; остаток — с начала страницы
.whole:
        pop hl
        ldir
        ld a,d
        or e
        jr nz,.store
        ld d,#C0                        ; кусок лёг точно до конца страницы
.store:
        ld (SndWrite),de                ; только теперь обработчик увидит весь кусок
.done:
        xor a
        jr SndAnswer

; SND_CTL: [0 — стоп, 1 — играть, 2 — пауза, 3 — только спросить, 4 — забыть несыгранное].
DoSndCtl:
        dec bc
        ld a,b
        or c
        jp nz,OrderBad
        ld a,(hl)
        cp 5
        jp nc,OrderBad
        cp 3
        jr z,.ask
        jr nc,.forget
        or a
        jr z,.stop
        ld b,a
        ld a,(SndState)
        or a
        jp z,OrderBad
        dec b
        jr z,.play
        cp SND_PLAY                     ; пауза — только то, что играет
        jr nz,.ask
        ld a,SND_PAUSE
        ld (SndState),a
        ld a,(SndMask)                  ; General Sound играет сама — её ESP остановит сценарием портов
        and ~(1<<SNDM_GS)&255
        call SndSilence
        jr .ask
.play:
        cp SND_PAUSE
        jr nz,.ask
        ld a,SND_PLAY
        ld (SndState),a
        jr .ask
; Буфер пуст, и ждать больше нечего: следующая запись ESP прозвучит в ближайшем тике. Обе стрелки и ожидание меняются
; вместе, поэтому тик между ними пропустить нельзя.
.forget:
        ld a,(SndState)
        or a
        jp z,OrderBad
        di
        ld hl,(SndRead)
        ld (SndWrite),hl
        xor a
        ld (SndHold),a
        ei
        jr .ask
.stop:
        call SndClose
.ask:
        xor a
; Ответ о состоянии музыки; A — итог приказа.
SndAnswer:
        push af
        ld hl,(SndTicks)                ; четыре байта двумя командами: между ними мог пройти тик —
.again:                                 ; читать, пока начало не совпадёт
        ld de,(SndTicks+2)
        ld (AnsData+5),de
        ld (AnsData+3),hl
        ex de,hl
        ld hl,(SndTicks)
        or a
        sbc hl,de
        add hl,de
        jr nz,.again
        ld a,(SndState)
        ld (AnsData),a
        ld hl,(SndMissed)
        ld (AnsData+1),hl
        call SndFree
        ld (AnsData+7),hl
        ld hl,AnsData+SND_REPORT
        ld (AnsPtr),hl
        pop af
        ret

; Сколько байтов свободно в буфере — в HL. Один всегда остаётся пустым, иначе полный буфер не отличить от
; пустого. Сохраняет BC. Портит AF, DE.
SndFree:
        ld hl,(SndRead)
        ld de,(SndWrite)
        scf
        sbc hl,de
        ld a,h
        and #3F
        ld h,a
        ret

; --- как заглушить карты: записи потока -----------------------------------------------------------------
OffLists:       dw OffAy,OffFm,OffSaa,OffOpl,OffGs,OffMidi      ; по разрядам SndMask
; Громкость всех каналов — 0. Две микросхемы TurboSound выбирает запись #FE и #FF в порт номера регистра.
OffAy:          db SND_OUT : dw AY_REG : db #FE
                db SND_AY,3, 8,0, 9,0, 10,0
                db SND_OUT : dw AY_REG : db #FF
                db SND_AY,3, 8,0, 9,0, 10,0
                db SND_WAIT,1
; То же и отпустить все ноты FM (регистр #28: 0, 1, 2 — номер канала). #F8, #F9 — выбор YM2203.
OffFm:          db SND_OUT : dw AY_REG : db #F8
                db SND_FM,6, #28,0, #28,1, #28,2, 8,0, 9,0, 10,0
                db SND_OUT : dw AY_REG : db #F9
                db SND_FM,6, #28,0, #28,1, #28,2, 8,0, 9,0, 10,0
                db SND_OUT : dw AY_REG : db #FF
                db SND_WAIT,1
; #F6 — у ZX-MultiSound включить тактовую частоту SAA1099: без неё записи не дойдут.
OffSaa:         db SND_OUT : dw AY_REG : db #F6
                db SND_SAA,7, 0,0, 1,0, 2,0, 3,0, 4,0, 5,0, #1C,0
                db SND_OUT : dw AY_REG : db #FF
                db SND_WAIT,1
; OPL4: FM — отпустить ноты и ударные; волновая часть — отпустить все 24 канала и погасить быстро (#40).
OffOpl:         db SND_OPL0,10, #B0,0, #B1,0, #B2,0, #B3,0, #B4,0, #B5,0, #B6,0, #B7,0, #B8,0, #BD,0
                db SND_OPL1,9, #B0,0, #B1,0, #B2,0, #B3,0, #B4,0, #B5,0, #B6,0, #B7,0, #B8,0
                db SND_WAVE,24
WAVE_REG = #68
                DUP 24
                db WAVE_REG,#40
WAVE_REG = WAVE_REG+1
                EDUP
                db SND_WAIT,1
; General Sound: #F3 — сброс программы карты: модуль останавливается.
OffGs:          db SND_OUT : dw GS_COMMAND : db #F3
                db SND_WAIT,1

; Синтезатор MIDI: на всех шестнадцати каналах — ручка 120, «замолчать сразу».
OffMidi:        db SND_OUT : dw AY_REG : db #FE
MIDI_CHANNEL = #B0
                DUP 16
                db SND_MIDI,3, MIDI_CHANNEL,120,0
MIDI_CHANNEL = MIDI_CHANNEL+1
                EDUP
                db SND_OUT : dw AY_REG : db #FF
                db SND_WAIT,1

; --- переменные --------------------------------------------------------------------------------------
SysClock:       db 0                    ; что записано в SYSCONFIG: частота и кэш
FrameCount:     dw 0                    ; кадры с начала работы — часы агента
IntLine:        dw 0                    ; строка, в которой возникнет следующее прерывание
IntStep:        dw SND_LINES            ; через сколько строк — следующее
SndDue:         db 0                    ; тиков пора сыграть
SndState:       db SND_CLOSED
SndMask:        db 0                    ; какие карты глушить
SndLast:        db 0                    ; почему кончился поток: SND_END или SND_BAD
SndHold:        db 0                    ; тиков ещё ждать
PutLeft:        dw 0                    ; длина куска SND_PUT
SndRead:        dw #C000
SndWrite:       dw #C000
SndTicks:       ds 4                    ; сыграно тиков
SndMissed:      dw 0                    ; тиков, когда буфер был пуст
