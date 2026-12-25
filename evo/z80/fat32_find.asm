; FAT32 только для чтения: найти на диске файл в папке корня и список его секторов.
;
; ЗАЧЕМ СВОЙ КОД. Общий драйвер FAT32 (shared/fat32) умеет всё — и писать, и создавать файлы, — но
; занимает две страницы памяти. Загрузчику нужно одно: пройти две папки и цепочку одного файла.
;
; КАК УСТРОЕН FAT32 (сколько нужно здесь):
;   - сектор 0 диска — таблица разделов: 4 строки по 16 байтов с адреса 446; в строке байт 4 — вид
;     раздела (#0B и #0C — FAT32), байты 8–11 — его первый сектор;
;   - первый сектор раздела — BPB: сколько секторов в кластере, сколько секторов до таблицы FAT,
;     сколько таблиц и какой они длины, с какого кластера начинается корневая папка;
;   - данные лежат кластерами. Папка — тоже цепочка кластеров, а в ней — записи по 32 байта: имя
;     8+3 букв, признаки, первый кластер, размер. Длинные имена — отдельными записями с признаком
;     «метка тома»: нам хватает коротких, наши имена в них помещаются целиком;
;   - таблица FAT говорит, какой кластер идёт за каким: 4 байта на кластер, старшие 4 разряда не в
;     счёт, #0FFFFFF8 и больше — цепочка кончилась.
;
; КАКОЙ РАЗДЕЛ. Первый с FAT32, как у TS-BIOS (booter.asm, метка hdd): с него он и взял boot.$C. Нет
; там файла — смотрим следующие строки таблицы, потом — первую строку с любым видом раздела (так
; делает и TS-BIOS), потом — сектор 0: так размечен диск без таблицы разделов. Логические диски в
; расширенном разделе не ищем: TS-BIOS с них не грузится.
;
; ВХОД FindFile: устройство включено (bootdev.asm); HL — имя папки, DE — имя файла, по 11 букв, как на
; диске: 8 букв имени и 3 вида, дополненные пробелами. Выход: A = 0 — найден, список кусков в
; RunTable и RunsLeft (для SpgLoad и HobRead); иначе код причины FE_…

FE_READ         equ 1                   ; сектор не прочитался
FE_NO_FAT       equ 2                   ; раздела FAT32 нет
FE_NO_FILE      equ 3                   ; файла нет
FE_BAD_FILE     equ 4                   ; файл есть, но длина или цепочка негодные
FE_PIECES       equ 5                   ; файл раздроблен больше, чем на RUNS_MAX кусков

PART_TABLE      equ 446                 ; строки таблицы разделов
PART_FAT32      equ #0B
PART_FAT32_LBA  equ #0C
ATTR_LABEL      equ #08                 ; признак «метка тома» (и часть длинного имени)
ATTR_DIR        equ #10                 ; признак «папка»
DIR_CLUSTERS    equ 4096                ; больше кластеров в папке — цепочка замкнута в кольцо
MIN_SECTORS     equ 3                   ; короче не бывает: у SPG один заголовок — 2 сектора

FindFile:
        ld (DirName),hl
        ld (FileName),de
        ld (FindSp),sp                  ; ошибка из глубины — сразу сюда (FindFail)
        xor a
        ld (FatSeen),a
        ld (VolumeBad),a
        ld hl,#FFFF                     ; в FatBuf ещё ничего нет: такого сектора не бывает
        ld (FatCached),hl
        ld (FatCached+2),hl
        ld hl,0
        ld d,h
        ld e,l
        ld bc,MbrBuf
        call ReadOrFail
        ld ix,MbrBuf+PART_TABLE
        ld b,4
.part:
        ld a,(ix+4)
        cp PART_FAT32
        jr z,.fat
        cp PART_FAT32_LBA
        jr nz,.next
.fat:
        push bc
        push ix
        call TryPartition               ; возврат — только если файла здесь нет
        pop ix
        pop bc
.next:
        ld de,16
        add ix,de
        djnz .part
        ld ix,MbrBuf+PART_TABLE         ; первая строка: вид раздела мог быть и другим
        call TryPartition
        ld hl,0                         ; диск без таблицы разделов
        ld d,h
        ld e,l
        call TryVolume
        ld a,(FatSeen)
        or a
        ld a,FE_NO_FILE
        jr nz,FindFail
        ld a,(VolumeBad)                ; начало раздела не прочиталось — дело в устройстве
        or a
        ld a,FE_READ
        jr nz,FindFail
        ld a,FE_NO_FAT
FindFail:
        ld sp,(FindSp)
        or a
        ret

; Раздел из строки IX таблицы разделов
TryPartition:
        ld l,(ix+8)
        ld h,(ix+9)
        ld e,(ix+10)
        ld d,(ix+11)
; Раздел с сектора DE:HL. Нет FAT32 или файла — обычный возврат; файл найден — список кусков
; построен, и сразу выход из FindFile с A = 0. Первый сектор может не прочитаться и на исправном
; диске: без таблицы разделов в её «строках» лежит что попало, и номер сектора — за краем диска.
TryVolume:
        ld (DataLba),hl                 ; пока — начало раздела
        ld (DataLba+2),de
        ld bc,SecBuf
        call DevReadTry
        jr nc,.read
        ld a,1
        ld (VolumeBad),a
        ret
.read:
        ld hl,(SecBuf+11)               ; байтов в секторе — 512
        ld de,512
        or a
        sbc hl,de
        ret nz
        ld hl,(SecBuf+17)               ; у FAT32 эти два поля — нули: по ним его и отличают
        ld a,h                          ; от FAT12/16
        or l
        ret nz
        ld hl,(SecBuf+22)
        ld a,h
        or l
        ret nz
        ld a,(SecBuf+16)                ; таблиц FAT: 1 или 2
        dec a
        cp 2
        ret nc
        ld a,(SecBuf+13)                ; секторов в кластере — степень двойки
        or a
        ret z
        ld (Spc),a
        ld b,-1
.shift:
        inc b
        rrca
        jr nc,.shift                    ; младшая единица вышла в CF — номер её разряда в B
        and #7F                         ; (rrca вернул её и в разряд 7)
        ret nz                          ; единиц больше одной — не степень двойки
        ld a,b
        ld (SpcShift),a
        ld hl,(SecBuf+14)               ; FAT — за «запасными» секторами раздела
        ld a,h
        or l
        ret z
        ld de,0
        ld bc,DataLba
        call AddMem
        ld (FatLba),hl
        ld (FatLba+2),de
        ld a,(SecBuf+16)                ; данные — за всеми таблицами FAT
.fats:
        ld bc,SecBuf+36                 ; длина одной таблицы, 32 разряда
        call AddMem
        dec a
        jr nz,.fats
        ld (DataLba),hl
        ld (DataLba+2),de
        ld a,1
        ld (FatSeen),a
        ld hl,(SecBuf+44)               ; корневая папка
        ld de,(SecBuf+46)
        ld ix,(DirName)
        ld c,ATTR_DIR
        call FindEntry
        ret c
        ld ix,(FileName)
        ld c,0
        call FindEntry
        ret c
        call BuildRuns                  ; DE:HL — первый кластер, размер — в FileSize
        xor a
        jp FindFail                     ; «ошибка 0» — найден

; Найти запись в папке. DE:HL — первый кластер папки, IX — имя (11 букв), C — признак ATTR_DIR или
; 0. Выход: CF=0 — нашлась: DE:HL — её первый кластер, FileSize — размер; CF=1 — нет.
FindEntry:
        ld a,c
        ld (WantAttr),a
        ld bc,DIR_CLUSTERS
        ld (DirGuard),bc
.cluster:
        ld (DirCluster),hl
        ld (DirCluster+2),de
        call ClusterLba
        ld a,(Spc)
        ld b,a
.sector:
        push bc
        push hl
        push de
        ld bc,SecBuf
        call ReadOrFail
        ld hl,SecBuf
        ld b,16                         ; записей в секторе
.entry:
        ld a,(hl)
        or a
        jr z,.end                       ; нулевая запись — дальше в папке пусто
        call MatchEntry                 ; у удалённой первая буква — #E5: с нашим именем не сойдётся
        jr z,.found
        ld de,32
        add hl,de
        djnz .entry
        pop de
        pop hl
        pop bc
        inc hl                          ; следующий сектор кластера
        ld a,h
        or l
        jr nz,.same_high
        inc de
.same_high:
        djnz .sector
        ld hl,(DirGuard)
        dec hl
        ld (DirGuard),hl
        ld a,h
        or l
        scf
        ret z
        ld hl,(DirCluster)
        ld de,(DirCluster+2)
        call NextCluster
        jr nc,.cluster
        ret                             ; цепочка кончилась: CF=1
.end:
        pop de
        pop hl
        pop bc
        scf
        ret
.found:
        pop bc                          ; сохранённые DE, HL, BC больше не нужны
        pop bc
        pop bc
        push hl
        ld de,28
        add hl,de
        ld de,FileSize
        ld bc,4
        ldir
        pop ix
        ld l,(ix+26)
        ld h,(ix+27)
        ld e,(ix+20)
        ld d,(ix+21)
        or a
        ret

; Та ли запись: HL — запись, IX — имя, WantAttr — признак. Выход: Z — та. HL, IX, B сохраняются.
MatchEntry:
        push hl
        push ix
        push bc
        ld bc,11
        push hl
        add hl,bc
        ld a,(hl)
        pop hl
        and ATTR_LABEL|ATTR_DIR         ; метки тома и куски длинных имён отпадают здесь
        ld b,a
        ld a,(WantAttr)
        cp b
        jr nz,.no
        ld b,11
.char:
        ld a,(ix+0)
        cp (hl)
        jr nz,.no
        inc ix
        inc hl
        djnz .char
.no:
        pop bc                          ; pop не меняет признаков: Z — совпало
        pop ix
        pop hl
        ret

; Список кусков файла: DE:HL — первый кластер, FileSize — размер. Кусок — секторы, идущие подряд:
; [первый сектор LE32][секторов LE16]; кластеры, которые лежат рядом, сливаются в один кусок.
BuildRuns:
        push hl
        push de
        ld a,(FileSize+3)               ; секторов = (размер + 511) / 512, и должно хватить 16
        cp 2                            ; разрядов: 32 МБ и больше — не программа
        jp nc,BadFile
        ld hl,(FileSize)
        ld de,511
        add hl,de
        ld de,(FileSize+2)
        jr nc,.rounded
        inc de
.rounded:
        ld l,h                          ; /256
        ld h,e
        ld e,d
        srl e                           ; /2
        rr h
        rr l
        ld a,e                          ; остался разряд сверх шестнадцати — размер ровно под 32 МБ
        or a
        jp nz,BadFile
        ld (SectorsLeft),hl
        ld de,MIN_SECTORS
        or a
        sbc hl,de
        jp c,BadFile
        ld ix,RunTable-6                ; IX — текущий кусок
        xor a
        ld (RunsLeft),a
        dec a                           ; конец «прошлого куска» — сектор, какого не бывает
        ld h,a
        ld l,a
        ld (RunEnd),hl
        ld (RunEnd+2),hl
        pop de
        pop hl
.cluster:
        ld a,d                          ; кластеры 0 и 1 — не данные: запись файла испорчена
        or e
        or h
        jr nz,.valid
        ld a,l
        cp 2
        jp c,BadFile
.valid:
        push hl
        push de
        call ClusterLba
        ld a,(RunEnd)                   ; продолжает прошлый кусок?
        cp l
        jr nz,.new
        ld a,(RunEnd+1)
        cp h
        jr nz,.new
        ld a,(RunEnd+2)
        cp e
        jr nz,.new
        ld a,(RunEnd+3)
        cp d
        jr z,.extend
.new:
        ld a,(RunsLeft)
        cp RUNS_MAX
        ld b,FE_PIECES
        jp nc,FindFailB
        inc a
        ld (RunsLeft),a
        ld bc,6
        add ix,bc
        ld (ix+0),l
        ld (ix+1),h
        ld (ix+2),e
        ld (ix+3),d
        ld (ix+4),0
        ld (ix+5),0
.extend:
        ld a,(Spc)                      ; секторов в этом куске: весь кластер или остаток файла
        ld c,a
        ld b,0
        push hl
        ld hl,(SectorsLeft)
        or a
        sbc hl,bc
        jr nc,.whole
        add hl,bc                       ; остаток меньше кластера
        ld b,h
        ld c,l
        ld hl,0
.whole:
        ld (SectorsLeft),hl
        ld l,(ix+4)
        ld h,(ix+5)
        add hl,bc
        ld (ix+4),l
        ld (ix+5),h
        pop hl
        add hl,bc                       ; конец куска: первый сектор кластера + его секторы
        jr nc,.no_carry
        inc de
.no_carry:
        ld (RunEnd),hl
        ld (RunEnd+2),de
        pop de
        pop hl
        ld bc,(SectorsLeft)
        ld a,b
        or c
        ret z                           ; все секторы файла в списке
        call NextCluster
        jp nc,.cluster
BadFile:                                ; цепочка короче размера
        ld b,FE_BAD_FILE
FindFailB:
        ld a,b
        jp FindFail

; Первый сектор кластера DE:HL → DE:HL: (кластер − 2) × секторов в кластере + начало данных
ClusterLba:
        ld bc,-2
        add hl,bc
        jr c,.no_borrow                 ; сложение с −2 даёт перенос, если заёма нет
        dec de
.no_borrow:
        ld a,(SpcShift)
        or a
        jr z,.done
        ld b,a
.shift:
        add hl,hl
        rl e
        rl d
        djnz .shift
.done:
        ld bc,DataLba
        jp AddMem

; Следующий кластер за DE:HL. Выход: CF=0 — DE:HL; CF=1 — цепочка кончилась (или испорчена).
NextCluster:
        ld a,l
        and 127                         ; в секторе FAT — 128 кластеров: место в секторе
        ld (FatIndex),a
        add hl,hl                       ; номер сектора FAT = кластер / 128 = кластер × 2 / 256
        rl e
        rl d
        ld l,h
        ld h,e
        ld e,d
        ld d,0
        ld bc,FatLba
        call AddMem
        ld a,(FatCached)                ; этот сектор уже в памяти?
        cp l
        jr nz,.read
        ld a,(FatCached+1)
        cp h
        jr nz,.read
        ld a,(FatCached+2)
        cp e
        jr nz,.read
        ld a,(FatCached+3)
        cp d
        jr z,.have
.read:
        ld (FatCached),hl
        ld (FatCached+2),de
        ld bc,FatBuf
        call ReadOrFail
.have:
        ld a,(FatIndex)
        ld l,a
        ld h,0
        add hl,hl
        add hl,hl
        ld de,FatBuf
        add hl,de
        ld c,(hl)
        inc hl
        ld b,(hl)
        inc hl
        ld e,(hl)
        inc hl
        ld a,(hl)
        and #0F                         ; старшие 4 разряда — не номер
        ld d,a
        ld h,b
        ld l,c
        cp #0F                          ; #0FFFFFF7 — негодный кластер, #0FFFFFF8… — конец
        jr nz,.low
        ld a,e
        and h
        inc a
        jr nz,.low
        ld a,l
        cp #F7
        ccf
        ret c
.low:
        ld a,d                          ; 0 и 1 — не продолжение цепочки
        or e
        or h
        ret nz                          ; CF = 0
        ld a,l
        cp 2
        ret

; DE:HL += 32-разрядное число по адресу BC. A и IX сохраняются.
AddMem:
        push af
        ld a,(bc)
        add a,l
        ld l,a
        inc bc
        ld a,(bc)
        adc a,h
        ld h,a
        inc bc
        ld a,(bc)
        adc a,e
        ld e,a
        inc bc
        ld a,(bc)
        adc a,d
        ld d,a
        pop af
        ret

; Сектор DE:HL — в BC; не прочитался — выход из FindFile с FE_READ. IX сохраняется.
ReadOrFail:
        push ix
        call DevReadTry
        pop ix
        ret nc
        ld a,FE_READ
        jp FindFail

DirName:        dw 0
FileName:       dw 0
FindSp:         dw 0
FatSeen:        db 0                    ; раздел FAT32 встретился
VolumeBad:      db 0                    ; первый сектор какого-то раздела не прочитался
Spc:            db 0                    ; секторов в кластере
SpcShift:       db 0                    ; то же — степенью двойки
FatLba:         ds 4                    ; первый сектор таблицы FAT
DataLba:        ds 4                    ; сектор кластера 2
FatCached:      ds 4                    ; какой сектор FAT лежит в FatBuf
FatIndex:       db 0
WantAttr:       db 0
DirCluster:     ds 4
DirGuard:       dw 0
FileSize:       ds 4
SectorsLeft:    dw 0
RunEnd:         ds 4
