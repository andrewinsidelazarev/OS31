; STORE_SD и STORE_NEMO: ESP выставляет сразу всю порцию, от 1 до 32 секторов (у 0.8 — до 16). До записи на диск она
; получает обратно каждый байт из того же буфера DMA. Только явное подтверждение даёт
; право писать. Вторую проверку — содержимого самой карты — делает ServeStore.
StoreCommand:   db 0
StoreTries:     db 0
STORE_SD_MAX    equ 32
        ASSERT STORE_SD_MAX*512 == #4000
LINK_F_STORE_SD equ #40

StoreFetch:
        ld a,3
        ld (StoreTries),a
        ld a,(ReqCount)
        call .ask
        ret c
        cp LINK_S_BULK
        jr nz,.bad
.take:
        ld hl,BLK_BUF
        ld (SpiBulkBuf),hl
        ld bc,TS_DMADADDRL
        ld a,SPI_CMD_RDDMA
        call .open
        in a,(ZIFI_SPI_DATA)            ; первый байт данных — в регистре SPI к началу DMA
        ld a,TS_DMA_SPI_RAM
        call SpiLink_BulkRun
        ld a,SPI_CMD_RD_DONE
        call SpiLink_BulkDone
        ld bc,TS_DMASADDRL
        ld a,SPI_CMD_WRDMA
        call .open
        ld a,TS_DMA_RAM_SPI
        call SpiLink_BulkRun
        ld a,SPI_CMD_WR_DONE
        call SpiLink_BulkDone
        xor a                           ; число 0: совпала ли обратная посылка?
        call .ask
        ret c
        cp LINK_S_PUT_OK
        ret z                           ; CF=0
        cp LINK_S_BULK|LINK_S_ECHO_BAD
        jr nz,.bad
        ld hl,StoreTries
        dec (hl)
        jr nz,.take
.bad:
        scf
        ret
.open:
        call SpiLink_BulkOpen
        ld a,(ReqCount)
        dec a
        ld bc,TS_DMANUM
        out (c),a
        ret
.ask:
        ; Повторяем не только номер, но и устройство с LBA. Ошибка в адресе или
        ; просроченный приказ должны остановить запись до обращения к карте.
        ld hl,ReqSeq
        ld de,SpiTxBuf
        ld bc,6
        ldir
        ld (de),a
        ld a,7
        ld (SpiTxLen),a
        ld a,LINK_F_STORE_SD
        call SpiLink_Send
        ret c
        ld hl,SpiMore
        res 1,(hl)                      ; это порция секторов, не блок потока кадров
        ld a,(SpiRsp)
        and #7E                         ; без «есть ещё» и «есть DMA в сторону ESP»
        ret
