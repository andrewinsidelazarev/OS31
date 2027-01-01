; Клавиатура и мышь Evo — кадрами в ESP. Общая часть программ Z80, которые служат ESP: резидента
; коммандера (Commander/z80/cmd_res.asm) и агента ОС OS.SPG (evo/z80/os.asm). До
; 22.12.2026 этот код лежал в cmd_res.asm; на плате проверен им (18–20.12.2026).
; Тот, кто включает, даёт код кадра C_INPUT и зовёт InputPoll, когда делать больше нечего.

PS2_DRAIN       equ 24                  ; байтов PS/2 за опрос — не больше (очередь AVR — 16)
INPUT_GAP       equ 8                   ; опросов между кадрами ввода, если двигалась только мышь

; --- клавиатура и мышь ----------------------------------------------------------------------
; C_INPUT: [джойстик Kempston][кнопки мыши][X мыши][Y мыши][байты PS/2 — 0…PS2_DRAIN].
;
; Клавиатура — только очередь скан-кодов PS/2 (набор 2) контроллера AVR Evo; матрица ZX не
; читается (на ней нет Esc и половины клавиш). Регистры Gluk: #EFF7 = #80 открывает их (чип
; общий с часами — поэтому на каждый опрос), #DFF7 — номер, #BFF7 — данные. Первый опрос
; включает очередь: #0C = 1 (сброс буфера), #F0 = 2 (приём с клавиатуры). Дальше #F0 —
; очередной байт: 0 — пусто, #FF — очередь переполнилась, иначе код с приставками E0
; (расширенная клавиша) и F0 (отпускание). Байты уходят как есть: раскладку, русский и
; английский, сочетания клавиш разбирает ESP.
;
; Мышь Kempston (её тоже ведёт AVR): #FADF — кнопки (бит 0 левая, 1 правая, 2 средняя;
; нажатая — 0; разряды 7–4 — колесо), #FBDF — X (растёт вправо), #FFDF — Y (растёт вверх).
; X и Y — счётчики по модулю 256; без мыши все три порта дают #FF. Байты уходят как есть:
; разность с прошлым кадром считает ESP, и потерянный кадр движения не теряет.
;
; Кадр шлётся, если пришли байты клавиатуры, — сразу; если изменилась только мышь или
; джойстик — не чаще раза в INPUT_GAP опросов (мышь в движении меняется на каждом опросе, а
; гнать кадры сплошным потоком незачем).
InputPoll:
        ld hl,InBuf
        in a,(#1F)                      ; джойстик Kempston; #FF — его нет
        cp #FF
        jr nz,.joy
        xor a
.joy:
        and 31
        ld (hl),a
        inc hl
        ld bc,#FADF                     ; кнопки и колесо
        in a,(c)
        ld (hl),a
        inc hl
        inc b                           ; #FBDF — X
        in a,(c)
        ld (hl),a
        inc hl
        ld b,#FF                        ; #FFDF — Y
        in a,(c)
        ld (hl),a
        inc hl
        ld a,(InKept)                   ; байты клавиатуры, которые в прошлый раз уйти не смогли, уже лежат здесь
        ld e,a
        ld d,0
        add hl,de
        ld a,PS2_DRAIN
        sub e
        ld e,a                          ; на столько байтов место ещё есть
        call Ps2Open
        ld a,e
        or a
        jr z,.send
.drain:
        in a,(c)
        or a
        jr z,.drained                   ; очередь пуста
        ld (hl),a
        inc hl
        dec e
        jr nz,.drain
.drained:
        ld a,e
        cp PS2_DRAIN
        jr nz,.send                     ; байты клавиатуры есть — слать сразу
        ; клавиатура молчит: изменились ли джойстик и мышь против прошлого кадра?
        push hl
        ld hl,InBuf
        ld de,InLast
        ld b,4
.compare:
        ld a,(de)
        cp (hl)
        jr nz,.changed
        inc hl
        inc de
        djnz .compare
        pop hl
        ld a,(InWait)                   ; ничего нового: счёт паузы всё равно идёт к нулю
        or a
        ret z
        dec a
        ld (InWait),a
        ret
.changed:
        pop hl
        ld a,(InWait)
        or a
        jr z,.send
        dec a                           ; рано: прошлый кадр ушёл только что
        ld (InWait),a
        ret
.send:
        ld a,INPUT_GAP
        ld (InWait),a
        ld de,InBuf
        or a
        sbc hl,de
        ld b,h
        ld c,l                          ; длина кадра
        ld a,l
        sub 4
        ld (InKept),a                   ; пока кадр не ушёл, байты клавиатуры — наш долг: второй раз AVR их не даст
        ld hl,InBuf
        push hl
        ld a,C_INPUT
        call Proto_Send
        pop hl
        ret c                           ; не ушёл: и отпущенная клавиша, и кнопки мыши уйдут следующим кадром
        xor a
        ld (InKept),a
        ld de,InLast                    ; что ушло — запомнить для сравнения
        ld bc,4
        ldir
        ret

; Очередь PS/2 AVR: открыть регистры Gluk, в первый раз — сброс буфера и приём с клавиатуры.
; Выход: BC = #BFF7, выбран #F0 — IN A,(C) даёт очередной байт (0 — пусто). HL, DE не портит.
Ps2Open:
        ld bc,#EFF7
        ld a,#80
        out (c),a
        ld a,(Ps2Ready)
        or a
        jr nz,.queue
        inc a
        ld (Ps2Ready),a
        ld b,#DF
        ld a,#0C
        out (c),a
        ld b,#BF
        ld a,1                          ; сброс буфера
        out (c),a
        ld b,#DF
        ld a,#F0
        out (c),a
        ld b,#BF
        ld a,2                          ; приём с клавиатуры
        out (c),a
.queue:
        ld b,#DF
        ld a,#F0
        out (c),a
        ld b,#BF
        ret

Ps2Ready:       db 0                    ; очередь PS/2 AVR включена
InKept:         db 0                    ; сколько байтов клавиатуры в InBuf ещё не ушло
InWait:         db 0                    ; опросов до следующего кадра «только мышь»
InLast:         db #FF,#FF,#FF,#FF      ; джойстик и мышь прошлого кадра
InBuf:          ds 4+PS2_DRAIN
