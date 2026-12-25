; Системные переменные Бейсика, которые готовит TS-BIOS, — сохранить для Wild Commander.
;
; ЗАЧЕМ. Перед запуском boot.$C TS-BIOS заполняет участок #5C00–#5FFF страницы 5: системные переменные
; Бейсика и TR-DOS. Wild Commander, загруженный прямо из TS-BIOS, их застаёт. Но если сначала работала ОС, то
; их уже нет: запуск SPG чистит страницу 5 (так делает и WC). Поэтому загрузчик ОС перед запуском OS.SPG
; кладёт копию участка в страницу SYS_PAGE, а агент ОС, запуская WC или программу, возвращает её на место. Агент сразу
; забирает копию в свою страницу SYS_KEEP: страница SYS_PAGE может понадобиться программе, которую он готовит к запуску.
;
; За копией лежит метка: нет её (OS.SPG запустил не загрузчик ОС) — возвращать нечего.
; Портят все основные регистры и окно #C000. Окно #4000 — страница 5.

SYS_PAGE        equ #12                 ; страница копии: загрузка OS.SPG её не занимает
SYS_VARS        equ #5C00
SYS_LEN         equ #0400

        IFUSED SysSave
SysSave:
        call SysMap
        ld hl,SYS_VARS
        ld de,#C000
        ld bc,SYS_LEN
        ldir
        ld hl,SysMark
        ld bc,SYS_MARK_LEN
        ldir
        ret
        ENDIF

        IFUSED SysKeep
SysKeep:                                ; копию — в SYS_KEEP (через окно #4000). Прерывания запрещены
        ld bc,PAGE1
        ld a,SYS_KEEP
        out (c),a
        call SysMap
        ld hl,#C000
        ld de,#4000
        ld bc,SYS_LEN+SYS_MARK_LEN
        ldir
        ld bc,PAGE1
        ld a,5
        out (c),a
        ret
        ENDIF

        IFUSED SysRestore
SysRestore:
        ld a,SYS_KEEP
        call SysMapA
        ld hl,#C000+SYS_LEN
        ld de,SysMark
        ld b,SYS_MARK_LEN
.compare:
        ld a,(de)
        cp (hl)
        ret nz
        inc hl
        inc de
        djnz .compare
        ld hl,#C000
        ld de,SYS_VARS
        ld bc,SYS_LEN
        ldir
        ret
        ENDIF

SysMap:
        ld a,SYS_PAGE
SysMapA:
        ld bc,PAGE3
        out (c),a
        ret

SysMark:        db "TS-BIOS vars"
SYS_MARK_LEN    equ $-SysMark
