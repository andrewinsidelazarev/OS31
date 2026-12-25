; Запуск Wild Commander из /WC/BOOT.$C — когда /ZIFI/OS.SPG на диске нет (решение пользователя
; 22.12.2026).
;
; В корне диска лежит загрузчик ОС, поэтому TS-BIOS грузит его, а не WC; WC переехал в папку /WC/.
; Файл там тот же самый, что раньше лежал в корне: hobeta, загружается с #6011 и занимает
; #6011–#E010 — то есть и место самого загрузчика (#8000…). Поэтому:
;   1. файл читает HobRead (shared/z80/hob_load.asm): что должно лечь в страницу 2, — в тень;
;   2. последний шаг (WcFinal) исполняется в странице 5, по адресу #5B00: переносит тень в страницу 2,
;      возвращает частоту и передаёт управление WC.
;
; WC должен застать то же, что при запуске прямо из TS-BIOS: окна — страницы 5, 2, 0; частота и кэш
; — из NVRAM; стек под #6000. Экран, палитру, ПЗУ в окне #0000, системные переменные Бейсика, IY и
; второй набор регистров (HL' = #2758) загрузчик не трогает — они и так от TS-BIOS.
;
; ВХОД WcLoad: список кусков файла — в RunTable (FindFile). Обратно не возвращается; ошибка — на Fail.
; Агент ОС (os.asm) запускает WC по приказу ESP: файл он читает сам тем же HobRead, приводит Evo в то
; состояние, какое оставляет TS-BIOS, и переходит на WcStart. Прерывания в WcStart — запрещены.

NV_CPU_CLOCK    equ #B1                 ; ячейки NVRAM: частота (0 — 3,5, 1 — 7, 2 — 14 МГц)
NV_CPU_CACHE    equ #B3                 ; и кэш (0 или 1)
NV_LOCK128      equ #B8                 ; что делает порт #7FFD
WC_FINAL        equ #5B00               ; место последнего шага: буфер принтера Бейсика
WC_STACK        equ #6000

; Окно #0000 — как после TS-BIOS: ПЗУ Бейсика 48; порт #7FFD закрыт или открыт — как в настройках (ячейка
; NV_LOCK128). Нужно тому, кто показывал свой экран: screen.asm это окно меняет. Портит A, BC, E.
WcWindow0:
        ld a,NV_LOCK128
        call NvRead
        rrca
        rrca
        or MEM_ROM
        ld bc,MEMCONFIG
        out (c),a
        ld bc,PAGE0
        xor a
        out (c),a
        ret

WcLoad:
        call HobRead
WcStart:
        ld a,NV_CPU_CACHE               ; SYSCONFIG: разряды 0–1 — частота, разряд 2 — кэш
        call NvRead
        rlca
        rlca
        ld d,a
        ld a,NV_CPU_CLOCK
        call NvRead
        or d
        ld (WcClock),a
        ld hl,WcFinalCode
        ld de,WC_FINAL
        ld bc,WcFinalEnd-WcFinalCode
        ldir
        ld hl,(HobStart)
        ld a,(WcClock)
        ld sp,WC_STACK                  ; старый стек — в странице 2, она сейчас сменится
        jp WC_FINAL

; Собран для адреса #5B00 (DISP), лежит здесь. HL — адрес запуска, A — SYSCONFIG.
WcFinalCode:
        DISP WC_FINAL
WcFinal:
        push hl                         ; адрес запуска: его снимет ret
        push af
        ld bc,PAGE3                     ; тень (окно #C000) → страница 2 (окно #8000)
        ld a,SHADOW2
        out (c),a
        ld hl,#C000
        ld de,#8000
        ld bc,#4000
        ldir
        ld bc,PAGE3
        xor a
        out (c),a
        ld bc,SYSCONFIG
        pop af
        out (c),a
        ret
        ENT
WcFinalEnd:
        ASSERT WcFinalEnd-WcFinalCode <= #100

WcClock:        db 0
