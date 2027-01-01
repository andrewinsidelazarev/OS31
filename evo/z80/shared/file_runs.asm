; Чтение файла по списку кусков — общая часть для программ Z80 проекта VDAC4.
;
; ЗАЧЕМ. На диске файл лежит кусками подряд идущих секторов. Где они — знает тот, у кого есть FAT:
; ESP (коммандер, ОС) или fat32_find.asm (загрузчик ОС). Здесь FAT нет: готовый список кусков лежит в
; RunTable — по 6 байтов [первый сектор LE32][секторов LE16], — а число кусков — в RunsLeft.
;
; КТО ВКЛЮЧАЕТ. Программа — рядом с spg_load.asm (запуск SPG) или hob_load.asm (запуск hobeta). До
; 22.12.2026 этот код лежал в spg_load.asm и spg_run.asm; на плате проверен ими (19–20.12.2026).
;
; ЧТО ДОЛЖЕН ДАТЬ ТОТ, КТО ВКЛЮЧАЕТ:
;   SPG_DEV_READ  — прочитать сектор: DE:HL — номер (LBA), BC — куда; выход A = 0 — прочитан;
;   SPG_DEV_INIT  — включить устройство заново (зовётся с A = 0): выход A = 0 — готово;
;   SPG_DEV_STATE — байт памяти: 0 — устройство готово, иначе сначала SPG_DEV_INIT;
;   SD_CRC_PTR    — указатель драйвера drv_sd.asm (куда класть CRC сектора).
; Код, стек и список обязаны лежать в странице 2 (окно #8000): остальные окна загрузка переключает.

RUNS_MAX        equ 170                 ; кусков в списке не больше (170 × 6 = 1020 байтов)
SHADOW2         equ #F6                 ; тень страницы 2 (у WC — D2PG): в самой странице 2 живёт
                                        ; тот, кто загружает
SD_TRIES        equ 3                   ; сектор не прочитался — столько попыток (между ними
                                        ; карта включается заново)

; Начать чтение: с первого куска; устройство не готово — включить.
RunsStart:
        ld hl,RunTable
        ld (RunPtr),hl
        ld hl,0
        ld (RunLeft),hl
        ; устройство не готово (не было при запуске, прошлое чтение сорвалось) — включить
        ld a,(SPG_DEV_STATE)
        or a
        jr z,.ready
        xor a
        call SPG_DEV_INIT
        ld (SPG_DEV_STATE),a
.ready:
        ret

; Прочитать B секторов файла (по списку кусков) с HL. Выход: CF=1 — список кончился или карта
; не отдала сектор и после SD_TRIES попыток.
ReadSectors:
        ld (ReadDest),hl
        ld a,b
        ld (ReadLeft),a
.sector:
        ld hl,(RunLeft)                 ; текущий кусок кончился — взять следующий
        ld a,h
        or l
        jr nz,.have
        ld a,(RunsLeft)
        or a
        scf
        ret z                           ; кусков больше нет, а секторы ещё нужны
        dec a
        ld (RunsLeft),a
        ld hl,(RunPtr)                  ; [первый сектор LE32][секторов LE16]
        ld de,CurLba
        ld bc,4
        ldir
        ld e,(hl)
        inc hl
        ld d,(hl)
        inc hl
        ld (RunPtr),hl
        ld (RunLeft),de
        ld a,d
        or e
        scf
        ret z                           ; кусок из 0 секторов — список испорчен
.have:
        ld a,SD_TRIES
        ld (ReadTries),a
.try:
        ld hl,CrcScratch                ; SD_READ кладёт CRC сектора по (SD_CRC_PTR) и сдвигает
        ld (SD_CRC_PTR),hl              ; его: здесь сумма не нужна — каждый раз одно место
        ld hl,(CurLba)
        ld de,(CurLba+2)
        ld bc,(ReadDest)
        call SPG_DEV_READ
        or a
        jr z,.done
        ld hl,ReadTries                 ; не вышло — включить карту заново и повторить
        dec (hl)
        scf
        ret z
        xor a
        call SPG_DEV_INIT
        jr .try
.done:
        call NextSector
        ld hl,(RunLeft)
        dec hl
        ld (RunLeft),hl
        ld hl,ReadLeft
        dec (hl)
        jr nz,.sector
        or a
        ret

; Следующий сектор: CurLba + 1 (32 разряда), ReadDest + 512. Портит A, HL.
NextSector:
        ld hl,(ReadDest)                ; следующий сектор — на 512 байтов дальше
        inc h
        inc h
        ld (ReadDest),hl
        ld hl,(CurLba)                  ; номер сектора на карте + 1 (32 бита)
        inc hl
        ld (CurLba),hl
        ld a,h
        or l
        ret nz
        ld hl,(CurLba+2)
        inc hl
        ld (CurLba+2),hl
        ret

CurLba:         ds 4                    ; какой сектор читается,
ReadDest:       dw 0                    ; куда,
ReadLeft:       db 0                    ; сколько ещё
RunsLeft:       db 0                    ; кусков ещё не начато
RunPtr:         dw 0                    ; следующий кусок в RunTable
RunLeft:        dw 0                    ; секторов осталось в текущем куске
ReadTries:      db 0
CrcScratch:     ds 2
        IFDEF RUNS_IN_REQUEST
RunTable        equ ProtoBuf+3          ; RUN_WC: номер, устройство, число кусков, затем сам список
        ELSE
RunTable:       ds RUNS_MAX*6           ; загрузчик строит свой список по FAT
        ENDIF
