; Драйвер блочного устройства «карта SD Evo» для резидента коммандера VDAC4.
;
; ОТКУДА. Это слой SD из драйвера FAT32 для ZX Evolution (shared/fat32/ports/sdzc.asm, автор
; Andrew Lazarev, лицензия MIT — shared/fat32/LICENSE): обмен с картой через Z-Controller, порты
; #57 (данные SPI) и #77 (выбор устройства), без DMA. Взят только он: FAT в резиденте нет —
; папки и файлы разбирает ESP, а Z80 умеет одно: «прочитай сектор N», «запиши сектор N».
;
; ЧТО ИЗМЕНЕНО против исходника (и только это):
;   1. нет ORG, DEVICE и SAVEBIN — файл включается прямо в код резидента (INCLUDE);
;   2. SD_READ не проверяет CRC16 сектора сам, а кладёт два байта CRC, присланные картой, по
;      адресу (SD_CRC_PTR) и сдвигает его на 2. Таблицы CRC (512 байтов) поэтому тоже нет.
;      Проверяет сумму ESP: ей это ничего не стоит, а защищён весь путь до неё.
;
; ВХОДЫ (как в исходнике):
;   SD_INIT  — A = 0: найти и включить карту. Выход: A = 0 — готова, иначе код ошибки.
;   SD_READ  — DE:HL = номер сектора (LBA), BC = буфер 512 байтов. Выход: A = 0 — прочитан.
;   SD_WRITE — так же, сектор из буфера — на карту.
;   SD_SYNC  — дождаться, пока карта закончит запись.
;   SD_READ_REG — A = 9 или 10: регистр карты CSD (размер, вид) или CID (изготовитель, серийный номер) —
;              16 байтов по адресу BC. Добавлено 22.12.2026 для агента ОС; кто не зовёт, в того не попадает.
; Коды ошибок: #E1 — карта не ответила вовремя, #E2 — ответила не то, #E3 — номер сектора за
; пределом (у старых карт SDSC адрес — в байтах, 32 бита).
;
; Стиль (прописные мнемоники, несколько команд в строке через запятую) оставлен как в
; исходнике: так правки автора драйвера легче переносить.

SD_DATA EQU #0057
SD_CONF EQU #0077
SD_ERROR_TIMEOUT EQU #E1
SD_ERROR_REPLY   EQU #E2
SD_ERROR_RANGE   EQU #E3
SD_ERROR_CRC     EQU #E4

SD_INIT:
        OR A
        LD A,1
        JR Z,.unit
        LD A,11
.unit:
        LD (SD_SELECT+1),A
        XOR A
        LD (SD_BLOCK_ADDRESS),A
        LD (SD_V2),A
        LD (SD_MMC),A
        CALL SD_DESELECT
        LD BC,SD_DATA,DE,80
.clock:
        LD A,#FF
        OUT (C),A
        DEC DE
        LD A,D:OR E
        JR NZ,.clock
        LD HL,256
        LD (SD_RETRIES),HL
.idle:
        LD A,0,DE,0,HL,0
        CALL SD_COMMAND
        CP 1
        JR Z,.version
        CALL SD_RETRY
        JR NZ,.idle
        JP SD_TIMEOUT
.version:
        LD A,8,DE,0,HL,#01AA
        CALL SD_COMMAND
        JP C,SD_FAILED
        BIT 2,A
        JR NZ,.old_card
        CP 1
        JP NZ,SD_BAD_REPLY
        LD BC,SD_DATA
        IN A,(C)
        IN A,(C)
        IN H,(C)
        IN L,(C)
        LD DE,#01AA
        OR A:SBC HL,DE
        JP NZ,SD_BAD_REPLY
        LD A,1
        LD (SD_V2),A
.old_card:
        LD HL,8000
        LD (SD_RETRIES),HL
.activate:
        LD A,(SD_MMC)
        OR A
        JR NZ,.mmc
        LD A,55,DE,0,HL,0
        CALL SD_COMMAND
        JP C,SD_FAILED
        BIT 2,A
        JR Z,.acmd
        LD A,1
        LD (SD_MMC),A
.mmc:
        LD A,1,DE,0,HL,0
        CALL SD_COMMAND
        JR .activation_reply
.acmd:
        LD A,(SD_V2)
        OR A
        LD DE,0
        JR Z,.argument
        LD D,#40
.argument:
        LD A,41,HL,0
        CALL SD_COMMAND
.activation_reply:
        JP C,SD_FAILED
        OR A
        JR Z,.active
        CP 1
        JP NZ,SD_BAD_REPLY
        CALL SD_RETRY
        JR NZ,.activate
        JP SD_TIMEOUT
.active:
        LD A,(SD_V2)
        OR A
        JR Z,.byte_mode
        LD A,58,DE,0,HL,0
        CALL SD_COMMAND
        JP C,SD_FAILED
        OR A
        JP NZ,SD_BAD_REPLY
        LD BC,SD_DATA
        IN A,(C)
        LD D,A
        IN A,(C)
        IN A,(C)
        IN A,(C)
        BIT 6,D
        JR Z,.byte_mode
        LD A,1
        LD (SD_BLOCK_ADDRESS),A
        JR SD_SUCCESS
.byte_mode:
        LD A,16,DE,0,HL,512
        CALL SD_COMMAND
        JP C,SD_FAILED
        OR A
        JP NZ,SD_BAD_REPLY
        JR SD_SUCCESS

SD_RETRY:
        LD HL,(SD_RETRIES)
        DEC HL
        LD (SD_RETRIES),HL
        LD A,H:OR L
        RET

; На входе DE:HL=LBA, BC=буфер. Для SDSC переводим LBA в байтовый адрес.
SD_ADDRESS:
        LD (SD_BUFFER),BC
        LD A,(SD_BLOCK_ADDRESS)
        OR A
        RET NZ
        LD B,9
.shift:
        ADD HL,HL
        RL E:RL D
        JR C,.range
        DJNZ .shift
        XOR A
        RET
.range:
        LD A,SD_ERROR_RANGE
        SCF
        RET
SD_READ:
        CALL SD_ADDRESS
        RET C
        LD A,17
        CALL SD_COMMAND
        JR C,SD_FAILED
        OR A
        JP NZ,SD_BAD_REPLY
        CALL SD_WAIT_TOKEN
        JR C,SD_FAILED
        CP #FE
        JP NZ,SD_BAD_REPLY
        LD HL,(SD_BUFFER)
        LD BC,SD_DATA
        INIR
        INIR
        IN D,(C)                        ; CRC16 блока от карты: старший байт,
        IN E,(C)                        ; младший
        ; Сумму Z80 не считает (это ~40 тысяч тактов на сектор): два байта от карты
        ; уходят в ESP вместе с сектором, и сверяет их ESP. Так сумма защищает сектор
        ; на всём пути «карта → Z80 → DMA → ESP», а Z80 на неё не тратит ничего.
        LD HL,(SD_CRC_PTR)
        LD (HL),D
        INC HL
        LD (HL),E
        INC HL
        LD (SD_CRC_PTR),HL
SD_SUCCESS:
        XOR A
SD_FAILED:
        PUSH AF
        CALL SD_DESELECT
        POP AF
        OR A
        RET
SD_WRITE:
        CALL SD_ADDRESS
        RET C
        LD A,24
        CALL SD_COMMAND
        JR C,SD_FAILED
        OR A
        JR NZ,SD_BAD_REPLY
        LD BC,SD_DATA,A,#FE
        OUT (C),A
        LD HL,(SD_BUFFER)
        OTIR
        OTIR
        LD A,#FF
        OUT (C),A
        OUT (C),A
        CALL SD_WAIT_TOKEN
        JR C,SD_FAILED
        AND #1F
        CP 5
        JR NZ,SD_BAD_REPLY
        CALL SD_WAIT_READY
        JR C,SD_FAILED
        ; «Принято» и конец занятости не подтверждают программирование
        ; сектора: его ошибку карта сообщает только в статусе (CMD13, R2).
        ; Прежде такая запись считалась удачной.
        LD A,13,DE,0,HL,0
        CALL SD_COMMAND
        JR C,SD_FAILED
        LD E,A
        IN A,(C)                        ; второй байт R2
        OR E
        JR NZ,SD_BAD_REPLY
        JR SD_SUCCESS
SD_SYNC:
        CALL SD_SELECT_CARD
        JR C,SD_FAILED
        JR SD_SUCCESS
SD_BAD_REPLY:
        LD A,SD_ERROR_REPLY
        JR SD_FAILED
SD_TIMEOUT:
        LD A,SD_ERROR_TIMEOUT
        JR SD_FAILED

SD_DESELECT:
        LD BC,SD_CONF,A,3
        OUT (C),A
        LD BC,SD_DATA,A,#FF
        OUT (C),A
        RET
SD_SELECT_CARD:
        LD BC,SD_CONF
SD_SELECT:
        LD A,1
        OUT (C),A
        LD BC,SD_DATA,A,#FF
        OUT (C),A
        JP SD_WAIT_READY

; Команда A, аргумент DE:HL. Ответ R1 в A, CF=1 только при тайм-ауте.
SD_COMMAND:
        LD (SD_COMMAND_BYTE),A
        PUSH DE,HL
        CALL SD_DESELECT
        CALL SD_SELECT_CARD
        POP HL,DE
        RET C
        LD BC,SD_DATA
        LD A,(SD_COMMAND_BYTE)
        OR #40
        OUT (C),A
        OUT (C),D
        OUT (C),E
        OUT (C),H
        OUT (C),L
        LD A,(SD_COMMAND_BYTE)
        LD D,#95
        OR A
        JR Z,.crc
        LD D,#87
        CP 8
        JR Z,.crc
        LD D,#FF
.crc:
        OUT (C),D
        LD D,16
.response:
        IN A,(C)
        BIT 7,A
        JR Z,.ready
        DEC D
        JR NZ,.response
        LD A,SD_ERROR_TIMEOUT
        SCF
        RET
.ready:
        OR A
        RET
SD_WAIT_READY:
        LD HL,0
        LD BC,SD_DATA
.loop:
        IN A,(C)
        CP #FF
        JR Z,.ready
        DEC HL
        LD A,H:OR L
        JR NZ,.loop
        LD A,SD_ERROR_TIMEOUT
        SCF
        RET
.ready:
        XOR A
        RET
SD_WAIT_TOKEN:
        LD HL,0
        LD BC,SD_DATA
.loop:
        IN A,(C)
        CP #FF
        JR NZ,.ready
        DEC HL
        LD A,H:OR L
        JR NZ,.loop
        LD A,SD_ERROR_TIMEOUT
        SCF
        RET
.ready:
        OR A
        RET

        IFUSED SD_READ_REG
SD_READ_REG:
        LD (SD_BUFFER),BC
        LD DE,0,HL,0
        CALL SD_COMMAND
        JP C,SD_FAILED
        OR A
        JP NZ,SD_BAD_REPLY
        CALL SD_WAIT_TOKEN
        JP C,SD_FAILED
        CP #FE
        JP NZ,SD_BAD_REPLY
        LD HL,(SD_BUFFER)
        LD BC,#1000|SD_DATA             ; 16 байтов
        INIR
        IN A,(C)                        ; два байта CRC
        IN A,(C)
        JP SD_SUCCESS
        ENDIF

SD_BUFFER: DS 2
SD_RETRIES: DS 2
SD_BLOCK_ADDRESS: DB 0
SD_V2: DB 0
SD_MMC: DB 0
SD_COMMAND_BYTE: DB 0
SD_CRC_PTR: DW 0                        ; куда SD_READ кладёт два байта CRC сектора (и сдвигает)
