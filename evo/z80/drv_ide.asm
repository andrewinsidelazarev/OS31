; Диск IDE на ZX Evolution: контроллеры Nemo и SMUC, чтение и запись секторов.
;
; КАК УСТРОЕН ДИСК IDE СО СТОРОНЫ ПРОЦЕССОРА. У него восемь регистров по байту и регистр данных на
; 16 разрядов. Чтобы прочитать сектор, пишут в регистры его номер (LBA, 28 разрядов, четырьмя
; частями) и число секторов, потом команду #20. Диск ставит в состоянии разряд BSY («занят»),
; находит сектор, снимает BSY и ставит DRQ («бери данные»). Процессор забирает 256 слов.
;
; ЧЕМ ОТЛИЧАЮТСЯ КОНТРОЛЛЕРЫ. Только номерами портов: у Nemo регистры различаются младшим байтом
; порта, у SMUC — старшим. Поэтому драйвер один, а номера портов лежат в таблице: свою для каждого
; контроллера в неё копирует IdeSetPorts. Процессор 8-разрядный, поэтому слово идёт двумя
; чтениями: младший байт, а старший контроллер в это время запоминает и отдаёт через второй порт.
; Порядок «сначала младший» обязателен. При записи — наоборот: старший байт контроллер запоминает, а
; запись младшего отдаёт диску всё слово.
;
; КТО ВКЛЮЧАЕТ. Загрузчик ОС (boot.asm) — ему нужно только чтение; агент ОС (os_disk.asm) — ему нужно всё.
; Процедуры, которых программа не зовёт, в неё не попадают (IFUSED). С ключом IDE_SUM чтение считает
; сумму сектора: диск IDE её не даёт, а путь от Z80 до ESP проверить надо (evo/PROTOCOL.md).
;
; ОТКУДА ПОРТЫ — из исходников TS-BIOS (booter.asm) и Wild Commander (DIDENEMO.ASM, DIDESMUC.ASM).
; Отличие от них одно: ожидания здесь с пределом (IDE_WAIT, около 5 секунд на 14 МГц). У них без
; предела: отключённый диск — и загрузка висит молча, а нам нужно сообщение на экране.

IDE_READ        equ #20                 ; команда «читать секторы»
IDE_WRITE       equ #30                 ; «писать секторы»
IDE_FLUSH       equ #E7                 ; «дописать кэш на диск»
IDE_IDENTIFY    equ #EC                 ; «расскажи о себе»: 512 байтов — модель, размер, возможности
IDE_BSY         equ #80                 ; состояние: занят (остальные разряды тогда не верны)
IDE_DRDY        equ #40                 ; готов принимать команды
IDE_DF          equ #20                 ; неисправность
IDE_DRQ         equ #08                 ; данные можно брать
IDE_ERR         equ #01                 ; команда не удалась
IDE_WAIT        equ 16                  ; предел ожидания: столько раз по 65536 опросов
IDE_E_TIMEOUT   equ #F1                 ; коды ошибок: диск не ответил вовремя
IDE_E_REPLY     equ #F2                 ; ответил ошибкой
IDE_E_ABSENT    equ #D1                 ; диск не подключён (число — как ERR_NO_DEVICE, blk_serve.asm)
IDE_E_RANGE     equ #F3                 ; номер сектора больше 28 разрядов
IDE_SUM_START   equ #A55A               ; с чего начинается сумма сектора: не с нуля, чтобы сектор из
                                        ; нулей не сошёлся с потерянным (тоже из нулей)
SMUC_CONF       equ #FFBA               ; порт настройки SMUC: 1 — обычная работа, без сброса

; Порты по порядку полей IdePort… внизу файла
IdePortsNemo:
        dw #00F0,#FFD0,#00B0,#0090,#0070,#0050,#0010,#0011,0
IdePortsSmuc:
        dw #FFBE,#FEBE,#FDBE,#FCBE,#FBBE,#FABE,#F8BE,#D8BE,SMUC_CONF
IDE_PORTS_LEN   equ $-IdePortsSmuc

IdeSetPorts:                            ; HL — одна из таблиц выше
        ld de,IdePortCmd
        ld bc,IDE_PORTS_LEN
        ldir
        ret

; Включить: A — байт выбора диска (#E0 — ведущий, #F0 — ведомый: 1, LBA, 1, номер диска, 0000).
IdeInit:
        call IdeSelect
        jp IdeWaitReady

; Выбрать диск, не дожидаясь его: A — байт выбора диска.
IdeSelect:
        ld (IdeDrive),a
        ld bc,(IdePortConf)
        ld a,b
        or c
        jr z,.select                    ; у Nemo порта настройки нет
        ld a,1
        out (c),a
.select:
        ld bc,(IdePortDrive)
        ld a,(IdeDrive)
        out (c),a
        ret

; Подключён ли диск: A — байт выбора. Выход: A = 0 — что-то есть, иначе код IDE_E_ABSENT. На пустой шине
; читаются одни единицы (#FF), а за отсутствующего ведомого ведущий отвечает нулём. Без этой проверки
; каждый отсутствующий диск стоил бы пяти секунд ожидания.
        IFUSED IdeProbe
IdeProbe:
        call IdeSelect
        ld bc,(IdePortCmd)
        in a,(c)                        ; первое чтение — пауза: состояние верно через 0,4 мкс
        in a,(c)
        inc a
        jr z,.absent
        dec a
        jr z,.absent
        xor a
        ret
.absent:
        ld a,IDE_E_ABSENT
        ret
        ENDIF

; Прочитать сектор: DE:HL — номер, BC — куда.
IdeRead:
        call IdeSetup
        ret nz
        ld a,IDE_READ
IdeReadData:                            ; A — команда, после которой диск отдаёт 512 байтов
        call IdeCommand
        ret nz
        IFDEF IDE_SUM
        call IdeNear
        ld hl,(IdeDest)                 ; ни эта, ни следующая команда признаков не меняют
        ld de,IDE_SUM_START
        jr z,.near
        ; Слово данных и сумма: DE — сумма. Порт старшего байта — в запасном BC: менять BC каждый раз
        ; дольше. Обработчик прерывания запасные регистры не трогает.
        exx
        ld bc,(IdePortDataH)
        exx
        ld bc,(IdePortDataL)
        ld ixl,0                        ; 256 слов
.word:
        in a,(c)
        ld (hl),a
        inc hl
        add a,e
        ld e,a
        exx
        in a,(c)                        ; перенос из младшего байта суммы это чтение не портит
        exx
        ld (hl),a
        inc hl
        adc a,d
        ld d,a
        dec ixl
        jr nz,.word
        jr .sum
        ; Порты данных соседние (IdeNear): порт не грузится заново для каждого байта, а сдвигается на единицу, и переход на начало
        ; цикла — один на четыре слова. INC, DEC и IN перенос суммы не портят.
.near:
        ld bc,(IdePortDataL)
        ld ixl,256/4
.four:
        DUP 4
        in a,(c)                        ; младший байт
        ld (hl),a
        inc hl
        add a,e
        ld e,a
        inc c
        in a,(c)                        ; старший
        dec c
        ld (hl),a
        inc hl
        adc a,d
        ld d,a
        EDUP
        dec ixl
        jp nz,.four
.sum:
        ld hl,(SD_CRC_PTR)              ; сумма — туда же, куда drv_sd.asm кладёт CRC карты
        ld (hl),e
        inc hl
        ld (hl),d
        inc hl
        ld (SD_CRC_PTR),hl
        ELSE
        ld hl,(IdeDest)
        ld e,0                          ; 256 слов
.word:
        ld bc,(IdePortDataL)
        in a,(c)
        ld (hl),a
        inc hl
        ld bc,(IdePortDataH)
        in a,(c)
        ld (hl),a
        inc hl
        dec e
        jr nz,.word
        ENDIF
        xor a
        ret

; Рассказ диска о себе (512 байтов) — по адресу BC. IdeInit — раньше.
        IFUSED IdeIdentify
IdeIdentify:
        ld (IdeDest),bc
        ld a,(IdeDrive)
        call IdeSelect
        call IdeWaitReady
        ret nz
        ld a,IDE_IDENTIFY
        jp IdeReadData
        ENDIF

; Записать сектор: DE:HL — номер, BC — откуда. Выход: A = 0 — диск принял.
        IFUSED IdeWrite
IdeWrite:
        call IdeSetup
        ret nz
        ld a,IDE_WRITE
        call IdeCommand
        ret nz
        call IdeNear
        ld hl,(IdeDest)
        jr z,.near
        ld e,0                          ; 256 слов
.word:
        ld d,(hl)                       ; младший байт — в D, пойдёт вторым
        inc hl
        ld a,(hl)
        inc hl
        ld bc,(IdePortDataH)
        out (c),a
        ld bc,(IdePortDataL)
        out (c),d
        dec e
        jr nz,.word
        jp IdeFinish
        ; Порты данных соседние (IdeNear): вдвое быстрее — порт сдвигается на единицу, а не грузится заново для каждого байта.
.near:
        ld bc,(IdePortDataL)
        ld d,256/4
.four:
        DUP 4
        ld e,(hl)                       ; младший байт пойдёт вторым
        inc hl
        ld a,(hl)
        inc hl
        inc c                           ; порт старшего байта
        out (c),a
        dec c
        out (c),e                       ; с младшим слово уходит в диск
        EDUP
        dec d
        jp nz,.four
        jp IdeFinish
        ENDIF

; Прочитать сектор без суммы: DE:HL — номер, BC — куда. Выход: A = 0 — прочитан. Так агент ОС читает только что записанное: его сверяют
; целиком, и сумма там лишняя (blk_serve.asm, ServeStore).
        IFUSED IdeReadPlain
IdeReadPlain:
        call IdeSetup
        ret nz
        ld a,IDE_READ
        call IdeCommand
        ret nz
        call IdeNear
        ld hl,(IdeDest)
        jr z,.near
        ld e,0                          ; 256 слов
.word:
        ld bc,(IdePortDataL)
        in a,(c)
        ld (hl),a
        inc hl
        ld bc,(IdePortDataH)
        in a,(c)
        ld (hl),a
        inc hl
        dec e
        jr nz,.word
        xor a
        ret
.near:
        ld c,#10                        ; единственная соседняя пара — Nemo #10/#11
        ld e,256/8
.eight:
        DUP 8
        ; У Nemo, как в DIDENEMO WC, старший байт адреса порта не
        ; декодируется. INI сдвигает HL, уменьшение B не мешает.
        ini
        inc c
        ini
        dec c
        EDUP
        dec e
        jp nz,.eight
        xor a
        ret
        ENDIF

; Соседние ли порты данных: старший байт — в порте, который на единицу больше порта младшего. У Nemo так (#10 и #11), у SMUC — нет
; (#F8BE и #D8BE). Тогда порт можно не грузить из таблицы заново для каждого байта, а сдвигать командами INC C и DEC C: старший байт
; адреса порта при этом остаётся каким был. Выход: Z — соседние. Портит HL, DE.
        IFUSED IdeNear
IdeNear:
        ld hl,(IdePortDataL)
        inc hl
        ld de,(IdePortDataH)
        or a
        sbc hl,de
        ret
        ENDIF

; Дописать кэш диска: после этого записанное не пропадёт при выключении.
        IFUSED IdeFlush
IdeFlush:
        ld a,(IdeDrive)
        call IdeSelect
        call IdeWaitReady
        ret nz
        ld bc,(IdePortCmd)
        ld a,IDE_FLUSH
        out (c),a
        ENDIF
; Дождаться конца команды и проверить, что она удалась.
        IFUSED IdeFinish
IdeFinish:
        call IdeWaitReady
        ret nz
        in a,(c)                        ; BC — порт состояния (IdeWait)
        and IDE_ERR|IDE_DF
        ret z
        ld a,IDE_E_REPLY
        ret
        ENDIF

; Номер сектора DE:HL — в регистры диска, адрес буфера BC — запомнить. Выход: NZ, A — код ошибки.
IdeSetup:
        ld a,d
        and #F0
        ld a,IDE_E_RANGE
        ret nz                          ; номер длиннее 28 разрядов
        ld (IdeLba),hl
        ld (IdeLba+2),de
        ld (IdeDest),bc
        ld bc,(IdePortDrive)            ; диск и старшие 4 разряда номера — в одном регистре
        ld a,(IdeDrive)
        or d
        out (c),a
        call IdeWaitReady               ; готов к команде?
        ret nz
        ld bc,(IdePortCount)
        ld a,1                          ; секторов — один
        out (c),a
        ld hl,IdeLba
        ld bc,(IdePortSector)           ; разряды 0–7
        ld a,(hl)
        out (c),a
        inc hl
        ld bc,(IdePortCylL)             ; 8–15
        ld a,(hl)
        out (c),a
        inc hl
        ld bc,(IdePortCylH)             ; 16–23
        ld a,(hl)
        out (c),a
        xor a
        ret

; Дать команду A и дождаться, пока диск откроет передачу данных. Выход: NZ, A — код ошибки.
IdeCommand:
        ld bc,(IdePortCmd)
        out (c),a
        ld e,IDE_DRQ
        jr IdeWait

; Ждать, пока диск не занят и стоит разряд состояния E. Выход: Z, A = 0 — дождались;
; NZ, A — код ошибки.
IdeWaitReady:
        ld e,IDE_DRDY
IdeWait:
        ld bc,(IdePortCmd)
        ld d,IDE_WAIT
        ld hl,0
.poll:
        in a,(c)
        bit 7,a                         ; BSY: занят — остальному верить нельзя
        jr nz,.busy
        bit 0,a                         ; ERR
        jr nz,.error
        bit 5,a                         ; DF
        jr nz,.error
        and e
        jr nz,.done
.busy:
        dec hl
        ld a,h
        or l
        jr nz,.poll
        dec d
        jr nz,.poll
        ld a,IDE_E_TIMEOUT
        or a
        ret
.error:
        ld a,e                          ; ждём не данные, а готовность: ERR там — след прошлой
        cp IDE_DRDY                     ; команды, следующая его сбросит
        jr nz,.failed
        in a,(c)
        and e
        jr z,.busy
.done:
        xor a
        ret
.failed:
        ld a,IDE_E_REPLY
        or a
        ret

; Порты выбранного контроллера — в том же порядке, что в таблицах
IdePortCmd:     dw 0                    ; команда (запись) и состояние (чтение)
IdePortDrive:   dw 0                    ; диск и LBA 24–27
IdePortCylH:    dw 0                    ; LBA 16–23
IdePortCylL:    dw 0                    ; LBA 8–15
IdePortSector:  dw 0                    ; LBA 0–7
IdePortCount:   dw 0                    ; число секторов
IdePortDataL:   dw 0                    ; слово данных: младший байт
IdePortDataH:   dw 0                    ; старший
IdePortConf:    dw 0                    ; настройка контроллера (0 — нет такого порта)
        ASSERT $-IdePortCmd == IDE_PORTS_LEN
IdeDrive:       db 0
IdeLba:         ds 4
IdeDest:        dw 0
