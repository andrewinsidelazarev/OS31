; Порции DMA в ESP и ожидание её ответа — общая часть программ Z80, которые служат ESP: резидента
; коммандера (Commander/z80/cmd_res.asm) и агента ОС OS.SPG (evo/z80/os.asm). До
; 22.12.2026 этот код лежал в cmd_res.asm; на плате проверен им (19–20.12.2026).
;
; Обычный кадр идёт через Z80 по байту. Порцию несёт DMA TS-Conf прямо из памяти одной передачей:
; до 8 КБ, у STORE_SD с OS.SPG 0.9 — до 16 КБ. Собирать с ключом ZIFI_SPI_DMA (zifi_spi.asm).
; Буфер порции — BLK_BUF в окне #C000.

HELLO_F_MEDIA   equ #01                 ; возможности: порции DMA в ESP есть
LINK_F_MEDIA    equ #10                 ; флаг обмена SPI: управляющий запрос порции DMA
FAST_PUT_TRIES  equ 3                   ; столько раз порция может не сойтись
FAST_WAIT_TRIES equ 64                  ; столько пауз по ~0,1 с ждать места в очереди ESP

; Есть ли порции DMA в сторону ESP: прошивка принимает блоки DMA от Z80 (SpiPutCan — из ответа на
; начало сеанса) и версия канала SPI — 3 и выше (с неё порции берут и приложения: link_media).
; Версия — байт 62 общего буфера, за признаком #D7 в байте 61. Выход: MediaOk = 1 — есть.
MediaProbe:
        xor a
        ld (MediaOk),a
        ld a,(SpiPutCan)
        or a
        ret z
        ld b,LINK_STATE_ADDR
        call SpiLink_OpenRead           ; A — байт 60 (состояние), дальше — 61, 62
        in a,(c)
        cp #D7
        jp nz,SpiLink_Close
        in a,(c)
        call SpiLink_Close
        cp 3
        ret c
        ld a,HELLO_F_MEDIA
        ld (MediaOk),a
        ret

; Порция BLK_BUF (FastBytes байтов) — в ESP одной передачей DMA. Управление — FastCtl, 8 байтов:
; [команда][длина LE16][5 своих]. Порядок — как у запускателя приложений (ESP App SPG,
; Data_FastSend): запрос с флагом LINK_F_MEDIA; ESP открыла приём — блоки DMA «ОЗУ → SPI»;
; запрос «записан» — ESP сверяет и кладёт порцию в очередь. Не сошлось — порция цела в буфере,
; послать снова. Выход: CF=1 — ESP не открыла приём или трижды не приняла порцию.
FastSend:
        ld hl,BLK_BUF
        ld (SpiBulkBuf),hl              ; откуда DMA берёт порцию (страница — SpgPage3)
        ld hl,(FastBytes)               ; блоков по 512 = (порция − 1) / 512 + 1
        dec hl
        ld a,h
        srl a
        inc a
        ld (FastBlocks),a
        ld a,FAST_PUT_TRIES
        ld (FastTries),a
        ld hl,FAST_WAIT_TRIES
        ld (FastWait),hl
.ask:
        ; Управление кладётся заново каждый раз: запрос «записан» (без данных) кладёт свою
        ; контрольную сумму в начало SpiTxBuf.
        ld hl,FastCtl
        ld de,SpiTxBuf
        ld bc,8
        ldir
        ld a,8
        ld (SpiTxLen),a                 ; в обмене — только байты управления
        ld hl,SpiRsp+3
        ld (SpiDest),hl                 ; данных в ответ не будет
        xor a
        ld (SpiRoom),a
        ld a,LINK_F_MEDIA
        call SpiLink_Turn
        ret c
        ld a,(SpiRsp)
        and LINK_S_PUT_READY
        jr nz,.ready
        ; Места на порцию в очереди ESP нет (прежняя ещё в ней): подождать, спросить снова.
        ld hl,(FastWait)
        dec hl
        ld (FastWait),hl
        ld a,h
        or l
        scf
        ret z
        call Pause
        jr .ask
.ready:
        ld bc,TS_DMASADDRL
        ld a,SPI_CMD_WRDMA
        call SpiLink_BulkOpen           ; адрес порции — в DMA, начало записи в ESP
        ld a,(FastBlocks)
        dec a
        ld bc,TS_DMANUM
        out (c),a                       ; блоков минус один
        ld a,TS_DMA_RAM_SPI
        call SpiLink_BulkRun
        ld a,SPI_CMD_WR_DONE
        call SpiLink_BulkDone
        ld a,LINK_F_PUT_DONE            ; «записан»: ESP кладёт порцию в очередь
        call SpiLink_Send
        ret c
        ld a,(SpiRsp)
        and LINK_S_PUT_OK
        ret nz                          ; принята; CF=0
        ld hl,FastTries                 ; не сошлась — та же порция ещё раз
        dec (hl)
        jr nz,.ask
        scf
        ret

; Пауза около 0,1 с (65536 витков по 26 тактов на 14 МГц).
Pause:
        ld hl,0
.loop:
        dec hl
        ld a,h
        or l
        jr nz,.loop
        ret

; --- ожидание ответа -------------------------------------------------------------------------
; Ждать ответ A не дольше B × 65535 опросов. Выход: CF=0 — пришёл (ProtoBuf).
WaitLong:
        ld (WaitResp),a
.loop:
        push bc
        ld a,(WaitResp)
        ld de,#FFFF
        call Proto_WaitCmd
        pop bc
        ret nc
        djnz .loop
        scf
        ret

WaitResp:       db 0
MediaOk:        db 0                    ; 1 — прошивка берёт порции DMA
FastCtl:        ds 8                    ; управление порции: [команда][длина LE16][5 своих]
FastBytes:      dw 0
FastBlocks:     db 0
FastTries:      db 0
FastWait:       dw 0
