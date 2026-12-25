; Текстовый экран Evo для агента ОС (os.asm): приказ TEXT. На нём ОС показывает свою консоль.
;
; ЧТО ЭТО. У TS-Conf есть текстовый режим: 80 букв в строке, 30 строк, у каждой буквы — свой цвет и свой фон.
; Рисует буквы само железо, программе остаётся положить в память их коды. Экран — страница памяти, 64 строки по
; 256 байтов: 128 кодов букв, за ними 128 байтов цвета (младшая половина байта — буква, старшая — фон, цвета обычные
; для Spectrum). Начертания букв, по 8 байтов на каждую, — в соседней странице (номер экрана XOR 1).
; Кодировка — CP866: латиница, кириллица, рамки.
;
; ПРОКРУТКА. Видно 30 строк из 64, а с какой начинать, говорит регистр GYOFFS (в точках). За последней строкой снова идёт
; первая. Поэтому, чтобы сдвинуть экран на строку, ОС дописывает новую и меняет одно число: перекладывать буквы не
; надо. Менять его посреди кадра нельзя — экран на миг дёрнется; ждём начала следующего кадра.
;
; ЧТО НА ЭКРАНЕ, РЕШАЕТ ESP. Агент не знает ни о строке ввода, ни о том, где курсор: он кладёт буквы, куда велено.
;
; ДАННЫЕ ПРИКАЗА — шаги подряд (evo/PROTOCOL.md):
;   00 [цвет]                                      включить текстовый экран и очистить его этим цветом;
;   01 [строка][столбец][цвет][сколько][буквы…]    написать;
;   02 [строка]                                    какая строка — верхняя на экране.
; Шаги 01 и 02 без включённого экрана — отказ ERR_ORDER: ESP включит его и нарисует всё заново.

GXOFFSL         equ #02AF               ; сдвиг картинки: по горизонтали, младший и старший байты,
GYOFFSL         equ #04AF               ; и по вертикали; старшие — на порт дальше (#03AF, #05AF)
VID_TEXT        equ #83                 ; VCONFIG: 320×240, текст; монитор — Evo
TXT_ROWS        equ 64
TXT_WIDTH       equ 128                 ; букв в строке памяти (видно 80)
TXT_AT          equ #C000               ; где страница экрана, пока с ней работаем

; Приказ TEXT. Вход: HL — данные, BC — их длина. Выход: A — итог.
DoText:
        ld a,(SpgPage3)
        ld (.window+1),a
        ld a,TXT_PAGE
        call TextWindow
        call .steps
        push af
.window:
        ld a,0                          ; окно #C000 — как было
        call TextWindow
        pop af
        ret

.steps:
        ld a,b
        or c
        ret z                           ; шаги кончились: A = 0 — исполнено
        call .byte
        or a
        jp z,.open
        ld e,a
        ld a,(VidEvo)                   ; остальное — только на включённом экране
        cp VID_TEXT
        jr nz,.bad
        dec e
        jr z,.write
        dec e
        jr z,.top
.bad:
        ld a,ERR_ORDER
        ret

; Следующий байт данных — в A. Кончились — CF=1.
.byte:
        ld a,b
        or c
        scf
        ret z
        ld a,(hl)
        inc hl
        dec bc
        or a
        ret

.top:
        call .byte
        jr c,.bad
        cp TXT_ROWS
        jr nc,.bad
        push bc
        ld bc,FrameCount                ; дождаться начала кадра
        ld d,a
        ld a,(bc)
        ld e,a
.frame:
        ld a,(bc)
        cp e
        jr z,.frame
        ld a,d
        add a,a                         ; строка × 8: девять разрядов, старший уходит в CF
        add a,a
        add a,a
        ld bc,GYOFFSL
        out (c),a
        ld a,0
        adc a,a
        inc b
        out (c),a
        pop bc
        jp .steps

.write:
        call .byte
        jr c,.bad
        cp TXT_ROWS
        jr nc,.bad
        or high TXT_AT
        ld d,a                          ; DE — место первой буквы
        call .byte
        jr c,.bad
        ld e,a
        call .byte
        jr c,.bad
        ld (.colour+1),a
        call .byte
        jr c,.bad
        or a
        jr z,.bad
        ld (.count+1),a
        push hl                         ; хватает ли данных: BC — сколько осталось, A — сколько надо
        ld h,b
        ld l,c
        ld c,a
        ld b,0
        add a,e                         ; и не вылезает ли строка за край
        jr c,.tail
        cp TXT_WIDTH+1
        jr nc,.tail
        or a
        sbc hl,bc
        jr nc,.fits
.tail:
        pop hl
        jr .bad
.fits:
        ex (sp),hl                      ; HL — буквы, на стеке — сколько данных останется после них
        push de
        ldir
        pop de
        set 7,e                         ; цвета — на 128 байтов дальше
.count:
        ld b,0
.colour:
        ld a,0
.paint:
        ld (de),a
        inc e
        djnz .paint
        pop bc
        jp .steps

.open:
        call .byte
        jp c,.bad
        push hl
        push bc
        push af
        ld a,TXT_PAGE xor 1
        call TextWindow
        ld hl,TextFont
        ld de,TXT_AT
        ld bc,TextFontEnd-TextFont
        ldir
        ld a,TXT_PAGE
        call TextWindow
        ld hl,TXT_AT                    ; первая строка: пробелы и цвет,
        ld b,TXT_WIDTH
.spaces:
        ld (hl),' '
        inc hl
        djnz .spaces
        pop af
        ld b,TXT_WIDTH
.colours:
        ld (hl),a
        inc hl
        djnz .colours
        ex de,hl                        ; остальные — её копии
        ld hl,TXT_AT
        ld bc,(TXT_ROWS-1)*256
        ldir
        call TextOffsets
        ld bc,VPAGE
        ld a,TXT_PAGE
        out (c),a
        ld a,VID_TEXT
        ld (VidEvo),a
        ld a,(ScreenVdac)               ; монитор у VDAC4 — экран готов, а покажется потом
        or a
        jr nz,.opened
        ld bc,VCONFIG
        ld a,VID_TEXT
        out (c),a
.opened:
        pop bc
        pop hl
        jp .steps

; Убрать текстовый экран: дальше Evo показывает обычный. Не был включён — ничего не трогать. VCONFIG пишет тот, кто зовёт.
TextOff:
        ld hl,VidEvo
        ld a,(hl)
        cp VID_TEXT
        ret nz
        ld (hl),VID_ZX
        ld bc,VPAGE
        ld a,5
        out (c),a
; Сдвигов нет.
TextOffsets:
        ld bc,GXOFFSL
        xor a
        out (c),a
        inc b
        out (c),a
        inc b                           ; GYOFFSL
        out (c),a
        inc b
        out (c),a
        ret

; Страница A — в окно #C000 (сначала ячейка, потом порт: прерывание вернёт окно по ячейке). Сохраняет всё, кроме A.
TextWindow:
        push bc
        ld (SpgPage3),a
        ld bc,PAGE3
        out (c),a
        pop bc
        ret

VidEvo:         db VID_ZX               ; VCONFIG экрана Evo: обычный или текстовый
ScreenVdac:     db 0                    ; 1 — монитор у VDAC4
TextFont:       INCBIN "font866.bin"    ; буквы 8×8, CP866 — те же, что у ZiFi SPG (Network/ZiFi SPG/_spg/fonts)
TextFontEnd:
        ASSERT TextFontEnd-TextFont == 2048
