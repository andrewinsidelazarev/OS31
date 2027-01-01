; Страницы кэша ОС. RAM_READ и RAM_WRITE принимают целую страницу, ни один
; из этих приказов не открывает диск. Формат [номер][FE][стр][00][00][A7][32].
; Обмен повторяет заголовок STORE_SD, чтобы обе стороны сверяли адрес и номер.
        INCLUDE "ram_map.inc"
        ASSERT RAM_POOL_FIRST > 5 && RAM_POOL_FIRST <= RAM_POOL_LAST && RAM_POOL_LAST <= #FF
        ASSERT RAM_POOL_LAST < OWN_FIRST || RAM_POOL_FIRST > OWN_LAST
        ASSERT BLK_BUF == #C000 && STORE_SD_MAX == 32

; После начала загрузки чужой программы даже неудачный запуск мог изменить
; страницы пула. Повторный HELLO запрет не снимает. Ноль — только при загрузке OS.SPG.
RamClosed:      db 0
RamSeal:
        ld hl,RamClosed
        ld (hl),1
        ret

RamRequest:
        ld (StoreCommand),a
        xor a
        ld (LastSeq),a
        ld (AliveMiss),a
        ld hl,(ProtoRxLen)
        ld a,h
        or l
        ret z                           ; нет даже номера для ответа
        ld a,(ProtoBuf)
        or a
        ret z                           ; номер 0 недопустим
        ld (ReqSeq),a
        ld de,7
        sbc hl,de                       ; CF=0 после OR
        jr nz,.bad
        ld a,(RamClosed)
        or a
        jr nz,.bad
        ld hl,ProtoBuf+1
        ld de,ReqDev
        ld bc,6
        ldir
        ld a,(ReqDev)
        cp #FE
        jr nz,.bad
        ld a,(ReqLba)
        sub RAM_POOL_FIRST
        cp RAM_POOL_LAST-RAM_POOL_FIRST+1
        jr nc,.bad
        ld hl,(ReqLba+1)
        ld a,h
        or l
        jr nz,.bad
        ld a,(ReqLba+3)
        cp #A7
        jr nz,.bad
        ld a,(ReqCount)
        cp STORE_SD_MAX
        jr nz,.bad
        ld a,(MediaOk)
        or a
        ld a,ERR_NO_MEDIA
        jp z,ServeStore.done
        ld a,(StoreCommand)
        cp E_RAM_WRITE
        jr z,.write
        ; READ: BLK_DATA, 16 КиБ без секторных CRC. DMA берёт номер из SpgPage3.
        ld a,(ReqLba)
        ld (SpgPage3),a
        ld bc,PAGE3
        out (c),a
        call ServeStore.send
        jp MapBuf
.bad:
        ld a,ERR_ORDER
        jp ServeStore.done
.write:
        ; WRITE: не трогать прежнюю страницу до полного эха и LINK_S_PUT_OK.
        ; При неудаче испорчен только общий рабочий буфер, ответ D4.
        call MapBuf
        call StoreFetch
        jr c,.lost
        ; Подтверждено. DMA из BUF_PAGE в выбранную страницу, 32 × 512 байт.
        ld bc,TS_DMASADDRL
        ld a,BUF_PAGE
        call .address
        inc b
        ld a,(ReqLba)
        call .address
        ld b,high TS_DMALEN
        ld a,255
        out (c),a
        ld b,high TS_DMANUM
        ld a,31
        out (c),a
        ld b,high TS_DMACTR
        ld a,TS_DMA_RAM_RAM
        out (c),a
.wait:
        in a,(c)
        rla
        jr c,.wait
        call SpiLink_Sweep              ; перед чтением с Z80 вытеснить прежние данные
        xor a
        jp ServeStore.done              ; только теперь можно ответить DONE 00
.lost:
        call SpiLink_Sweep
        ld a,ERR_PULL
        jp ServeStore.done
.address:                               ; начало страницы A, B переходит на третий регистр
        ld l,0
        out (c),l
        inc b
        out (c),l
        inc b
        out (c),a
        ret
