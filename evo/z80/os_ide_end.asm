; DIDENEMO.READS проверяет два младших бита STATUS до запуска DMA.
; На TS-Conf VDAC2 + ESP32_SPI (#06) порты внешнего Nemo доступны Z80,
; но встроенного IDE нет. Не зависать в ожидании ответа на DMA #43.
; При возврате в .drive нужны исходные BC, DE и HL для обычного READ.
OsIdeAvailable:
        push bc
        ld bc,VCONFIG
        in a,(c)
        pop bc
        and 3
        ret z
        ld (ix),#9D
        ret

; Только последний сектор команды READ. На промежуточных DRQ разрешает
; прочесть следующий сектор, ждать его снятия там нельзя. Вход BC = статус.
; Выход Z — конец, C — повторить одиночную пробу портами, NZ без C — ошибка.
OsIdeEnd:
        in a,(c)
        and IDE_DRQ
        ret z
        ld d,0
.wait:
        in a,(c)
        bit 7,a
        jr nz,.busy
        bit 3,a
        jr nz,.busy
        set 4,(ix)                      ; первый статус был преждевременным
        jp IdeFinish                    ; повторить проверку ERR и DF
.busy:
        dec d
        jr nz,.wait
        bit 7,a
        jr nz,OsIdeStuck
        ; DRQ не снят. Вычитать остаток, не выдавая его за удачный перенос.
        ld hl,(ReadDest)
        call IdeReadPlain.near
        bit 0,(ix)
        jr nz,OsIdePending
        ld a,#85                        ; первичная проба не забрала сектор
        scf
        ret
OsIdeBusy:
        ld a,#89                        ; контроллер занят ещё до READ
        jr OsIdeFailed
OsIdeTransfer:
        ld a,#8D                        ; тайм-аут IDE → RAM
        jr OsIdeFailed
OsIdeCopy:
        ld a,#91                        ; тайм-аут копии RAM → RAM для суммы
        jr OsIdeFailed
OsIdeStuck:
        ld a,#95                        ; BSY не ушёл за время ожидания DRQ
        jr OsIdeFailed
OsIdePending:
        ld a,#99                        ; DRQ не снят после уже удачной пробы
OsIdeFailed:
        ld (ix),a
        ld a,IDE_E_TIMEOUT
        or a
        ret
