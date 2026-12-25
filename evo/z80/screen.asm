; Сообщения на экране Evo — общая часть загрузчика ОС (boot.asm) и агента ОС (os.asm).
;
; Экран — обычный ZX: 256×192, 32 буквы в строке, 24 строки. Буквы берутся из ПЗУ Бейсика 48 (адрес
; #3D00, по 8 байтов на букву), поэтому на время вывода в окне #0000 должно быть это ПЗУ. В нём только
; латиница — сообщения английские.
;
; КАК ПОЛЬЗОВАТЬСЯ:
;   ScreenClear — подготовить окна и очистить экран (чёрный фон, белые буквы);
;   Print       — строка HL (с нулём на конце) с адреса экрана DE. Выход: DE — за последней буквой;
;   ScreenShow  — отдать монитор экрану Evo.
; Окна после ScreenClear: #0000 — ПЗУ Бейсика 48, #4000 — страница 5 (экран).

SCREEN          equ #4000
SCREEN_ATTR     equ #5800
FONT            equ #3D00               ; буквы Бейсика 48: с пробела, по 8 байтов
INK_TEXT        equ #07                 ; белым по чёрному
INK_ERROR       equ #42                 ; ярко-красным
INK_CHOSEN      equ #28                 ; выбранная строка: чёрным по бирюзовому

ScreenClear:
        ld bc,PAGE1                     ; окно #4000 — страница экрана
        ld a,5
        out (c),a
        ld bc,PAGE0                     ; окно #0000 — ПЗУ Бейсика 48: в нём буквы
        ld a,ROM_BASIC48
        out (c),a
        ld bc,MEMCONFIG
        ld a,MEM_ROM
        out (c),a
        ld hl,SCREEN                    ; чистый чёрный экран
        ld de,SCREEN+1
        ld bc,SCREEN_ATTR-SCREEN
        ld (hl),l
        ldir
        ld (hl),INK_TEXT
        ld bc,767
        ldir
        ret

ScreenShow:
        ld bc,VPAGE
        ld a,5
        out (c),a
        ld bc,VCONFIG
        ld a,VID_ZX
        out (c),a
        ret

Print:
        ld a,(hl)
        inc hl
        or a
        ret z
        push hl
        push de
        ld l,a                          ; буква: FONT + (код − 32) × 8
        ld h,0
        add hl,hl
        add hl,hl
        add hl,hl
        ld bc,FONT-32*8
        add hl,bc
        ld b,8
.row:
        ld a,(hl)
        ld (de),a
        inc hl
        inc d                           ; следующая строка точек буквы
        djnz .row
        pop de
        pop hl
        inc de
        jr Print
