; Диски Evo для агента ОС (os.asm): какое устройство выбрано и что с ним.
;
; Устройств шесть, и ESP работает со всеми вперемешку, а драйверов два (drv_sd.asm, drv_ide.asm), и каждый
; помнит одно устройство. Поэтому при переходе на другое состояние прежнего прячется в таблицу
; DevSaved, а состояние нового достаётся оттуда. Номера устройств — как в NVRAM (bootdev.asm).
;
; Включается устройство при первом обращении и заново — после любой ошибки: карту могли вынуть.

SPG_DEV_READ    equ DevRead             ; чтение файла WC (file_runs.asm) — с того же устройства
SPG_DEV_INIT    equ DevInit
SPG_DEV_STATE   equ DevState
BLK_READ        equ DevRead

; Выбрать устройство A и включить, если надо. Выход: A = 0 — готово, иначе код отказа.
BLK_OPEN:
        cp BOOT_DEVICES
        jr nc,DevNone
        ld hl,DevNow
        cp (hl)
        jr z,.selected
        push af
        call DevSlot                    ; состояние прежнего — в таблицу
        ld a,(DevState)
        ld (hl),a
        inc hl
        ld a,(SD_BLOCK_ADDRESS)
        ld (hl),a
        pop af
        ld (DevNow),a
        call DevSelect                  ; драйвер и порты нового
        call DevSlot                    ; и его состояние (флагов DevSlot не портит)
        ld a,(hl)
        ld (DevState),a
        inc hl
        ld a,(hl)
        ld (SD_BLOCK_ADDRESS),a
        ld a,(DevUnit)
        ld (IdeDrive),a                 ; драйверу IDE — байт выбора диска,
        or a                            ; драйверу SD — значение порта выбора карты
        ld a,1
        jr z,.card
        ld a,11
.card:
        ld (SD_SELECT+1),a
.selected:
        ld a,(DevKind)
        cp DEV_NONE                     ; RS-232 — не диск
        jr z,DevNone
        ld a,(DevState)
        or a
        ret z                           ; уже включено
        ld a,(DevKind)
        cp DEV_SD
        jr z,.start
        ld a,(DevUnit)                  ; диска IDE может и не быть: узнать сразу, а не ждать
        call IdeProbe
        or a
        jr nz,BLK_FAILED
.start:
        call DevInit
; Запомнить код ошибки A (0 — устройство готово). A сохраняет.
BLK_FAILED:
        ld (DevState),a
        ret
DevNone:
        ld a,ERR_NO_DEVICE
        ret

; HL — место выбранного устройства в DevSaved. Портит A, DE; флаги меняет.
DevSlot:
        ld a,(DevNow)
        add a,a
        ld e,a
        ld d,0
        ld hl,DevSaved
        add hl,de
        ret

; Записать сектор: DE:HL — номер, BC — откуда.
BLK_WRITE:
        ld a,(DevKind)
        cp DEV_SD
        jp z,SD_WRITE
        jp IdeWrite

; Прочитать сектор без суммы — только что записанный, для сверки: DE:HL — номер, BC — куда. Карта SD свой CRC отдаёт всегда
; (по SD_CRC_PTR), диск IDE читается без подсчёта суммы.
BLK_READ_BACK:
        ld a,(DevKind)
        cp DEV_SD
        jp z,DevRead
        jp IdeReadPlain

; SYNC: [устройство] — всё записанное дописать на диск.
DoSync:
        call DiskOrder
        ret nz
        ld a,(DevKind)
        cp DEV_SD
        jr z,.card
        call IdeFlush
        jr DiskDone
.card:
        call SD_SYNC
DiskDone:                               ; A — итог: ошибка — включить устройство заново
        or a
        ret z
        jr BLK_FAILED

; INFO: [устройство] → [вид][данные]. Запрос с подкомандой обрабатывает DoInfoExt (os_smart.asm).
DoInfo:
        call DiskOrder
        ret nz
        ld a,(DevKind)
        cp DEV_SD
        jr z,.card
        ld a,2                          ; вид 2 — диск IDE
        ld (AnsData),a
        ld hl,CrcScratch                ; сумма этого сектора никому не нужна
        ld (SD_CRC_PTR),hl
        ld bc,AnsData+1
        call IdeIdentify
        ld hl,AnsData+1+512
        jr .done
.card:
        ld a,1                          ; вид 1 — карта SD
        ld (AnsData),a
        ld a,(SD_BLOCK_ADDRESS)
        ld (AnsData+1),a
        ld a,9                          ; CSD: размер карты
        ld bc,AnsData+2
        call SD_READ_REG
        or a
        jr nz,DiskDone
        ld a,10                         ; CID: изготовитель и серийный номер
        ld bc,AnsData+2+16
        call SD_READ_REG
        ld hl,AnsData+2+32
.done:
        or a
        jr nz,DiskDone
        ld (AnsPtr),hl
        ret

; Общее начало SYNC и INFO: один байт — устройство. Выход: Z — оно включено, иначе A — итог приказа.
DiskOrder:
        dec bc
        ld a,b
        or c
        ld a,ERR_ORDER
        ret nz
        ld a,(hl)
        call BLK_OPEN
        or a
        ret

DevNow:         db BOOT_DEVICES         ; выбранное устройство; вначале — никакое (лишнее место таблицы)
DevState:       db #FF                  ; 0 — включено, иначе код ошибки (#FF — ещё не включали)
; По два байта на устройство: состояние, вид адреса карты SD
DevSaved:       db #FF,0, #FF,0, #FF,0, #FF,0, #FF,0, #FF,0, #FF,0
                db #FF,0                ; место «никакого устройства»
                ASSERT $-DevSaved == 2*(BOOT_DEVICES+1)
