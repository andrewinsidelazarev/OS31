# OS31

Операционная система для ZX Evolution с платой VDAC4 и модулем ESP32-S31-Zero N32R32: рабочий стол 1280×720, файлы, сеть, игры Evo.

*An operating system for the ZX Evolution with the VDAC4 board and an ESP32-S31 Zero N32R32 module. Documentation is in Russian.*

![Рабочий стол и «Пуск»](docs/pictures/start.png)

Имя — `O` + `S31`, название чипа. Чтобы пользоваться OS31, не нужно знать ни одной команды: всё делается мышью и клавишами, а клавиши
подписаны на экране.

## Что умеет

- **Рабочий стол**: значки, обои, виджеты, «Пуск» с поиском и группами программ, «Настройки» на 13 вкладках. Языки — русский, английский, итальянский.
- **Файлы**: карты SD и диски IDE самой Evo, карта microSD Tang, FAT16, FAT32 и exFAT, одна или две панели.
- **Игры и программы Evo**: SPG, hobeta, TRD и SCL прямо из «Файлов» или «Пуска», с выбором частоты Z80 и памяти. Wild Commander — тоже.
- **Сеть**: Wi-Fi, защищённые соединения, общие папки по FTP и SMB, обновление самой ОС — с GitHub, из файла или с компьютера дома.
- **Звук и Bluetooth**: ЦАП VDAC4, звуковые карты Evo, беспроводные мыши и наушники. Bluetooth включает пользователь.
- **Защита памяти**: маленькое ядро, драйверы и службы — отдельные файлы. Упала служба — ядро запускает её заново, остальные работают.

| | |
|---|---|
| ![«Файлы»](docs/pictures/files.png) | ![«Настройки»: диски](docs/pictures/tab_disks.png) |

Картинки нарисованы настоящим ядром Tang в симуляторе.

## Состояние на 26.12.2026

Версия 0.3.0, разработка продолжается. Готовый выпуск — в папке [`Release`](Release). Установленная ОС раз в день смотрит, не вышла ли новая
версия, и говорит об этом, а ставит её пользователь: «Настройки» → «Обновление». Первый раз на новый модуль ОС записывают по USB —
[`os/README.md`](os/README.md#сборка).

| Где проверено | Что |
|---|---|
| В настоящей Evo | загрузка с карты SD, связь с Evo, её часы и клавиатура, карта SD и диск IDE Nemo на чтение, карта microSD Tang на чтение и запись, экран ОС, Wi-Fi, обновление с GitHub и с компьютера, запуск игры TRD |
| На плате с Evo в эмуляторе | запуск SPG, hobeta и SCL, звуковые карты Evo, запуск Wild Commander |
| Только на ПК | запись настроек в `zifi.ini` на карте Evo |

Запись на диски Evo закрыта, её открывает настройка.

## Что в папках

| Папка | Что в ней |
|---|---|
| [`os`](os/README.md) | сама ОС: ядро, модули, библиотека для программ, сборка и проверки |
| [`Release`](Release) | последний выпуск ОС: отсюда её берут платы |
| [`evo`](evo/README.md) | программы Z80: загрузчик `boot.$C` и агент `OS.SPG`; готовые файлы — в `evo/build` |
| [`tang`](tang/README.md) | ядро для Tang Nano 20K: вывод HDMI и 2D-ускоритель; готовое — `tang/firmware/os_core.bin` |
| [`design`](design/DESIGN.md) | вид окон и значки |
| [`OS.md`](OS.md) | проект ОС и принятые решения |
| [`GPU2D.md`](GPU2D.md) | проект 2D-ускорителя |

## Что нужно

- ZX Evolution с TS-Config и плата [VDAC4](https://github.com/andrewinsidelazarev/VDAC4) с Tang Nano 20K; ядро ОС — в слоте 4 её flash.
- Модуль Waveshare ESP32-S31-Zero N32R32 на месте ESP32-S3-Zero.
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
| Знаки шрифтов Liberation в `os/modules/screen/src/fonts.rs` | SIL OFL 1.1 |
| [Распаковщики SPG и виртуальный дисковод](evo/z80/shared/wc) из Wild Commander, они же в `os/modules/evorun/blobs` | не указана; права у авторов, MIT на них не распространяется |
