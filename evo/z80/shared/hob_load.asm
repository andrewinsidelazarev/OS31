; Чтение файла hobeta ($C) в память — общая часть для программ Z80 проекта VDAC4.
;
; КТО ВКЛЮЧАЕТ. Резидент коммандера (Commander/z80/hob_run.asm: запуск файлов $C) и загрузчик ОС
; (evo/z80/wc_run.asm: запуск /WC/BOOT.$C). До 22.12.2026 этот код лежал в
; hob_run.asm; на плате проверен им (20.12.2026). Образец — WC, RUNNERS.ASM, метки RUNHOB и HOBAT.
;
; ФАЙЛ HOBETA — 17 байтов заголовка и код: байты 9–10 — адрес загрузки, 11–12 — длина.
;
; ЧТО ДЕЛАЕТ HobRead: кладёт весь файл в память с адреса загрузки. Программа, которая это делает, сама
; живёт в странице 2 (окно #8000), поэтому всё, что ложится в #8000–#BFFF, идёт в тень — страницу
; SHADOW2, а на место её переносит последний шаг того, кто включает этот файл.
;
; ЧТО ДОЛЖЕН ДАТЬ ТОТ, КТО ВКЛЮЧАЕТ:
;   HOB_BUF — буфер сектора, 512 байтов, не в окне #C000: его HobRead переключает;
;   file_runs.asm и evo_ports.inc — рядом (чтение файла по списку кусков, порты TS-Conf);
;   Fail — сюда переход при ошибке;
;   в окне #4000 — страница 5.
; Выход: HobStart — адрес загрузки (он же адрес запуска); в окне #C000 — SHADOW2 или страница 0.
; Ошибка — переход на Fail: сектор не прочитался, длина #A000 и больше, адрес ниже #6000.

HOB_HEADER      equ 17                  ; байтов заголовка hobeta
HOB_LOW_HI      equ #60                 ; адрес загрузки не ниже #6000 (старший байт)
HOB_LONG_HI     equ #A0                 ; длина меньше #A000 (старший байт)

HobRead:
        ; тень страницы 2 — чистая
        ld a,SHADOW2
        ld bc,PAGE3
        out (c),a
        ld hl,#C000
        ld de,#C001
        ld bc,#3FFF
        ld (hl),l
        ldir
        call RunsStart                  ; чтение файла — с первого куска
        ; первый сектор: 17 байтов заголовка и начало кода
        ld hl,HOB_BUF
        ld b,1
        call ReadSectors
        jp c,Fail
        ld a,(HOB_BUF+12)               ; длина ≥ #A000 — в память не помещается (у WC — ошибка 2)
        cp HOB_LONG_HI
        jp nc,Fail
        ld hl,(HOB_BUF+9)               ; адрес загрузки ниже #6000 (у WC — ошибка 3)
        ld a,h
        cp HOB_LOW_HI
        jp c,Fail
        ld (HobStart),hl
        ex de,hl                        ; первые 495 байтов кода — по адресу загрузки
        ld hl,HOB_BUF+HOB_HEADER
        ld bc,512-HOB_HEADER
        call HobPut
.next:
        ld a,d                          ; адрес ушёл за #FFFF (перенос в #0000…) — хватит;
        cp HOB_LOW_HI                   ; у WC то же: «H < #60 — стоп»
        ret c
        call RunsEmpty                  ; файл кончился (у WC — загрузчик ответил #0F)
        ret z
        push de                         ; следующий сектор — в буфер, оттуда — на место
        ld hl,HOB_BUF
        ld b,1
        call ReadSectors
        pop de
        jp c,Fail
        ld hl,HOB_BUF
        ld bc,512
        call HobPut
        jr .next

; Остались ли сектора файла? Z — нет: кусок кончился, а кусков больше нет.
RunsEmpty:
        ld hl,(RunLeft)
        ld a,h
        or l
        ret nz
        ld a,(RunsLeft)
        or a
        ret

; Положить BC байтов с HL по адресу программы DE (#6000…#FFFF). Куда физически:
;   #6000–#7FFF — страница 5, она в окне #4000: пишем прямо;
;   #8000–#BFFF — страница 2, а в ней эта программа: пишем в тень SHADOW2 через окно #C000;
;   #C000–#FFFF — страница 0 через окно #C000.
; Байты кладутся кусками, каждый — в пределах одного окна. Что за #FFFF — не кладётся. Выход:
; DE — следующий адрес (за #FFFF — перенос в #0000…), HL — за последним положенным байтом.
HobPut:
        ld (HobLeft),bc
.loop:
        ld bc,(HobLeft)
        ld a,b
        or c
        ret z                           ; всё положено
        ld a,d
        cp HOB_LOW_HI
        ret c                           ; адрес ушёл за #FFFF: остаток пропадает
        ; сколько влезает до конца окна: #4000 − (адрес AND #3FFF)
        ld a,d
        and #3F
        ld b,a
        ld c,e                          ; BC — смещение адреса в его окне
        push hl
        ld hl,#4000
        or a
        sbc hl,bc                       ; HL — места до конца окна
        ld bc,(HobLeft)
        or a
        sbc hl,bc                       ; места − осталось
        jr nc,.fits                     ; влезает всё оставшееся: кусок = BC
        add hl,bc                       ; не влезает: кусок = места
        ld b,h
        ld c,l
.fits:
        ld hl,(HobLeft)                 ; осталось −= кусок
        or a
        sbc hl,bc
        ld (HobLeft),hl
        pop hl
        push de
        push bc
        ld a,d
        cp #80
        jr c,.copy                      ; #6000–#7FFF: окно #4000, страница 5 уже там
        ld a,SHADOW2                    ; #8000–#BFFF: тень страницы 2
        bit 6,d
        jr z,.map
        xor a                           ; #C000–#FFFF: страница 0
.map:
        ld bc,PAGE3
        out (c),a
        set 6,d                         ; тот же адрес в окне #C000
.copy:
        pop bc
        push bc
        ldir
        pop bc
        pop de
        ex de,hl                        ; адрес += кусок
        add hl,bc
        ex de,hl
        jr .loop

HobStart:       dw 0                    ; адрес загрузки (он же адрес запуска)
HobLeft:        dw 0                    ; HobPut: байтов ещё положить
