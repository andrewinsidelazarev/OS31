; Сектора дисков Evo по просьбе ESP — общая часть программ Z80, которые служат ей: резидента
; коммандера (Commander/z80/cmd_res.asm) и агента ОС OS.SPG (evo/z80/os.asm). До
; 22.12.2026 этот код лежал в cmd_res.asm; на плате проверен им (19–20.12.2026).
;
; Папок и файлов здесь нет: ESP говорит «дай сектора с N» или «запиши», остальное — её дело.
;
; ЧТО ДОЛЖЕН ДАТЬ ТОТ, КТО ВКЛЮЧАЕТ:
;   коды кадров C_BLK_DATA, C_BLK_DONE, C_PULL, R_PULL и вид PULL_BLK (они у программ свои);
;   BLK_OPEN   — A — номер устройства: выбрать его и включить, если не готово. Выход: A = 0 — готово,
;                иначе код отказа (ERR_NO_DEVICE — такого нет);
;   BLK_READ   — прочитать сектор: DE:HL — номер, BC — куда. Выход: A = 0. Два байта суммы сектора
;                кладёт по (SD_CRC_PTR) и сдвигает указатель на 2;
;   BLK_WRITE  — записать сектор: DE:HL — номер, BC — откуда. Выход: A = 0 — записан;
;   BLK_FAILED — A — код ошибки: запомнить, что устройство надо включить заново. A сохранить;
;   BUF_PAGE   — свободная страница памяти под буфер секторов; SpgPage3 — ячейка, где DMA ищет
;                страницу окна #C000;
;   рядом — esp_media.asm (порции DMA), file_runs.asm (NextSector), evo_ports.inc, proto.asm.

ERR_NO_DEVICE   equ #D1                 ; итоги C_BLK_DONE: такого устройства нет,
ERR_RANGE       equ #D2                 ; секторов 0 или больше BLK_MAX,
ERR_NO_MEDIA    equ #D3                 ; прошивка ESP не берёт порции DMA
ERR_PULL        equ #D4                 ; запись: коммандер не дал данные (не ответил, не та длина)
                                        ; (#E1…#E3 — ошибки карты из drv_sd.asm)


BLK_MAX         equ 15                  ; секторов за запрос: 15 × 512 + 15 × 2 (CRC) = 7710 ≤ 8 КБ
BLK_BUF         equ #C000               ; буфер секторов — в странице BUF_PAGE, окно #C000

; --- чтение секторов ------------------------------------------------------------------------
; E_BLK_READ в ProtoBuf: [номер запроса][устройство][сектор LE32][сколько] — 7 байтов.
; Сектора читаются в BLK_BUF подряд, за ними —
; по два байта суммы каждого сектора; всё вместе уходит одной порцией DMA:
;   управление [C_BLK_DATA][длина LE16][номер запроса][сектор LE32], данные — DMA.
; Не вышло — кадр C_BLK_DONE [номер запроса][итог]. Канал не принял порцию — ничего: ESP не
; дождётся ответа и спросит снова.
ServeRead:
        ld hl,(ProtoRxLen)
        ld de,7
        or a
        sbc hl,de
        ret nz                          ; не та длина — не запрос
        ld hl,ProtoBuf
        ld de,ReqSeq                    ; ReqSeq, ReqDev, ReqLba, ReqCount — подряд, как в кадре
        ld bc,7
        ldir
        ld a,(MediaOk)
        or a
        ld a,ERR_NO_MEDIA
        jp z,.fail
        ld a,(ReqCount)
        IFDEF ZIFI_OS_NEMO
        ld (OsMedia),a                  ; бит 7 только для потока с Nemo
        and #7F
        ld (ReqCount),a
        ENDIF
        or a
        jp z,.range
        cp BLK_MAX+1
        jp nc,.range
        ld a,(ReqDev)                   ; не готово (не было, вынимали, прошлое чтение сорвалось) —
        call BLK_OPEN                   ; включит
        or a
        jp nz,.fail
        IFDEF ZIFI_OS_NEMO
        ld a,(OsMedia)
        rlca
        jr nc,.regular
        ld a,(DevKind)
        cp DEV_NEMO
        jp nz,.range
.regular:
        ENDIF
        call MapBuf
        IFDEF ZIFI_OS_SD
        ld a,(DevKind)
        cp DEV_SD
        jr nz,.plain
        call OS_SD_READ_MULTI
        or a
        jr nz,.card_fail
        jr .send
.plain:
        ENDIF
        ld a,(ReqCount)                 ; CRC — сразу за данными: BLK_BUF + сколько × 512
        add a,a                         ; сколько × 2 — это старший байт (× 512 = × 2 × 256)
        add a,high BLK_BUF
        ld h,a
        ld l,0
        ld (SD_CRC_PTR),hl
        ld hl,BLK_BUF
        ld (ReadDest),hl
        ld hl,(ReqLba)
        ld (CurLba),hl
        ld hl,(ReqLba+2)
        ld (CurLba+2),hl
        ld a,(ReqCount)
        ld (ReadLeft),a
.sector:
        ld hl,(CurLba)
        ld de,(CurLba+2)
        ld bc,(ReadDest)
        IFDEF ZIFI_OS_NEMO
        call OsReadSector
        ELSE
        call BLK_READ
        ENDIF
        or a
        jr nz,.card_fail
        call NextSector
        ld hl,ReadLeft
        dec (hl)
        jr nz,.sector
.send:
        ; длина порции = сколько × 514: старший байт — сколько × 2 (это × 512), младший — тоже
        ; сколько × 2 (это байты CRC)
        ld a,(ReqCount)
        add a,a
        ld h,a
        IFDEF ZIFI_OS_NEMO
        ld a,(OsMedia)
        rlca
        ld a,h
        jr nc,.checked
        xor a                           ; 512 байтов без хвоста сумм
.checked:
        ENDIF
        ld l,a
        ld (FastBytes),hl
        ld (FastCtl+1),hl
        ld a,C_BLK_DATA
        ld (FastCtl),a
        ld a,(ReqSeq)
        ld (FastCtl+3),a
        ld hl,(ReqLba)
        ld (FastCtl+4),hl
        ld hl,(ReqLba+2)
        ld (FastCtl+6),hl
        jp FastSend
.card_fail:
        call BLK_FAILED                 ; следующий запрос начнёт с включения устройства
        jr .fail
.range:
        ld a,ERR_RANGE
.fail:
        ld (DoneBuf+1),a
        ld a,(ReqSeq)
        ld (DoneBuf),a
        ld hl,DoneBuf
        ld bc,2
        ld a,C_BLK_DONE
        jp Proto_Send

; --- запись секторов ------------------------------------------------------------------------
; E_BLK_WRITE в ProtoBuf: [номер запроса][устройство][сектор LE32][сколько] — 7 байтов, как чтение.
; Данные — по два сектора: C_PULL [PULL_BLK][номер сектора в запросе LE16][номер запроса] →
; R_PULL (1024 или 512 байтов) в ProtoBuf, оттуда — на карту (SD_WRITE: CMD24 и проверка итога
; программирования CMD13). Итог — C_BLK_DONE [номер запроса][0 — записано, иначе код].
ServeWrite:
        ld hl,(ProtoRxLen)
        ld de,7
        or a
        sbc hl,de
        ret nz                          ; не та длина — не запрос
        ld hl,ProtoBuf
        ld de,ReqSeq
        ld bc,7
        ldir
        ld a,(ReqCount)
        or a
        jp z,.range
        cp BLK_MAX+1
        jp nc,.range
        ld a,(ReqDev)
        call BLK_OPEN
        or a
        jp nz,.done
        ld hl,(ReqLba)
        ld (CurLba),hl
        ld hl,(ReqLba+2)
        ld (CurLba+2),hl
        ld hl,0
        ld (WriteIndex),hl
        ld a,(ReqCount)
        ld (ReadLeft),a
.pull:
        ; сколько секторов в этой порции: два или один последний
        ld a,(ReadLeft)
        cp 2
        jr c,.one
        ld a,2
.one:
        ld (WriteChunk),a
        ld a,PULL_BLK
        ld (PullReq),a
        ld hl,(WriteIndex)
        ld (PullReq+1),hl
        ld a,(ReqSeq)
        ld (PullReq+3),a
        ld hl,PullReq
        ld bc,4
        ld a,C_PULL
        call Proto_Send
        ld a,R_PULL
        ld b,4
        call WaitLong
        ld a,ERR_PULL
        jr c,.done
        ld a,(WriteChunk)               ; пришло ровно столько секторов?
        add a,a                         ; × 512: старший байт длины — сколько × 2, младший — 0
        ld hl,(ProtoRxLen)
        cp h
        ld a,ERR_PULL
        jr nz,.done
        ld a,l
        or a
        ld a,ERR_PULL
        jr nz,.done
        ld hl,ProtoBuf
        ld (ReadDest),hl
.sector:
        ld hl,(CurLba)
        ld de,(CurLba+2)
        ld bc,(ReadDest)
        call BLK_WRITE
        or a
        jr nz,.card_fail
        call NextSector
        ld hl,(WriteIndex)
        inc hl
        ld (WriteIndex),hl
        ld hl,ReadLeft
        dec (hl)
        jr z,.ok
        ld hl,WriteChunk
        dec (hl)
        jp nz,.sector
        jp .pull
.ok:
        xor a
        jr .done
.card_fail:
        call BLK_FAILED                 ; следующий запрос начнёт с включения устройства
        jr .done
.range:
        ld a,ERR_RANGE
.done:
        ld (DoneBuf+1),a
        ld a,(ReqSeq)
        ld (DoneBuf),a
        ld hl,DoneBuf
        ld bc,2
        ld a,C_BLK_DONE
        jp Proto_Send

; --- запись со сверкой (агент ОС, с версии 0.5) -----------------------------------------------
; E_BLK_STORE в ProtoBuf: [номер запроса][устройство][сектор LE32][сколько] — 7 байтов, как чтение и запись.
; Делает то же, что приказ записи и следом приказ чтения, только быстрее:
;   1. секторы берёт у ESP блоками DMA прямо в BLK_BUF (zifi_spi.asm, «блок по просьбе»). Кадров по килобайту, которые Z80 принимает
;      в свой буфер, проверяет и только потом пишет на диск, здесь нет;
;   2. пишет их на диск (BLK_WRITE);
;   3. читает с диска обратно в тот же BLK_BUF (BLK_READ_BACK: суммы секторов тут не нужны) и отдаёт одной порцией DMA:
;      управление [C_BLK_DATA][длина LE16][номер запроса][сектор LE32]. Сверяет ESP: у неё лежит то, что она просила записать.
; Не вышло — кадр C_BLK_DONE [номер запроса][итог]. ESP молчит — ничего: приказ она повторит.
;
; ЧТО ЕЩЁ ДОЛЖЕН ДАТЬ ТОТ, КТО ВКЛЮЧАЕТ: BLK_READ_BACK — прочитать сектор без суммы: DE:HL — номер, BC — куда. Выход: A = 0.
; Программе, которая ServeStore не зовёт, этот кусок не собирается.
        IFUSED ServeStore
ServeStore:
        ld hl,(ProtoRxLen)
        ld de,7
        or a
        sbc hl,de
        ret nz                          ; не та длина — не запрос
        ld hl,ProtoBuf
        ld de,ReqSeq
        ld bc,7
        ldir
        ld a,(MediaOk)
        or a
        ld a,ERR_NO_MEDIA
        jp z,.done
        ld a,(ReqCount)
        or a
        jp z,.range
        ld a,(StoreCommand)
        cp E_BLK_STORE_NEMO
        jr nz,.other
        call OsNemoRange
        jp nz,.range
        jr .open
.other:
        cp E_BLK_STORE_SD
        ld a,(ReqCount)
        jr nz,.usual
        cp STORE_SD_MAX+1
        jp nc,.range
        ld a,(ReqDev)
        or a                            ; карта 1 — 0, карта 2 — 6
        jr z,.open
        cp 6
        jp nz,.range
        jr .open
.usual:
        cp BLK_MAX+1
        jp nc,.range
.open:
        ld a,(ReqDev)
        call BLK_OPEN
        or a
        jp nz,.done
        call MapBuf
        ; --- 1. секторы от ESP ---
        ld a,(StoreCommand)
        cp E_BLK_STORE
        jr z,.single
        call StoreFetch
        jp c,.lost
        jr .received
.single:
        xor a
        ld (StoreIndex),a
.ask:
        ld a,(ReqSeq)
        ld d,a
        ld a,(StoreIndex)
        ld e,a
        call SpiLink_GiveAsk
        ret c                           ; ESP молчит: отвечать некому
        ld b,a                          ; статус ответа
        ld a,(StoreIndex)
        ld c,a                          ; C — сколько блоков уже взято
        bit 3,b                         ; LINK_S_ECHO_BAD: прежний блок вернулся к ESP не таким
        jr z,.fresh
        bit 1,b                         ; LINK_S_BULK: и она выставила его снова
        jp z,.lost
        or a
        jp z,.lost                      ; а прежнего и не было: ответ не к месту
        dec a                           ; взять его ещё раз туда же
        jr .take
.fresh:
        bit 1,b
        jr z,.given                     ; блоков больше нет
        ld hl,ReqCount
        cp (hl)
        jp nc,.lost                     ; блок сверх приказа: в буфере ему места нет
        inc a
        ld (StoreIndex),a
        dec a
.take:
        add a,a                         ; блок A лежит по BLK_BUF + A × 512
        add a,high BLK_BUF
        ld h,a
        ld l,0
        call SpiLink_GiveTake
        jr .ask
.given:
        ld hl,ReqCount                  ; пришли все? Нет — ESP этого приказа уже не ждёт: он повторён и устарел
        ld a,c
        cp (hl)
        jp nz,.lost
.received:
        ld a,(DevKind)
        cp DEV_SD
        jr nz,.ide
        ; Поток данных между ESP и SD не проходит через процессор. С карты
        ; читаем заново прямо в буфер DMA, не полагаясь на статус записи.
        call OS_SD_WRITE_MULTI
        or a
        jp nz,.card_fail
        call OS_SD_READ_BACK
        or a
        jp nz,.card_fail
        jr .send
.ide:
        call SpiLink_Sweep              ; блоки легли в память мимо кэша процессора, а дальше их читает Z80
        ld a,(StoreCommand)
        cp E_BLK_STORE_NEMO
        jr nz,.one
        call OsNemoStore
        jr c,.one                       ; для этого диска остались одиночные команды
        or a
        jp nz,.card_fail
        jr .send
.one:
        ; --- 2. на диск ---
        call .start
.write:
        ld hl,(CurLba)
        ld de,(CurLba+2)
        ld bc,(ReadDest)
        call BLK_WRITE
        or a
        jr nz,.card_fail
        call NextSector
        ld hl,ReadLeft
        dec (hl)
        jr nz,.write
        ; --- 3. обратно с диска и в ESP ---
        call .start
        ld a,(ReqCount)                 ; карта SD отдаёт с сектором его CRC: ей место — за секторами, как при чтении
        add a,a
        add a,high BLK_BUF
        ld h,a
        ld l,0
        ld (SD_CRC_PTR),hl
.back:
        ld hl,(CurLba)
        ld de,(CurLba+2)
        ld bc,(ReadDest)
        call BLK_READ_BACK
        or a
        jr nz,.card_fail
        call NextSector
        ld hl,ReadLeft
        dec (hl)
        jr nz,.back
.send:
        ld a,(ReqCount)                 ; длина порции = сколько × 512: старший байт — сколько × 2, младший — 0
        add a,a
        ld h,a
        ld l,0
        ld (FastBytes),hl
        ld (FastCtl+1),hl
        ld a,C_BLK_DATA
        ld (FastCtl),a
        ld a,(ReqSeq)
        ld (FastCtl+3),a
        ld hl,(ReqLba)
        ld (FastCtl+4),hl
        ld hl,(ReqLba+2)
        ld (FastCtl+6),hl
        jp FastSend
.start:                                 ; с первого сектора приказа и с начала буфера
        ld hl,BLK_BUF
        ld (ReadDest),hl
        ld hl,(ReqLba)
        ld (CurLba),hl
        ld hl,(ReqLba+2)
        ld (CurLba+2),hl
        ld a,(ReqCount)
        ld (ReadLeft),a
        ret
.card_fail:
        call BLK_FAILED                 ; следующий запрос начнёт с включения устройства
        jr .done
.lost:
        ld a,ERR_PULL
        jr .done
.range:
        ld a,ERR_RANGE
.done:
        ld (DoneBuf+1),a
        ld a,(ReqSeq)
        ld (DoneBuf),a
        ld hl,DoneBuf
        ld bc,2
        ld a,C_BLK_DONE
        jp Proto_Send

StoreIndex:     db 0                    ; запись со сверкой: сколько блоков уже взято у ESP
        ENDIF

; Страница буфера секторов — в окно #C000 (и в ячейку, по которой DMA знает страницу окна).
MapBuf:
        ld a,BUF_PAGE
        ld (SpgPage3),a
        ld bc,PAGE3
        out (c),a
        ret

PullReq:        ds 4                    ; C_PULL: [что][смещение LE16][номер запроса]
WriteIndex:     dw 0                    ; запись: номер следующего сектора в запросе
WriteChunk:     db 0                    ; запись: секторов в текущей порции
DoneBuf:        ds 2                    ; C_BLK_DONE: [номер запроса][итог]
; запрос E_BLK_READ и E_BLK_WRITE — в том же порядке, что в кадре
ReqSeq:         db 0
ReqDev:         db 0
ReqLba:         ds 4
ReqCount:       db 0
