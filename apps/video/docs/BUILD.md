# Сборка и проверка Video.app

## Из исходников

Работайте в корне полной копии репозитория OS31. Нужны Windows и [среда сборки OS31](../../../os/README.md#сборка). Для установки готового пакета эти инструменты не требуются.

```powershell
.\os\tools\app.ps1 .\apps\video -Out .\target\card-player
if ($LASTEXITCODE -ne 0) { throw 'Ошибка сборки Video.app' }
```

Сборщик создаст `target/card-player/video.app/program.elf`. Скопируйте папку приложения на карту под именем `SYSTEM31/APPS/Video.app`. Переводы и графика уже входят в исполняемый файл.

В [module.txt](../module.txt) и [Cargo.toml](../Cargo.toml) задано имя `video`. По этому имени оболочка проверяет плеер в `SYSTEM31/APPS/Video.app`. Сохраняются ключи `video.volume`, `video.output` и `video.avi.half`. Папка с исходниками находится вне `os/apps`, поэтому сборщик прошивки не включает плеер в образ S31.

Сборщик помещает проект рядом с [SDK](../../../os/sdk/rust/) в рабочей копии ОС. Поэтому пути в исходниках разрешаются при вызове `app.ps1`. Проект использует файлы [V31](../../../os/formats/v31/src/), [AVI](../../../os/formats/mjpeg/src/), [MP3](../../../os/formats/mp3/src/), [работы с дорожками](../../../os/formats/common/track.rs) и [элементов управления](../../../os/apps/music/src/depth.rs) из того же репозитория.

## Проверки на Windows

Сценарии рассчитаны на стенд OS31 с Microsoft C++ и Rust. Выполняйте команды из корня репозитория. По умолчанию тест установки берёт готовый ELF из папки `builds` для версии из `module.txt`.

```powershell
python -B -X utf8 apps/video/tests/test_playback.py
python -B -X utf8 apps/video/tests/test_video_install.py
python -B -X utf8 os/tests/host/run.py shell.VideoPlayerTest
```

- [Воспроизведение](../tests/test_playback.py) собирает плеер для Windows, открывает медиатеку и ролик с пробелом в имени, проверяет паузу, полный экран и список файлов. Изображение принимает модель Tang.
- [Установка](../tests/test_video_install.py) проверяет загрузку настоящего ELF с Tang через службы ОС, разрешение на чтение, доступ к файлу на Nemo и защиту от повторного запуска. Стенд не исполняет машинный код RISC-V.
- [Оболочка](../../../os/tests/shell/test_video_player.py) проверяет выбор программы при открытии ролика на другом диске и поведение без плеера.

## Комплект 0.1.1

Сборка `66B590BF` для ESP32-S31, ABI 8. Размер `program.elf` составляет 249 548 байт. В ZIP один файл с путём `SYSTEM31/APPS/Video.app/program.elf`.

| Файл | SHA-256 |
|---|---|
| [program.elf](../builds/0.1.1/Video.app/program.elf) | `2f1939834e74f0bf1577823c85198e5abca65d43bd8f30b3c3c03a0828a9f312` |
| [Video-0.1.1.zip](../builds/0.1.1/Video-0.1.1.zip) | `16378b126674235999bfaf89a5ab1b706bfbb6a98545bcb444423adc6e584913` |

## Проверка на ZX Evolution

2 января 2027 года проверили OS31 0.3.4 `710BD1A0`, OS.SPG 0.16 и Tang 000C.
Системный диск содержит CheckDisk, Music и Viewer. Открытие AVI из «Файлов» запустило
`/tang/SYSTEM31/APPS/Video.app` версии 0.1.1. Временная запись из прежнего каталога
данных при запуске перешла в `Video.app/data` без изменения содержимого.

| Ролик с microSD Tang | Показано кадров | Время по журналу |
|---|---:|---:|
| V31, 428×240 | 48 из 48 | 2,006 с |
| AVI MJPEG, 320×240 | 168 из 168 | 7,002 с |
| TGV, 256×126 | 54 из 54 | 4,424 с |
| AVI MJPEG с MP3, 640×360 | 120 из 120 | 5,025 с |

Оба AVI декодировались аппаратно. В последнем тесте счётчик `gaps` равен нулю.
Это короткие синтетические ролики. На длинных записях и динамичных сценах результат может отличаться.
