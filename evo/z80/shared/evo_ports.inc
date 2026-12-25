; Порты TS-Conf и их значения — общие имена для программ Z80 проекта VDAC4.
;
; Порт TS-Conf — 16 разрядов: младший байт всегда #AF, старший — номер регистра. Поэтому пишут так:
; ld bc,PAGE3 / out (c),a. Память Evo — 256 страниц по 16 КБ, процессор видит четыре из них — через
; окна #0000, #4000, #8000 и #C000; какая страница в каком окне, говорят PAGE0…PAGE3.

VCONFIG         equ #00AF               ; видеорежим; разряд 2 (#04) — изображение VDAC4 (M_SEL)
VID_ZX          equ #00                 ; VCONFIG: экран ZX 256×192, монитор — Evo
VID_VDAC        equ #04                 ; VCONFIG: монитор — VDAC4
PAGE3           equ #13AF               ; страница окна #C000
MEMCONFIG       equ #21AF               ; TS-Conf: что в окне #0000 (ПЗУ или ОЗУ)
PAGE0           equ #10AF               ; страница окна #0000
PAGE1           equ #11AF               ; окна #4000
PAGE2           equ #12AF               ; окна #8000
SYSCONFIG       equ #20AF               ; частота процессора: разряды 0–1
CACHECONF       equ #2BAF               ; кэш процессора
VPAGE           equ #01AF               ; страница экрана
DMANUM          equ #28AF               ; число блоков DMA (WC обнуляет перед запуском)
HSINT           equ #22AF               ; где в кадре возникает прерывание: такт строки (0…223)
VSINTL          equ #23AF               ; и строка (0…319), младший байт
VSINTH          equ #24AF               ; старший
INTMASK         equ #2AAF               ; какие прерывания разрешены: разряд 0 — кадровое
PORT_EFF7       equ #EFF7               ; порт Пентагона: WC пишет 0 (турбо и прочее выключено)
MEM_W0RAM       equ #0E                 ; MEMCONFIG: W0RAM | W0MAP_N | W0WE — в окне #0000 ОЗУ
                                        ; страницы PAGE0, писать можно
MEM_ROM         equ #01                 ; MEMCONFIG: ROM128, в окне #0000 ПЗУ (как оставляет WC)
ROM_BASIC48     equ 3                   ; страница ПЗУ «Бейсик 48» (у WC — BASIC48 = %11)
VID_OFF         equ #30                 ; VCONFIG: только бордюр (NOGFX | NOTSU), M_SEL = 0
