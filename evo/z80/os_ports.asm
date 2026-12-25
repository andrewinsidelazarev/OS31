; Порты Evo по приказу ESP — для агента ОС (os.asm): часы и NVRAM, сценарии портов.
;
; ЧАСЫ И NVRAM — ячейки одной микросхемы (Mr. Gluk; у ZX Evolution её роль играет AVR). Агент только читает и
; пишет ячейки. Что в них — время в BCD, настройки TS-BIOS, их сумма — знает ESP (evo/PROTOCOL.md).
; Порты часов после каждой ячейки закрываются; для клавиатуры их снова открывает InputPoll.

; CELLS_GET: [ячейка]… → их значения.
DoCellsGet:
        ld a,b
        or c
        jp z,OrderBad
.next:
        push bc
        ld a,(hl)
        inc hl
        call NvRead                     ; bootdev.asm
        call AnsPut
        pop bc
        jp c,OrderBad                   ; больше 512 — в ответ не влезает
        dec bc
        ld a,b
        or c
        jr nz,.next
        ret                             ; A = 0

; CELLS_SET: пары [ячейка][значение]….
DoCellsSet:
        ld a,b
        or c
        jp z,OrderBad
        bit 0,c
        jp nz,OrderBad                  ; пары — значит, чётное число
.next:
        push bc
        ld a,(hl)
        inc hl
        ld d,(hl)
        inc hl
        call NvWrite
        pop bc
        dec bc
        dec bc
        ld a,b
        or c
        jr nz,.next
        ret

; --- сценарий портов -------------------------------------------------------------------------------
; PORTS: шаги подряд; какие — evo/PROTOCOL.md. HL — текущий байт сценария; (ScrLeft) — сколько осталось.
DoPorts:
        ld (ScrLeft),bc
.step:
        ld bc,(ScrLeft)
        ld a,b
        or c
        ret z                           ; шаги кончились: A = 0
        ld bc,1
        call ScrTake
        ld a,(hl)
        inc hl
        dec a
        jr z,.out
        dec a
        jr z,.in
        dec a
        jr z,.wait
        dec a
        jr z,.pause
        dec a
        jr z,.block
        jp OrderBad
.out:                                   ; 1 [порт][значение]
        ld bc,3
        call ScrTake
        jp c,OrderBad
        call ScrWord
        ld a,(hl)
        inc hl
        out (c),a
        jr .step
.in:                                    ; 2 [порт]
        ld bc,2
        call ScrTake
        jp c,OrderBad
        call ScrWord
        in a,(c)
        call AnsPut
        jp c,OrderBad
        jr .step
.wait:                                  ; 3 [порт][маска][что]
        ld bc,4
        call ScrTake
        jp c,OrderBad
        call ScrWord
        ld e,(hl)
        inc hl
        ld d,(hl)
        inc hl
        call PortWait
        jp nc,.step
        ld a,ERR_PORT_WAIT
        ret
.pause:                                 ; 4 [n]: n × 10 мкс
        ld bc,2
        call ScrTake
        jp c,OrderBad
        call ScrWord
        ld d,b
        ld e,c
.pause_loop:
        ld a,d
        or e
        jp z,.step
        ld b,8                          ; 10 мкс — 140 тактов на 14 МГц
        djnz $
        dec de
        jr .pause_loop
.block:                                 ; 5 [порт][порт готовности][маска][что][длина][данные…]
        ld bc,8
        call ScrTake
        jp c,OrderBad
        call ScrWord
        ld (BlkPort),bc
        call ScrWord
        ld (BlkFlag),bc
        ld e,(hl)
        inc hl
        ld d,(hl)
        inc hl
        call ScrWord
        call ScrTake
        jp c,OrderBad
.block_byte:
        ld a,b
        or c
        jp z,.step
        push bc
        ld bc,(BlkFlag)
        call PortWait
        ld bc,(BlkPort)
        ld a,(hl)
        jr c,.block_late                ; команды загрузки флагов не портят
        out (c),a
        inc hl
        pop bc
        dec bc
        jr .block_byte
.block_late:
        pop bc
        ld a,ERR_PORT_WAIT
        ret

; Взять из сценария BC байтов. Выход: CF=1 — столько в нём не осталось. Сохраняет BC, DE, HL.
ScrTake:
        push hl
        ld hl,(ScrLeft)
        or a
        sbc hl,bc
        ld (ScrLeft),hl
        pop hl
        ret

; Слово сценария — в BC.
ScrWord:
        ld c,(hl)
        inc hl
        ld b,(hl)
        inc hl
        ret

; Ждать, пока (порт BC И E) = D. Выход: CF=1 — не дождались за ~0,25 с. Портит A.
PortWait:
        push hl
        ld hl,0
.poll:
        in a,(c)
        and e
        cp d
        jr z,.got
        dec hl
        ld a,h
        or l
        jr nz,.poll
        scf
.got:
        pop hl
        ret

ScrLeft:        dw 0
BlkPort:        dw 0
BlkFlag:        dw 0
