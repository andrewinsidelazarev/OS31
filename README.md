# OS31

Операционная система для ZX Evolution с платой VDAC4 и модулем [ESP32-S31-Zero](https://github.com/waveshareteam/ESP32-S31-Zero) N32R32: рабочий стол 1280×720, файлы, сеть, игры Evo.

*An operating system for the ZX Evolution with the VDAC4 board and an [ESP32-S31-Zero](https://github.com/waveshareteam/ESP32-S31-Zero) N32R32 module. Documentation is in Russian.*

![Рабочий стол и «Пуск»](docs/pictures/start.png)

## О системе

OS31 работает на модуле ESP32-S31, который стоит в плате VDAC4. Экран ей рисует Tang Nano 20K, а сама ZX Evolution даёт диски, клавиатуру,
мышь, часы и звуковые карты. Имя — `O` + `S31`, название чипа. Чтобы пользоваться OS31, не нужно знать ни одной команды: всё делается мышью
и клавишами, а клавиши подписаны на экране.

![«Настройки»: о системе](docs/pictures/tab_about.png)

| | |
|---|---|
| **Исходники** | [0.3.4](os/VERSION) |
| **Выпуск для обновления плат** | [0.3.3](Release/latest.txt), 27.12.2026 |
| **Контроллер** | ESP32-S31: два ядра RISC-V по 320 МГц, 32 МБ flash и 32 МБ памяти, из них 24 МБ — службам и программам |
| **Экран** | 1280×720 по HDMI, 50 или 60 Гц. Рисует своё ядро ОС в Tang: 2D-ускоритель с прозрачностью и сглаживанием |
| **Устройство** | Ядро, драйверы и службы. У каждой службы и программы своя защищённая память |
| **На чём написана** | ядро и драйверы — на C++, рабочий стол и большинство служб — на Rust, программы для Z80 — на ассемблере |
| **Файловые системы** | FAT12, FAT16, FAT32 и exFAT; свои настройки ОС хранит в LittleFS |
| **Сеть** | Wi-Fi 2,4 ГГц, TLS 1.2 и 1.3, FTP, SMB 2 и 3; в Windows плата видна в разделе «Сеть» и открывается по имени |
| **Картинки** | JPEG, PNG, WebP, GIF, BMP и SVG |
| **Запуск** | вместе с Evo, с карты SD или диска IDE. После игры — сброс Evo, и снова OS31 |
| **Обновление** | в модуле две копии ОС: если новая версия не заработала, возвращается прежняя |

## Что умеет

- **Рабочий стол**: значки, обои, виджеты, «Пуск» с поиском и группами программ, «Настройки» на 13 вкладках. Языки — русский, английский, итальянский.
- **Файлы**: карты SD и диски IDE самой Evo, карта microSD Tang, FAT16, FAT32 и exFAT, одна или две панели. Показаны только те диски, что есть на самом деле; вставленную или вынутую карту ОС замечает сама.
- [CheckDisk](os/apps/checkdisk/) проверяет FAT32 и exFAT. Для форматирования, S.M.A.R.T. и теста поверхности предусмотрены отдельные вкладки.
- [Видеоплеер Video.app](apps/video/), [TSafari и «Тексты»](apps/) устанавливаются на карту отдельно от прошивки. Скопируйте папку Video.app из [ZIP](apps/video/builds/0.1.1/Video-0.1.1.zip) в `SYSTEM31/APPS/` на карте Tang.
- **Архивы**: ZIP, RAR, 7z, LHA, TAR и GZ открываются в «Файлах» как обычные папки — файлы и игры запускаются прямо из них. Распаковать целиком или по частям, упаковать в ZIP.
- **Загрузки**: «Скачать по ссылке» в «Файлах» — обрыв связи не страшен, файл докачается с того же места.
- **Игры и программы Evo**: SPG, hobeta, TRD и SCL прямо из «Файлов» или «Пуска», с выбором частоты Z80 и памяти. Wild Commander — тоже.
- **Сеть**: Wi-Fi, защищённые соединения, общие папки по FTP и SMB, обновление самой ОС — из сети, из файла или с компьютера дома.
- **Музыка**: MP3, M4A, FLAC, OGG, WAV, трекерные модули, MIDI и RCP, SID, музыка AY, TurboSound FM, SAA1099, OPL и OPN; интернет-радио. Библиотека по
  исполнителям и альбомам со всех дисков.
- **Звук и Bluetooth**: ЦАП VDAC4, звуковые карты Evo, беспроводные мыши и наушники. Bluetooth включает пользователь.
- **Защита памяти**: маленькое ядро, драйверы и службы — отдельные файлы. Упала служба — ядро запускает её заново, остальные работают.

| | |
|---|---|
| ![«Файлы»](docs/pictures/files.png) | ![«Настройки»: диски](docs/pictures/tab_disks.png) |

Картинки нарисованы настоящим ядром Tang в симуляторе.

## Фоны рабочего стола

В саму ОС фоны не входят. Если нужен готовый — вот два, для светлой и для тёмной темы, 1280×720:

| | |
|---|---|
| ![Светлый фон](design/wallpapers/zx_s31_ether_light.png) | ![Тёмный фон](design/wallpapers/zx_s31_ether_dark.png) |
| [`zx_s31_ether_light.png`](design/wallpapers/zx_s31_ether_light.png) | [`zx_s31_ether_dark.png`](design/wallpapers/zx_s31_ether_dark.png) |

Скачайте файл, положите его на любой диск, который видит OS31, и выберите в «Настройки» → «Рабочий стол» → «Обои». Подойдёт и своя
картинка: JPG, PNG, WebP, GIF, BMP или SVG. Диск потом можно вынуть: готовый фон ОС хранит у себя.

## Состояние на 01.01.2027

В исходниках 0.3.4 с OS.SPG 0.16 появилась запись на Nemo IDE сериями до 32 секторов с обратной сверкой.
На ZX Evolution с картой TS4GCF133 скорость записи по SMB выросла с 81 до 212 КиБ/с, по FTP с 97 до 208 КиБ/с.
[Условия проверки и результаты чтения](evo/PROTOCOL.md#замер-на-nemo-ide-master).

Разработка продолжается. Готовый выпуск — в папке [`Release`](Release). Установленная ОС раз в день смотрит, не вышла ли новая
версия, и говорит об этом, а ставит её пользователь: «Настройки» → «Обновление». Первый раз на новый модуль ОС записывают по USB —
[`os/README.md`](os/README.md#сборка).

| Где проверено | Что |
|---|---|
| В настоящей Evo | загрузка с карты SD, связь с Evo, её часы и клавиатура, карта SD на чтение, диск IDE Nemo на чтение и запись (копирование файла с карты SD), карта microSD Tang на чтение и запись, экран ОС, Wi-Fi, обновление из сети и с компьютера, запуск игры TRD, список дисков Evo (только те, что есть), плата в разделе «Сеть» Windows и по имени `\\OS31` |
| На плате с Evo в эмуляторе | запуск SPG, hobeta и SCL, звуковые карты Evo, запуск Wild Commander |
| Только на ПК | запись настроек в `zifi.ini` на карте Evo; погода — служба, выбор места и виджет с прогнозом |

Запись на диски Evo закрыта, её открывает настройка.

## Что в папках

| Папка | Что в ней |
|---|---|
| [`os`](os/README.md) | сама ОС: ядро, модули, библиотека для программ, сборка и проверки |
| [`apps`](apps/README.md) | Исходники, документация и готовые приложения для установки на карту |
| [`Release`](Release) | последний выпуск ОС: отсюда её берут платы |
| [`evo`](evo/README.md) | программы Z80: загрузчик `boot.$C` и агент `OS.SPG`; готовые файлы — в `evo/build` |
| [`tang`](tang/README.md) | ядро для Tang Nano 20K: вывод HDMI и 2D-ускоритель; готовое — `tang/firmware/os_core.bin` |
| [`design`](design/DESIGN.md) | вид окон и значки |
| [`OS.md`](OS.md) | проект ОС и принятые решения |
| [`GPU2D.md`](GPU2D.md) | проект 2D-ускорителя |

## Что нужно

- ZX Evolution с TS-Config и плата [VDAC4](https://github.com/andrewinsidelazarev/VDAC4) с Tang Nano 20K; ядро ОС — в слоте 4 её flash.
- Модуль [Waveshare ESP32-S31-Zero](https://github.com/waveshareteam/ESP32-S31-Zero) N32R32 на месте ESP32-S3-Zero.
- Карта Evo: `boot.$C` в корне, `OS.SPG` в папке `zifi`, Wild Commander в папке `WC` со своим `boot.$C`. Держите пробел при включении —
  загрузчик спросит, что запустить: OS31 или Wild Commander.

**Не подключайте USB к модулю или к Tang, пока включена Evo.** Для прошивки по USB плату вынимают из Evo.

## Сборка

Нужны ESP-IDF 6.1.1, Rust 1.100.1, Python 3 и Windows PowerShell; для программ Z80 — sjasmplus, для ядра Tang — Gowin 1.9.11.03.

```powershell
.\os\tools\build.ps1
python evo/z80/build.py
```

Подробно — в [`os/README.md`](os/README.md#сборка). Пути к инструментам в `os/tools/*.ps1` и `os/tools/build.py` записаны для компьютера автора
(`E:\zx\…`), на другом их надо поправить. Проверки на ПК — `os/tests/host/run.py`, нужен Microsoft C++. Некоторым нужны ещё файлы из репозитория
VDAC4: папку с ним называет переменная `VDAC4_DIR`.

## Лицензии

Код OS31 — [MIT](LICENSE). Чужие части остаются под своими лицензиями:

| Часть | Лицензия |
|---|---|
| [FatFs](os/third_party/fatfs) R0.16, ChaN | своя, похожа на BSD с одним условием |
| [LittleFS](os/third_party/littlefs) 2.11 | BSD-3-Clause |
| [lwIP](os/third_party/lwip) 2.2.0 | BSD-3-Clause |
| [Mbed TLS](os/third_party/mbedtls) 4.1.1 | Apache-2.0 или GPL-2.0-or-later |
| [Корневые сертификаты Mozilla](os/third_party/mozilla) | MPL-2.0 |
| ESP-IDF 6.1.1 с FreeRTOS и библиотеками Wi-Fi и Bluetooth от Espressif — в готовом выпуске | Apache-2.0, FreeRTOS — MIT |
| picolibc и стандартная библиотека Rust — в готовом выпуске | BSD-3-Clause; MIT или Apache-2.0 |
| [libxmp-lite](os/formats/tracker) 4.7 — с неё на Rust переписан модуль трекерной музыки | MIT |
| [Модуль музыки AY, TurboSound, TurboSound FM и бипера](os/formats/ay): на Rust переписаны AYFly, ZXTune, AYumi и ymfm; разбор FXM — по webAyumi, FLS — по Ay_Emul. Это отдельная программа, поэтому лицензия — только на неё | GPL-3.0 |
| [Модуль музыки SAA1099](os/formats/saa): разбор песен — из ZXTune, правила микросхемы — из SAASound. Это отдельная программа, поэтому лицензия — только на неё | GPL-3.0; SAASound — BSD-3-Clause |
| [Модуль музыки OPL](os/formats/opl): правила микросхем — из [ymfm](os/formats/opl/LICENSE.ymfm) | BSD-3-Clause |
| Он же: разбор песен MoonBlaster и таблица их инструментов — из проигрывателя Moonsoft (1995), который Mick приспособил для ZXM-MoonSound | не указана; MIT на них не распространяется |
| [Модуль музыки S98](os/formats/opn): правила микросхем — из [ymfm](os/formats/opn/LICENSE.ymfm) | BSD-3-Clause |
| [Модуль музыки SID](os/formats/sid): измеренные волны, уровни и кривые фильтра — из [cRSID](os/formats/sid/LICENSE.cRSID) | своя, разрешает всё |
| [Модуль MIDI](os/formats/midi): правила банков SoundFont — из [TinySoundFont](os/formats/midi/LICENSE.TinySoundFont); устройство файлов RCP — по rcm2smf (shingo45endo) | MIT |
| [Модуль архивов RAR](os/formats/rar): на Rust переписан распаковщик [UnRAR](os/formats/rar/LICENSE) Александра Рошала. UnRAR source code may be used in any software to handle RAR archives without limitations free of charge, but cannot be used to develop RAR (WinRAR) compatible archiver and to re-create RAR compression algorithm, which is proprietary. Distribution of modified UnRAR source code in separate form or as a part of other software is permitted, provided that full text of this paragraph, starting from "UnRAR source code" words, is included in license, or in documentation if license is not available, and in source code comments of resulting package. | UnRAR: только распаковка |
| Знаки шрифтов Liberation в `os/modules/screen/src/fonts.rs` | SIL OFL 1.1 |
| [Распаковщики SPG и виртуальный дисковод](evo/z80/shared/wc) из Wild Commander, они же в `os/modules/evorun/blobs` | не указана; права у авторов, MIT на них не распространяется |
