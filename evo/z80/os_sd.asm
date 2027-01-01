; Карта Evo для READ и STORE. Буфер BLK_BUF в окне #C000 подключён, ReqCount
; проверен вызывающим. Z80 обращается к данным только через DMA: после приёма
; из ESP и перед возвратом в ESP вытеснять кэш не нужно. Прерывания разрешены.
; Возврат: A=0 — готово, иначе код SD_* для BLK_FAILED (включить карту заново).

OS_SD_WRITE_MULTI:
        ld a,25
        call OsSdStart
        ret nz
.block:
        ld a,(OsSdCmd)
        cp 25
        ld a,#FC                        ; блок серии CMD25
        jr z,.send
        ld a,#FE                        ; одиночный CMD24
.send:
        ld bc,SD_DATA
        out (c),a
        ld bc,TS_DMASADDRL+#100
        ld d,TS_DMA_RAM_SPI
        call OsSdDma
        jp c,SD_FAILED
        ld bc,SD_DATA
        ld a,#FF                        ; два байта CRC, как в SD_WRITE, проверка — чтением обратно
        out (c),a
        out (c),a
        call SD_WAIT_TOKEN
        jr c,.refused
        and #1F                         ; три старших бита ответа произвольны
        cp 5
        ld a,SD_ERROR_REPLY
        jr nz,.refused
        call OsSdReady                  ; карту нельзя торопить даже между блоками
        jp c,SD_FAILED
        ld a,(OsSdCmd)
        cp 25
        jr nz,.status
        ld a,(ReadLeft)
        or a
        jr nz,.block
        call OsSdEndWrite
        jp c,SD_FAILED
.status:
        ; Только R2 (CMD13) подтверждает, что программирование прошло успешно.
        ld a,13
        ld de,0
        ld hl,0
        call SD_COMMAND
        jp c,SD_FAILED
        ld e,a
        in a,(c)
        or e
        jp nz,SD_BAD_REPLY
        ld a,(ReadLeft)
        or a
        jp z,SD_SUCCESS
        call OsSdCommand                ; следующий одиночный CMD24
        ret nz
        jr .block
.refused:
        ; Дождаться конца busy и остановить серию. После отказа некоторые
        ; карты требуют ещё и CMD12. На любом исходе вернуть исходную ошибку.
        push af
        call OsSdReady
        jr c,.failed
        ld a,(OsSdCmd)
        cp 25
        jr nz,.failed
        call OsSdEndWrite
        call nc,OsSdStop
.failed:
        pop af
        jp SD_FAILED

OsSdEndWrite:
        ld bc,SD_DATA
        ld a,#FD
        out (c),a
        in a,(c)                        ; ответ на #FD ещё в регистре #57
OsSdReady:
        in a,(c)                        ; первый байт после #FD или ответа может быть #FF до busy
        ld d,8                          ; около 2 с на 14 МГц, в том числе на запись flash после #FD
.wait:
        call SD_WAIT_READY
        ret nc
        dec d
        jr nz,.wait
        ret                             ; CF=1, A=SD_ERROR_TIMEOUT

OS_SD_READ_MULTI:
        ; Только READ возвращает CRC16, по два байта за секторами.
        ld a,(ReqCount)
        add a,a
        add a,high BLK_BUF
        jr OsSdRead
OS_SD_READ_BACK:
        ; В STORE_SD вся страница может быть занята данными. Прочитанное
        ; сверяется побайтно в ESP, два байта CRC лишь забираем из порта.
        xor a
OsSdRead:
        ld h,a
        ld l,0
        ld (SD_CRC_PTR),hl
        ld a,18
        call OsSdStart
        ret nz
.block:
        call SD_WAIT_TOKEN
        jr c,.refused
        cp #FE
        ld a,SD_ERROR_REPLY
        jr nz,.refused
        ; IN, прочитавший #FE, уже заказал первый байт. Его возьмёт DMA.
        ld bc,TS_DMADADDRL+#100
        ld d,TS_DMA_SPI_RAM
        call OsSdDma
        jp c,SD_FAILED
        ld bc,SD_DATA
        in d,(c)                        ; как в SD_READ, CRC карты проверяет ESP
        in e,(c)
        ld hl,(SD_CRC_PTR)
        ld a,h
        or a
        jr z,.next
        ld (hl),d
        inc hl
        ld (hl),e
        inc hl
        ld (SD_CRC_PTR),hl
.next:
        ld a,(ReadLeft)
        or a
        jr z,.end
        ld a,(OsSdCmd)
        cp 18
        jr z,.block
        call OsSdCommand                ; следующий одиночный CMD17
        ret nz
        jr .block
.end:
        xor a
.refused:
        ld e,a
        ld a,(OsSdCmd)
        cp 18
        ld a,e
        jp nz,SD_FAILED                 ; CMD17 не требует остановки
        push af
        call OsSdStop                   ; и после ошибки в потоке
        ld e,a
        pop af
        or a
        jp nz,SD_FAILED
        ld a,e
        jp SD_FAILED                    ; успех, только если CMD12 тоже удалась

; CMD12 внутри потока: не снимать выбор карты и не ждать #FF перед командой.
OsSdStop:
        ld bc,SD_DATA
        ld a,#40+12
        out (c),a
        xor a
        DUP 4
        out (c),a
        EDUP
        ld a,#61                        ; CRC7 команды
        out (c),a
        in a,(c)                        ; байт, принятый во время CRC
        in a,(c)                        ; обязательный пропуск одного байта (stuff)
        ld d,16
.response:
        in a,(c)
        bit 7,a
        jr z,.answer
        dec d
        jr nz,.response
        ld a,SD_ERROR_TIMEOUT
        ret
.answer:
        ld e,a
        call OsSdReady                  ; R1b: ждать конца busy и при ответе с ошибкой
        ret c
        ld a,e
        or a
        ret z
        ld a,SD_ERROR_REPLY
        ret

; Адреса и счётчики — те же, что у обычных приказов blk_serve.asm.
OsSdStart:
        ld (OsSdCmd),a
        ld bc,TS_DMACTR
        call OsSdWaitDma
        ret c                           ; шину не трогать
        ; В серии длина, страница и выравнивание неизменны. Все секторы
        ; внутри BUF_PAGE, младший байт адреса всегда 0. Прерывания не
        ; пользуются DMA. Старший байт задаём явно перед каждым запуском.
        ASSERT BLK_BUF == #C000
        ld b,high TS_DMALEN
        ld a,255                        ; 256 слов в блоке
        out (c),a
        ld b,high TS_DMANUM
        xor a                           ; один блок
        out (c),a
        ld a,(OsSdCmd)
        cp 25
        ld b,high TS_DMASADDRL
        jr z,.address
        ld b,high TS_DMADADDRL
.address:
        xor a
        out (c),a
        inc b
        inc b
        ld a,BUF_PAGE
        out (c),a
        ld hl,BLK_BUF
        ld (ReadDest),hl
        ld a,(ReqCount)
        ld (ReadLeft),a
        ld hl,(ReqLba)
        ld de,(ReqLba+2)
        ld (CurLba),hl
        ld (CurLba+2),de
        ; Сначала проверить конец: нельзя начать серию, переходящую через
        ; границу адреса карты (байтового у SDSC, блочного у SDHC).
        ld a,(ReqCount)
        dec a
        jr z,.single
        ld c,a
        ld b,0
        add hl,bc
        jr nc,.check
        inc de
        ld a,d
        or e
        ld a,SD_ERROR_RANGE
        jr z,.range
.check:
        call SD_ADDRESS
        jr nc,OsSdCommand
.range:
        or a
        ret
.single:
        ld hl,OsSdCmd
        dec (hl)                        ; CMD25 → CMD24, CMD18 → CMD17
OsSdCommand:
        ld hl,(CurLba)
        ld de,(CurLba+2)
        call SD_ADDRESS
        jr c,OsSdStart.range
        ld a,(OsSdCmd)
        call SD_COMMAND
        jp c,SD_FAILED
        or a
        ret z
        cp 4                            ; только R1 «не знаю команды», до первого блока
        jp nz,SD_BAD_REPLY
        ld a,(OsSdCmd)
        cp 25
        jr z,OsSdStart.single
        cp 18
        jr z,OsSdStart.single
        jp SD_BAD_REPLY
OsSdCmd: db 0

; Один сектор. BC — порт старшего байта адреса, D — направление.
; До возврата шина SPI снова должна принадлежать Z80.
OsSdDma:
        ld a,(ReadDest+1)
        and #3F
        out (c),a
        ld b,high TS_DMACTR
        out (c),d
        ; Пока идёт обмен, продвинуть буфер, LBA и счётчик. При ошибке DMA
        ; прерываем весь приказ, эти три значения больше не используются.
        call NextSector
        ld hl,ReadLeft
        dec (hl)
OsSdWaitDma:
        ld hl,0
.wait:
        in a,(c)
        rlca
        ret nc
        dec hl
        ld a,h
        or l
        jr nz,.wait
        ld a,SD_ERROR_TIMEOUT
        or a                            ; при входе в OsSdStart нужен ещё и NZ
        scf
        ret
