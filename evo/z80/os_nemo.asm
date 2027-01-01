; Только ServeRead, с буфером в BUF_PAGE и разрешёнными прерываниями.
; Формат загрузки, FETCH, проверка записанного, IDENTIFY и SMUC прежние.
; У каждого из двух дисков Nemo своя проба. В первой порции читаем тот же
; сектор портами и через DMA, сверяем все байты. При несовпадении весь
; сеанс продолжаем портами. Буфер сравнения лежит над секторами и суммами.
NEMO_CHECK      equ BLK_BUF+#2000
        ASSERT BLK_MAX*514 <= #2000
OsMedia:        db 0
OsNemoMode:     db 0,0                  ; INFO FF FF: 0 — нет пробы, бит 1 — серия, бит 7 — порты
OsReadSector:
        ld a,(DevKind)
        cp DEV_NEMO
        jp nz,BLK_READ
        ld a,(IdeDrive)
        and #10
        ld ix,OsNemoMode
        jr z,.drive
        inc ix
.drive:
        ld a,(OsMedia)
        cpl
        and (ix)
        jp m,BLK_READ                  ; бит 7 в режиме, но не в запросе: точно через порты
.mode:
        bit 0,(ix)
        jr z,.probe
        ; После пробы или после ошибки заново задаём диск и адрес.
        ; Между секторами одной команды ждём только следующего DRQ.
        ld a,(ReadLeft)
        ld hl,ReqCount
        cp (hl)
        jr z,.read
        bit 1,(ix)
        jr z,.read
        ld e,IDE_DRQ
        call IdeWait
        ret nz
        jr .dma
.probe:
        call OsIdeAvailable
        jr nz,.drive
        ld bc,NEMO_CHECK
        call IdeReadPlain
        ret nz
        ld a,(NEMO_CHECK)               ; даже нулевой сектор должен перезаписать буфер
        cpl
        ld hl,(ReadDest)
        ld (hl),a
.read:
        ld bc,TS_DMACTR
        call OsSdWaitDma
        jp c,OsIdeBusy
        ld hl,(CurLba)
        ld de,(CurLba+2)
        call IdeSetup                   ; IdeDest для DMA не используется
        ret nz
        bit 0,(ix)
        jr z,.one
        set 1,(ix)
        ld bc,(IdePortCount)
        ld a,(ReadLeft)
        out (c),a
.one:
        ld a,IDE_READ
        call IdeCommand
        ret nz
.dma:
        bit 7,(ix)
        jr z,.transfer
        ld hl,(ReadDest)
        call IdeReadPlain.near          ; резервный быстрый путь без DMA
        jr .finish
.transfer:
        ; DIDENEMO.READS в WC задаёт страницу, адрес, число блоков и длину.
        ld bc,TS_DMADADDRL+#200
        ld a,BUF_PAGE
        out (c),a
        dec b
        ld a,(ReadDest+1)
        and #3F
        out (c),a
        dec b
        xor a
        out (c),a
        ld b,high TS_DMANUM
        out (c),a
        ld b,high TS_DMALEN
        dec a                           ; 256 слов
        out (c),a
        ld b,high TS_DMACTR
        ld a,#43                        ; IDE → RAM, OPT как в DIDENEMO WC
        out (c),a
        call OsSdWaitDma
        jp c,OsIdeTransfer
.finish:
        call IdeFinish
        ret nz
        bit 0,(ix)
        jr z,.last
        ld a,(ReadLeft)
        dec a
        jr nz,.more
.last:
        call OsIdeEnd
        jr c,.ports
        ret nz
        bit 0,(ix)
        jr nz,.next
        call SpiLink_Sweep
        ld hl,(ReadDest)
        ld de,NEMO_CHECK
        ld bc,512
.check:
        ld a,(de)
        cp (hl)
        jr nz,.fallback
        inc de
        inc hl
        dec bc
        ld a,b
        or c
        jr nz,.check
        set 0,(ix)
        jr .next
.fallback:
        ld a,#81                        ; пробные данные DMA отличаются от PIO
.ports:
        ld (ix),a
        ld hl,(CurLba)
        ld de,(CurLba+2)
        ld bc,(ReadDest)
        jp BLK_READ
.next:
        ld a,(ReadLeft)
        dec a
        jr z,.batch
.more:
        xor a
        ret
.batch:
        ld a,(OsMedia)
        rlca
        jr c,.more                     ; плеер получает ровно N × 512 байтов
        ; Музыка Z80 на каждом тике временно заменяет страницу #C000.
        ; Для неё оставляем обычный стек. Включить проигрывание может
        ; только главный цикл агента, уже после завершения READ.
        ld a,(SndState)
        cp SND_PLAY
        jr z,.sums
        ; DMA делает вторую, расходуемую копию в верхней половине.
        ; POP читает по слову. Разрешённый INT пишет только ниже SP,
        ; в уже обработанные байты либо в зазор вслед за суммами.
        ASSERT BLK_MAX*514+8 <= #2000
        ld bc,TS_DMASADDRL
        xor a
        out (c),a
        inc b
        out (c),a
        inc b
        ld a,BUF_PAGE
        out (c),a
        inc b
        xor a
        out (c),a
        inc b
        ld a,#20
        out (c),a
        inc b
        ld a,BUF_PAGE
        out (c),a
        ld b,high TS_DMALEN
        ld a,255
        out (c),a
        ld b,high TS_DMANUM
        ld a,(ReqCount)
        dec a
        out (c),a
        ld b,high TS_DMACTR
        ld a,TS_DMA_RAM_RAM
        out (c),a
        call OsSdWaitDma
        jp c,OsIdeCopy
        call SpiLink_Sweep
        ld (.restore+1),sp
        ld sp,NEMO_CHECK
        ld a,(ReqCount)
        ld c,a
.fast:
        ld hl,IDE_SUM_START
        ld b,64
.words:
        DUP 4
        pop de
        add hl,de
        EDUP
        djnz .words
        ex de,hl
        ld hl,(SD_CRC_PTR)
        ld (hl),e
        inc hl
        ld (hl),d
        inc hl
        ld (SD_CRC_PTR),hl
        dec c
        jr nz,.fast
.restore:
        ld sp,0
        xor a
        ret
.sums:
        ; DMA обходит кэш. Вытесняем один раз на всю порцию. Сумма 256
        ; слов LE та же, что у IdeRead. Стек и прерывания не трогаем.
        call SpiLink_Sweep
        ld hl,BLK_BUF
        ld a,(ReqCount)
        ld c,a
.sector:
        ld de,IDE_SUM_START
        ld b,0
.chunk:
        ld a,(hl)
        inc l                           ; чётный адрес, перехода на следующую страницу нет
        add a,e
        ld e,a
        ld a,(hl)
        inc hl
        adc a,d
        ld d,a
        djnz .chunk
        push hl
        ld hl,(SD_CRC_PTR)
        ld (hl),e
        inc hl
        ld (hl),d
        inc hl
        ld (SD_CRC_PTR),hl
        pop hl
        dec c
        jr nz,.sector
        xor a
        ret
