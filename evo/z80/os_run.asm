; Запуск программ Evo — приказы PUT, FETCH, CALL и START (версия агента 0.3).
;
; ЗАЧЕМ. Игры и программы Evo лежат в файлах разных видов: SPG, hobeta ($C), образы дискет TRD и SCL. Агент этих видов
; не знает — правило «порты, а не форматы». Файл разбирает ОС на ESP, а агент умеет четыре простые вещи:
;   PUT   — положить присланные байты в страницу памяти;
;   FETCH — прочитать сектора диска Evo прямо в память: байты не ходят на ESP и обратно;
;   CALL  — вызвать подпрограмму, которую ESP уже положила в память (распаковщик MegaLZ или Hrust);
;   START — отдать Evo программе. Обратно агент уже не вернётся, в ОС возвращает сброс Evo.
; Новый вид файла — это правка ОС на ESP, а не агента. И пока не пришёл START, всё можно бросить: агент цел, экран ОС
; на месте, а ESP расскажет, что не вышло.
;
; ЧЕЙ ЧЕМ ЗАНЯТ. Программам нельзя давать то, на чём стоит сам агент: страницу 2 (код и стек) и рабочие страницы
; OWN_FIRST…OWN_LAST. Такой приказ получает отказ ERR_ORDER. Что должно лечь в страницу 2, ESP кладёт в другую страницу —
; «тень», а на место её переносит последний шаг: код, который ESP тоже прислала и который запускает START.
;
; ДАННЫЕ ПРИКАЗОВ (после номера; evo/PROTOCOL.md):
;   PUT   [страница][смещение LE16][байты…]                                           не длиннее 1020 байтов;
;   FETCH [устройство][сектор LE32][пропустить LE16][байтов LE16][страница][смещение LE16];
;   CALL  [страница #0000][страница #4000][страница #C000][адрес LE16][HL][DE][IX];
;   START [страница #0000][адрес LE16][разряды].

RUN_AT          equ #C000               ; память программ видна через это окно
FETCH_LEN       equ 12
CALL_LEN        equ 11
START_LEN       equ 4
START_VARS      equ #01                 ; разряд START: вернуть системные переменные Бейсика (sysvars.asm)
CALC_STACK      equ #2758               ; HL', как его оставляет ПЗУ: его ждут и WC, и Бейсик
SYS_IY          equ #5C3A               ; IY — на системные переменные Бейсика

; Можно ли отдать страницу A. Выход: CF=1 — нельзя, на ней стоит агент. A сохраняет.
RunPageOk:
        cp 2
        scf
        ret z
        cp OWN_FIRST
        ccf
        ret nc                          ; ниже рабочих страниц агента
        cp OWN_LAST+1
        ret                             ; CF=1 — внутри них

RunBad:
        ld a,ERR_ORDER
        ret

; --- PUT -----------------------------------------------------------------------------------------
DoPut:
        ld a,b                          ; хоть один байт данных: длина не меньше четырёх
        or a
        jr nz,.long
        ld a,c
        cp 4
        jr c,RunBad
.long:
        ld a,(hl)
        inc hl
        call RunPageOk
        jr c,RunBad
        ld (.page+1),a
        ld e,(hl)
        inc hl
        ld d,(hl)
        inc hl
        dec bc
        dec bc
        dec bc
        push hl                         ; смещение + длина — не дальше конца страницы
        ld h,d
        ld l,e
        add hl,bc
        jr c,.beyond
        dec hl                          ; место последнего байта
        ld a,h
        cp #40
        jr nc,.beyond
        pop hl
        set 7,d                         ; смещение → адрес в окне #C000
        set 6,d
        ld a,(SpgPage3)
        push af
.page:
        ld a,0
        call TextWindow
        ldir
        pop af                          ; окно — как было
        call TextWindow
        xor a
        ret
.beyond:
        pop hl
        jr RunBad

; --- FETCH ---------------------------------------------------------------------------------------
; Первые «пропустить» байтов не нужны: данные файла редко начинаются с начала сектора. Страница кончилась — чтение идёт
; дальше в следующую. Сектор, который ложится на место целиком, читается сразу туда; остальные — через буфер.
; Суммы секторов здесь никто не сверяет (так же и у WC): чтобы их проверить, байты должны побывать на ESP.
DoFetch:
        ld a,c
        xor FETCH_LEN
        or b
        jr nz,RunBad
        ld a,(hl)
        inc hl
        ld (.device+1),a
        ld de,CurLba                    ; номер сектора — туда, где его двигает NextSector (file_runs.asm)
        ld bc,4
        ldir
        ld de,FetchSkip                 ; остальное — подряд, как в приказе
        ld bc,FETCH_LEN-5
        ldir
        ld a,(FetchSkip+1)              ; пропустить — меньше сектора
        cp 2
        jr nc,RunBad
        ld hl,(FetchLeft)               ; байтов — от 1 до 16384
        ld a,h
        or l
        jr z,RunBad
        dec hl
        ld a,h
        cp #40
        jr nc,RunBad
        ld a,(FetchAt+1)                ; смещение — внутри страницы
        cp #40
        jr nc,RunBad
        ld a,(FetchPage)
        call RunPageOk
        jr c,RunBad
.device:
        ld a,0
        call BLK_OPEN
        or a
        ret nz
        ld a,(SpgPage3)
        push af
        ld a,(FetchPage)
        call TextWindow
        call .sectors
        ld c,a
        pop af                          ; окно — как было
        call TextWindow
        ld a,c
        ret

.sectors:
        ld hl,(FetchLeft)
        ld a,h
        or l
        ret z                           ; всё на месте: A = 0
        ld de,(FetchSkip)
        ld a,d
        or e
        jr nz,.part                     ; начало сектора не нужно
        ld a,h
        cp 2
        jr c,.part                      ; нужен не весь сектор
        ld hl,(FetchAt)
        ld de,#4000-512+1
        or a
        sbc hl,de
        jr nc,.part                     ; сектор не влезает до конца страницы
        ld bc,(FetchAt)
        set 7,b
        set 6,b
        call .read
        ret nz
        ld bc,512
        call .moved
        jr nc,.sectors
        jp RunBad

.part:
        ld bc,AnsData                   ; буфер — место ответа: у FETCH данных в ответе нет
        call .read
        ret nz
        ld de,(FetchSkip)               ; нужного в этом секторе: 512 − пропустить,
        ld hl,512
        or a
        sbc hl,de
        ld bc,(FetchLeft)               ; но не больше, чем осталось
        or a
        sbc hl,bc
        jr nc,.have
        add hl,bc
        ld b,h
        ld c,l
.have:
        ld hl,AnsData
        add hl,de
        ld de,0
        ld (FetchSkip),de
.copy:
        ld (FetchPart),bc               ; BC байтов с HL — на место, кусками до конца страницы
        push hl
        ld de,(FetchAt)
        ld hl,#4000
        or a
        sbc hl,de
        sbc hl,bc                       ; (CF = 0: смещение меньше #4000)
        jr nc,.fits
        add hl,bc
        ld b,h
        ld c,l
.fits:
        pop hl
        set 7,d
        set 6,d
        push bc
        ldir
        pop bc
        push hl
        call .moved
        jr c,.no_page
        ld hl,(FetchPart)
        or a
        sbc hl,bc
        ld b,h
        ld c,l
        pop hl
        ld a,b
        or c
        jr nz,.copy
        jp .sectors
.no_page:
        pop hl
        jp RunBad

; Прочитать сектор CurLba по адресу BC и шагнуть к следующему. Выход: Z — прочитан, иначе A — код ошибки.
.read:
        ld hl,CrcScratch                ; сумма сектора не нужна
        ld (SD_CRC_PTR),hl
        ld hl,(CurLba)
        ld de,(CurLba+2)
        call BLK_READ
        or a
        jp nz,.failed
        call NextSector
        xor a
        ret
.failed:
        call BLK_FAILED                 ; следующий приказ включит устройство заново (A сохраняется)
        or a
        ret

; BC байтов легли на место: сдвинуть смещение и остаток; страница кончилась — взять следующую.
; Выход: CF=1 — следующую брать нельзя. BC сохраняет.
.moved:
        ld hl,(FetchLeft)
        or a
        sbc hl,bc
        ld (FetchLeft),hl
        ex de,hl
        ld hl,(FetchAt)
        add hl,bc
        ld (FetchAt),hl
        bit 6,h
        ret z                           ; CF = 0 после add: дальше #4000 смещение не уходит
        ld hl,0
        ld (FetchAt),hl
        ld a,d                          ; данных больше нет — и страница не нужна
        or e
        ret z
        ld a,(FetchPage)
        inc a
        scf
        ret z                           ; за страницей #FF ничего нет
        ld (FetchPage),a
        call RunPageOk
        ret c
        call TextWindow                 ; (флаги сохраняет)
        ret

FetchSkip:      dw 0                    ; эти четыре — в том же порядке, что в приказе
FetchLeft:      dw 0
FetchPage:      db 0
FetchAt:        dw 0
FetchPart:      dw 0                    ; сколько из буфера ещё не разложено

; --- CALL ----------------------------------------------------------------------------------------
; Окна на время вызова: #0000 — память (не ПЗУ), #4000 и #C000 — какие велено; #8000 — агент, там же и стек.
; Прерывания запрещены: чужой код может занять стек или запасные регистры.
DoCall:
        ld a,c
        xor CALL_LEN
        or b
        jp nz,RunBad
        push hl
        ld b,3                          ; все три страницы — не агента
.pages:
        ld a,(hl)
        inc hl
        call RunPageOk
        jr c,.refuse
        djnz .pages
        pop hl
        ld a,(SpgPage3)
        push af
        di
        ld a,(hl)
        inc hl
        ld bc,PAGE0                     ; сначала страница, потом сам переключатель: в окне #0000 — ОЗУ
        out (c),a
        ld bc,MEMCONFIG
        ld a,MEM_W0RAM
        out (c),a
        ld a,(hl)
        inc hl
        ld bc,PAGE1
        out (c),a
        ld a,(hl)
        inc hl
        call TextWindow
        ld de,.call+1                   ; адрес, HL, DE, IX — в команды ниже
        ldi
        ldi
        ld de,.hl+1
        ldi
        ldi
        ld de,.de+1
        ldi
        ldi
        ld de,.ix+2
        ldi
        ldi
.hl:
        ld hl,0
.de:
        ld de,0
.ix:
        ld ix,0
.call:
        call 0
        di
        exx                             ; запасные регистры и IY — как до вызова: их ждёт WC
        ld hl,CALC_STACK
        exx
        ld iy,SYS_IY
        ld bc,PAGE0                     ; окна — как у агента всегда: ПЗУ Бейсика 48, страница 5
        ld a,ROM_BASIC48
        out (c),a
        ld bc,MEMCONFIG
        ld a,MEM_ROM
        out (c),a
        ld bc,PAGE1
        ld a,5
        out (c),a
        pop af
        call TextWindow
        ei
        xor a
        ret
.refuse:
        pop hl
        jp RunBad

; --- START ---------------------------------------------------------------------------------------
; Ответ «исполнено» уходит до передачи управления: после неё отвечать некому. Код в странице окна #0000 получает Evo
; таким: прерывания запрещены, IM 1, I = #3F, на экране один чёрный бордюр (монитор — Evo), окна #4000 и #8000 —
; страницы 5 и 2, частота — 14 МГц, стек — ещё в странице агента. Остальное он готовит сам.
DoStart:
        ld a,c
        xor START_LEN
        or b
        jp nz,RunBad
        ld a,(hl)
        inc hl
        call RunPageOk
        jp c,RunBad
        ld (.page+1),a
        ld e,(hl)
        inc hl
        ld d,(hl)
        inc hl
        ld a,d
        cp #40                          ; адрес — в окне #0000
        jp nc,RunBad
        ld (.at+1),de
        ld a,(hl)
        cp START_VARS+1                 ; других разрядов нет
        jp nc,RunBad
        ld (.flags+1),a
        ld a,(AnsBuf)
        ld (DoneBuf),a
        call SndClose
        di
        xor a
        call RunDone
.flags:
        ld a,0
        rrca
        call c,SysRestore
        ld a,VID_OFF
        call EvoLeave
        xor a
        out (#FE),a
        ld bc,PAGE0
.page:
        ld a,0
        out (c),a
        ld bc,MEMCONFIG
        ld a,MEM_W0RAM
        out (c),a
.at:
        jp 0

; Агент уходит: текстовый экран убрать, прерывание — снова в начале кадра (агент двигал его ради музыки), режим
; прерываний — как у Бейсика. A — VCONFIG. Прерывания запрещены.
EvoLeave:
        push af
        call TextOff
        pop af
        ld bc,VCONFIG
        out (c),a
        ld bc,VSINTL
        xor a
        out (c),a
        inc b
        out (c),a
        ld a,#3F
        ld i,a
        im 1
        ret
