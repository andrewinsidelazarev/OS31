; Расширение INFO для IDE. ATA-3 §7.31.4–6, команда #B0. Разрешены только два
; чтения PIO и запрос состояния. В частности, SMART не включаем и не запускаем тесты.
DoInfoExt:
        ld a,c
        cp 2
        jp nz,DoInfo                    ; прежний INFO сам проверяет, что BC = 1
DoSmart:
        ld a,b                          ; C = 2, длина должна быть ровно два байта
        or a
        ld a,ERR_ORDER
        ret nz
        ld e,(hl)                       ; устройство
        inc hl
        ld d,(hl)                       ; Features
        ; INFO FF FF — снимок состояния READ в самом агенте. Без доступа
        ; к IDE и без новой пробы DMA. Возвращаем Master, затем Slave.
        ld a,d
        and e
        inc a
        jr nz,.smart
        ld hl,(OsNemoMode)
        ld (AnsData),hl
        ld hl,AnsData+2
        jp DoInfo.done
.smart:
        ld a,d
        cp #DA                          ; RETURN STATUS
        jr z,.device
        and #FE                         ; READ DATA (#D0) или READ THRESHOLDS (#D1)
        cp #D0
        ld a,ERR_ORDER
        ret nz
.device:
        ld a,e
        dec a
        cp 5                            ; только 1, 2 (Nemo) и 4, 5 (SMUC)
        jp nc,DevNone
        cp 2
        jp z,DevNone
        ld a,e
        push de
        call BLK_OPEN
        or a
        jr nz,.ready
        ld bc,AnsData
        ld de,#00C2                     ; IdeSetup выставит Cylinder High = #C2,
        ld hl,#4F00                     ; Cylinder Low = #4F, Sector = 0, Count = 1
        call IdeSetup
.ready:
        pop de
        jp nz,BLK_FAILED
        ld a,(DevKind)
        cp DEV_NEMO
        ld bc,#FF30                     ; Features у Nemo
        jr z,.feature
        ld bc,#F9BE                     ; у SMUC
.feature:
        ld a,d
        out (c),a
        cp #DA
        ld a,#B0
        jr z,.status
        call IdeCommand                 ; дождаться DRQ и забрать ровно 256 слов
        jp nz,BLK_FAILED
        ld hl,AnsData
        ld e,0
        call IdeReadPlain.word          ; оба порта из таблицы, без DMA и суммы
        call .finish
        ld hl,AnsData+512
        jp DoInfo.done
.status:
        ld bc,(IdePortCmd)
        out (c),a                       ; у RETURN STATUS нет передачи данных
        call .finish
        jp nz,BLK_FAILED
        ld bc,(IdePortCylL)
        in l,(c)
        ld bc,(IdePortCylH)
        in h,(c)
        ld (AnsData),hl
        ld de,#C24F                     ; порог не превышен
        or a
        sbc hl,de
        jr z,.ok
        ld de,#C24F-#2CF4               ; либо порог превышен
        add hl,de
        ld a,h
        or l
        jr nz,.bad
.ok:
        ld hl,AnsData+2
        jp DoInfo.done
.finish:
        call IdeFinish
        ret nz
        in a,(c)
        and IDE_DRQ                     ; диск не должен ждать ещё одной передачи
        ret z
.bad:
        ld a,IDE_E_REPLY
        jp BLK_FAILED
