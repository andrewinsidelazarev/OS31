; Загрузка и запуск программы SPG 1.0 — общая часть для программ Z80 проекта VDAC4.
;
; КТО ВКЛЮЧАЕТ. Резидент коммандера (Commander/z80/spg_run.asm: список секторов файла присылает
; ESP) и загрузчик ОС boot.$C (evo/z80/boot.asm: список строит сам по FAT32).
; До 22.12.2026 этот код лежал в spg_run.asm; на плате проверен им (игры SPG, 19–20.12.2026).
;
; КАК ЭТО ДЕЛАЕТ WC. Образец — запускатель SPG из Wild Commander: pentevo/soft/WC/source/plugins/
; file_cr/RUNNERS.ASM (метки RUNSPG, SPG1, SPGRZ, ARBLKZ, SPGRZD). Порядок здесь тот же, шаг за
; шагом; отличие одно — откуда берутся сектора файла (у WC — своя FAT, у нас — готовый список).
;
; ЧТО ДОЛЖЕН ДАТЬ ТОТ, КТО ВКЛЮЧАЕТ:
;   file_runs.asm и evo_ports.inc — рядом (чтение файла по списку кусков, порты TS-Conf);
;   Fail          — сюда переход при ошибке; стек в этот момент любой;
;   список кусков файла — в RunTable (по 6 байтов: [первый сектор LE32][секторов LE16]), их
;   число — в RunsLeft. Потом — переход на SpgLoad;
;   SPG_ANY_PAGE  — определить (DEFINE), если программе можно отдать любую страницу, кроме занятых
;                   загрузчиком (#F4–#F7). Без него годятся только #00…#DF: загрузчику ОС хватает —
;                   он запускает одну OS.SPG, а она вся в странице 2.
; Код, стек и список обязаны лежать в странице 2 (окно #8000): остальные окна загрузка меняет.
; Прерывания — запрещены.
;
; ФОРМАТ SPG 1.0 (pentevo/docs/Formats/SPGv1_0.txt). Заголовок — 1024 байта (два сектора):
;   #20 «SpectrumProg»;  #2C версия: #10 — 1.0 (только её запускает и WC);
;   #30 адрес запуска;   #32 стек;   #34 страница окна #C000 при запуске;
;   #35 разряды 0–1 — частота (0 — 3,5, 1 — 7, 2 — 14 МГц), разряд 2 — прерывания разрешены;
;   #38 адрес «резидента»: сюда кладутся 15 байтов последнего шага (ниже — Stub);
;   #100 таблица блоков, по 3 байта на блок:
;     байт 0: разряды 0–4 — адрес в странице кусками по 512 (0 — #C000, #1F — #FE00),
;             разряд 7 — последний блок;
;     байт 1: разряды 0–4 — размер в кусках по 512 минус один, разряды 6–7 — упаковка
;             (0 — нет, 1 — MegaLZ, 2 — Hrust 1);
;     байт 2: страница. По описанию формата — #00…#DF, но большие игры (Turtles, HMM2) берут и выше,
;             а WC их не ограничивает.
;   Данные блоков идут за заголовком подряд, каждый — целым числом секторов.
;
; ШАГИ ЗАГРУЗКИ
;   1. VCONFIG = #30 — монитор снова у Evo (M_SEL = 0: ядро ОС в Tang уходит в TS-Config), на
;      экране только бордюр, как у WC при загрузке.
;   2. Окно #0000 — страница ОЗУ LDR_PAGE: туда последний шаг (LdrFinal) и распаковщики WC
;      (MegaLZ — #0D00, Hrust — #0E00, адреса те же, что у WC), туда же заголовок (#1000).
;   3. Блоки — по таблице: страница — в окно #C000, сектора — туда же; упакованный блок —
;      сначала в страницу PACK_PAGE (окно #4000), потом распаковщиком на место. Страницы 2 и 5
;      заняты: в 2 — сам загрузчик (код, стек), 5 — страница экрана. Их блоки идут в «тени»
;      SHADOW2 и SHADOW5 — так делает и WC (D2PG, D5PG).
;   4. LdrFinal (из окна #0000): тени — в 2 и 5, частота, экран ZX, IM 1, I = #3F, окна 5/2/
;      страница из заголовка, 15 байтов Stub — по адресу «резидента», переход туда. Stub
;      включает в окне #0000 ПЗУ Бейсика 48, делает DI или EI и прыгает на адрес запуска.
;
; ОШИБКИ. Любая — переход на Fail. Заголовок и список проверены заранее тем, кто зовёт, а сбой
; карты посреди чтения — редкость (SD_TRIES попыток на сектор).
;
; ЧЕГО ЗДЕСЬ НЕТ. SPG старых версий 0.x (у WC — путь OF4) — их пока не запускаем.
; Контрольные суммы секторов при запуске не сверяются (как и у WC): проверить их некому — ESP
; в загрузке не участвует, а считать CRC на Z80 — ~40 тысяч тактов на сектор.


LDR_PAGE        equ #F7                 ; страница ОЗУ для окна #0000 на время запуска
PACK_PAGE       equ #F4                 ; упакованный блок (у WC — DBPG)
SHADOW5         equ #F5                 ; тень страницы 5 (D5PG)
LDR_MLZ         equ #0D00               ; распаковщик MegaLZ в окне #0000 (у WC — MLZP)
LDR_HRUST       equ #0E00               ; распаковщик Hrust 1 (HRSP)
LDR_HDR         equ #1000               ; заголовок SPG (у WC — LOB3)
PACK_BUF        equ #4000               ; окно #4000 — страница PACK_PAGE
SPG_V10         equ #10                 ; байт версии SPG 1.0

; --- загрузка (WC: SPG1 и SPGRZ) ------------------------------------------------------------
SpgLoad:
        ld bc,VCONFIG                   ; монитор — Evo: ядро ОС уходит, виден один бордюр
        ld a,VID_OFF
        out (c),a
        xor a                           ; бордюр — чёрный, пока идёт загрузка (у коммандера он был
        out (#FE),a                     ; зелёный; WC здесь бордюр не трогает — у него он чёрный)
        ; окно #0000 — ОЗУ, страница LDR_PAGE: сначала страница, потом сам переключатель
        ld bc,PAGE0
        ld a,LDR_PAGE
        out (c),a
        ld bc,MEMCONFIG
        ld a,MEM_W0RAM
        out (c),a
        ld a,PACK_PAGE                  ; окно #4000 — под упакованные блоки (страница 5 из него
        ld bc,PAGE1                     ; уходит: её блоки всё равно идут в тень SHADOW5)
        out (c),a
        ld hl,LdrCode                   ; последний шаг — на #0000
        ld de,0
        ld bc,LdrCodeEnd-LdrCode
        ldir
        ld hl,MlzCode                   ; распаковщики WC — на их места
        ld de,LDR_MLZ
        ld bc,MlzCodeEnd-MlzCode
        ldir
        ld hl,HrustCode
        ld de,LDR_HRUST
        ld bc,HrustCodeEnd-HrustCode
        ldir
        call RunsStart                  ; чтение файла — с первого куска
        ; заголовок — два сектора
        ld hl,LDR_HDR
        ld b,2
        call ReadSectors
        jp c,Fail
        ld hl,LDR_HDR+#20               ; «SpectrumProg» и версия 1.0 — как проверяет WC
        ld de,SpgMagic
        ld b,12
.magic:
        ld a,(de)
        cp (hl)
        jp nz,Fail
        inc hl
        inc de
        djnz .magic
        ld a,(hl)
        cp SPG_V10
        jp nz,Fail
        ; тень страницы 5 — чистая (WC делает так же: экран программы начинается с нуля)
        ld a,SHADOW5
        ld bc,PAGE3
        out (c),a
        ld hl,#C000
        ld de,#C001
        ld bc,#3FFF
        ld (hl),l
        ldir
        ; блоки
        ld ix,LDR_HDR+#100
        ld a,0                          ; не больше 256 блоков (0 — это 256)
        ld (BlocksLeft),a
.block:
        ld a,(ix+0)                     ; куда: #C000 + адрес × 512
        and #1F
        ld c,a
        add a,a
        add a,#C0
        ld (BlkDest+1),a
        xor a
        ld (BlkDest),a
        ld a,(ix+1)                     ; секторов: размер + 1
        and #1F
        inc a
        ld (BlkCount),a
        ld a,(ix+1)                     ; упаковка: разряды 6–7
        rlca
        rlca
        and 3
        ld (BlkPack),a
        jr nz,.page
        ld a,(BlkCount)                 ; без упаковки блок не должен вылезти за #FFFF: там
        add a,c                         ; окно #0000, а в нём — этот загрузчик
        cp 33
        jp nc,Fail
.page:
        ld a,(ix+2)                     ; страница
        IFDEF SPG_ANY_PAGE
        and #FC                         ; #F4–#F7 — PACK_PAGE, SHADOW5, SHADOW2 и LDR_PAGE: блок лёг
        cp PACK_PAGE                    ; бы поверх загрузчика. Так и у WC: эти страницы — его
        jp z,Fail
        ld a,(ix+2)
        ELSE
        cp #E0
        jp nc,Fail
        ENDIF
        cp 2
        jr nz,.not2
        ld a,SHADOW2
.not2:
        cp 5
        jr nz,.not5
        ld a,SHADOW5
.not5:
        ld bc,PAGE3
        out (c),a
        ld a,(BlkPack)
        or a
        jr nz,.packed
        ld hl,(BlkDest)                 ; без упаковки — прямо на место
        ld a,(BlkCount)
        ld b,a
        push ix
        call ReadSectors
        pop ix
        jp c,Fail
        jr .next
.packed:
        cp 3
        jp z,Fail                       ; упаковки 3 нет
        ld hl,PACK_BUF                  ; упакованный — сначала в PACK_PAGE (окно #4000)
        ld a,(BlkCount)
        ld b,a
        push ix
        call ReadSectors
        pop ix
        jp c,Fail
        push ix                         ; распаковщики WC портят регистры — IX сберечь
        ld de,(BlkDest)
        ld a,(BlkPack)
        dec a
        jr nz,.hrust
        ld hl,PACK_BUF                  ; MegaLZ: HL — откуда, DE — куда (у WC — так же)
        call LDR_MLZ
        jr .unpacked
.hrust:
        ld ix,PACK_BUF                  ; Hrust 1: IX — откуда, DE — куда
        call LDR_HRUST
.unpacked:
        pop ix
        di                              ; WC закрывает прерывания после распаковки — на всякий случай
.next:
        ld a,(ix+0)
        inc ix
        inc ix
        inc ix
        and #80                         ; последний блок — дальше последний шаг
        jp nz,0
        ld hl,BlocksLeft
        dec (hl)
        jp nz,.block
        jp 0                            ; 256 блоков без отметки «последний» — как у WC: запуск

; --- последний шаг (WC: ARBLKZ и SPGRZD) — исполняется в окне #0000 --------------------------
; Код собран для адреса 0 (DISP), а лежит в странице резидента: SpgLoad копирует его на место.
; Страница 2 (с резидентом) здесь затирается тенью — поэтому этот шаг и живёт не в ней.
LdrCode:
        DISP 0
LdrFinal:
        ld bc,PAGE2                     ; тень SHADOW2 (окно #8000) → страница 2 (окно #C000)
        ld a,SHADOW2
.from2          equ $-1                 ; номера теней ОС меняет, когда эти страницы нужны программе (fin_spg.asm)
        out (c),a
        ld b,high PAGE3
        ld a,2
        out (c),a
        ld hl,#8000
        ld de,#C000
        ld bc,#4000
        ldir
        ld bc,PORT_EFF7                 ; частота и кэш (WC: TURBOof)
        xor a
        out (c),a
        ld a,(LDR_HDR+#35)
        and 3
        ld bc,SYSCONFIG
        out (c),a
        xor a
        ld bc,CACHECONF
        out (c),a
        ld bc,PAGE2                     ; тень SHADOW5 → страница 5
        ld a,SHADOW5
.from5          equ $-1
        out (c),a
        ld b,high PAGE3
        ld a,5
        out (c),a
        ld hl,#8000
        ld de,#C000
        ld bc,#4000
        ldir
        ld bc,VPAGE                     ; экран — страница 5, режим ZX
        ld a,5
        out (c),a
        ld bc,VCONFIG
        xor a
        out (c),a
        ld a,#3F
        ld i,a
        im 1
        ld a,(LDR_HDR+#34)              ; окна: #C000 — из заголовка, #8000 — 2, #4000 — 5
        ld bc,PAGE3
        out (c),a
        ld a,2
        ld b,high PAGE2
        out (c),a
        ld a,5
        ld b,high PAGE1
        out (c),a
        ld a,(LDR_HDR+#35)              ; Stub: DI или EI — по разряду 2
        and #04
        ld a,#F3                        ; DI
        jr z,.int
        ld a,#FB                        ; EI
.int:
        ld (StubInt),a
        ld de,(LDR_HDR+#38)             ; Stub — по адресу «резидента»
        ld (.jump+1),de
        ld hl,Stub
        ld bc,StubEnd-Stub
        ldir
        exx                             ; как оставляет Бейсик: HL' = #2758, IY = #5C3A
        ld hl,#2758
        exx
        ld iy,#5C3A
        ld bc,DMANUM
        xor a
        out (c),a
        ld hl,(LDR_HDR+#30)             ; адрес запуска — Stub прыгнет по HL
        ld sp,(LDR_HDR+#32)
.jump:
        jp 0                            ; адрес «резидента» (вписан выше)
; 15 байтов, которые работают уже вне окна #0000: оно сейчас переключится на ПЗУ.
Stub:
        ld bc,MEMCONFIG
        ld a,MEM_ROM
        out (c),a
        ld b,high PAGE0
        ld a,ROM_BASIC48
        out (c),a
StubInt:
        di
        jp (hl)
StubEnd:
        ENT
LdrCodeEnd:
        ASSERT LdrCodeEnd-LdrCode <= LDR_MLZ   ; не налезть на распаковщик

; Распаковщики Wild Commander — как есть (pentevo/soft/WC/source/plugins/file_cr): WC кладёт их
; на #0D00 и #0E00 и зовёт там же; мы — так же.
MlzCode:
        INCBIN "wc/MLZ50F.CDB"
MlzCodeEnd:
        ASSERT MlzCodeEnd-MlzCode <= LDR_HRUST-LDR_MLZ
HrustCode:
        INCBIN "wc/DEHR1M.CDB"
HrustCodeEnd:
        ASSERT HrustCodeEnd-HrustCode <= LDR_HDR-LDR_HRUST

SpgMagic:       db "SpectrumProg"
BlocksLeft:     db 0
BlkDest:        dw 0                    ; блок: куда (окно #C000)
BlkCount:       db 0                    ; секторов
BlkPack:        db 0                    ; упаковка
