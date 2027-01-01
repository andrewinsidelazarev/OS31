; STORE_NEMO. Номер диска и диапазон проверяем до обмена по SPI.
; К этому моменту ServeStore уже отверг нулевое число секторов.
OsNemoRange:
        ld a,(ReqDev)
        dec a
        cp 2                            ; только Nemo Master (1) и Slave (2)
        jr nc,.bad
        ld a,(ReqCount)
        cp STORE_SD_MAX+1
        jr nc,.bad
        dec a
        ld c,a
        ld b,0
        ld hl,(ReqLba)
        add hl,bc
        ld hl,(ReqLba+2)
        jr nc,.check
        inc hl
        ld a,h
        or l
        jr z,.bad                       ; переполнение даже 32-разрядного адреса
.check:
        ld a,h
        and #F0                         ; последний LBA должен помещаться в 28 бит
        ret
.bad:
        or 1
        ret

; Сначала весь диапазон записывается одной WRITE SECTORS, затем отдельная
; READ SECTORS перезаписывает весь буфер. В ESP уходит только прочитанное.
; Даже если обычное чтение уже работает через DMA, здесь каждый байт берём
; портами. Это исключает сверку исходного буфера с самим собой при сбое DMA.
; Выход CF=1 только ДО начала операции, если раньше уже был отказ серии
; на этом диске. Повтор после ошибки разрешает служба диска на ESP, только
; после проверки носителя. Отдельные флаги для Master и Slave.
OsNemoSingle:   db 0,0
OsNemoStore:
        ld ix,OsNemoSingle
        ld a,(ReqDev)
        dec a
        jr z,.drive
        inc ix
.drive:
        bit 0,(ix)
        scf
        ret nz
        ld a,IDE_WRITE
        call OsNemoSeries
        or a
        jr nz,.failed
        ld a,IDE_READ
        call OsNemoSeries
        or a
        ret z
.failed:
        set 0,(ix)
        ret

OsNemoCmd:      db 0
OsNemoSeries:
        ld (OsNemoCmd),a
        ld hl,(ReqLba)
        ld de,(ReqLba+2)
        ld bc,BLK_BUF
        call IdeSetup
        ret nz
        ld bc,(IdePortCount)
        ld a,(ReqCount)
        out (c),a
        ld (ReadLeft),a
        ld a,(OsNemoCmd)
        call IdeCommand                 ; первый DRQ
        ret nz
        ld hl,BLK_BUF
.sector:
        ; У Nemo старший байт номера порта не участвует в выборе.
        ; B = 0 означает 256 слов. OUTI/INI двигают HL и уменьшают B.
        ; INC L после младшего байта безопасен: адрес слова всегда чётный.
        ; Между словами стек и разрешение прерываний не меняются.
        ld bc,#0011
        ld a,(OsNemoCmd)
        cp IDE_READ
        jr z,.read
.write:
        DUP 8
        ld a,(hl)
        inc l
        outi                            ; старший байт в защёлку #11
        out (#10),a                     ; младший завершает слово, Z от OUTI
        EDUP
        jp nz,.write
        jr .next
.read:
        DUP 8
        in a,(#10)                      ; младший байт защёлкивает старший
        ld (hl),a
        inc l
        ini
        EDUP
        jp nz,.read
.next:
        ld a,(ReadLeft)
        dec a
        jr z,.finish
        ld (ReadLeft),a
        push hl
        ld e,IDE_DRQ
        call IdeWait                    ; пока BSY=1, остальные биты не определены
        pop hl
        ret nz                          ; ERR, DF или тайм-аут
        jp .sector
.finish:
        ; Только после последнего слова команды обязаны исчезнуть и BSY,
        ; и DRQ. Ни при каких ошибках не выдаём данные за подтверждение.
        ld bc,(IdePortCmd)
        ld d,IDE_WAIT
        ld hl,0
.poll:
        in a,(c)
        bit 7,a
        jr nz,.busy
        and IDE_DRDY|IDE_DRQ|IDE_DF|IDE_ERR
        cp IDE_DRDY
        jr z,.ok
        and IDE_DF|IDE_ERR
        jr nz,.error
.busy:
        dec hl
        ld a,h
        or l
        jr nz,.poll
        dec d
        jr nz,.poll
        ld a,IDE_E_TIMEOUT
        ret
.error:
        ld a,IDE_E_REPLY
        ret
.ok:
        xor a
        ret
