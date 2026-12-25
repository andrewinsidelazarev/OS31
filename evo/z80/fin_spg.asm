; Последний шаг запуска SPG — готовый код для службы evorun (os/modules/evorun).
;
; Шаг этот уже есть и проверен на плате: LdrFinal в общем загрузчике SPG (shared/z80/spg_load.asm). Там же лежат и
; распаковщики Wild Commander. Здесь загрузчик собирается ради них: build.py вырезает из результата куски —
; LdrCode, MlzCode и HrustCode — и раскладывает их так, как они стоят в странице LDR_PAGE: на #0000, #0D00 и #0E00.
; Чтением файла и блоками занята ОС, поэтому на месте чтения секторов — пустышки: до них дело не доходит.
;
; Четвёртый кусок — свой, SpreadCode, на #0C00: с него ОС и начинает. Программе бывают нужны страницы, в которых до
; запуска живёт сама OS.SPG (#E8…#EF). Их содержимое ждёт в свободных страницах, а Spread переносит его на место: теперь
; OS.SPG уже не нужна. Какие страницы свободны, у каждой программы своё, поэтому номера вписывает служба evorun.

        ORG #8000
SHADOW2         equ #F6                 ; тень страницы 2 (то же число, что в file_runs.asm)

RunsStart:
ReadSectors:
Fail:
        ret

        INCLUDE "evo_ports.inc"
        INCLUDE "spg_load.asm"

SPREAD_AT       equ #0C00
SPREAD_MAX      equ 8                   ; столько рабочих страниц у OS.SPG (OWN_FIRST…OWN_LAST в os.asm)

SpreadCode:
        DISP SPREAD_AT
        dw LdrFinal.from2,LdrFinal.from5 ; где в последнем шаге стоят номера теней страниц 2 и 5
SpreadCount:                            ; сколько страниц перенести и пары: откуда, куда
        db 0
SpreadPairs:
        ds SPREAD_MAX*2
Spread:
        ld ix,SpreadPairs
.next:
        ld hl,SpreadCount               ; окно #0000 — ОЗУ: считать можно прямо здесь
        ld a,(hl)
        or a
        jp z,LdrFinal
        dec (hl)
        ld bc,PAGE2                     ; откуда — в окно #8000. Страница 2 с агентом из него ушла, поэтому без стека
        ld a,(ix+0)
        out (c),a
        ld b,high PAGE3                 ; куда — в окно #C000
        ld a,(ix+1)
        out (c),a
        inc ix
        inc ix
        ld hl,#8000
        ld de,#C000
        ld bc,#4000
        ldir
        jr .next
        ENT
SpreadCodeEnd:
        ASSERT LdrCodeEnd-LdrCode <= SPREAD_AT && SpreadCodeEnd-SpreadCode <= LDR_MLZ-SPREAD_AT
