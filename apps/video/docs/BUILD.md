# Сборка и проверка Video.app

## Из исходников

Работайте в корне полной копии репозитория OS31. Нужны Windows и [среда сборки OS31](../../../os/README.md#сборка). Для установки готового пакета эти инструменты не требуются.

```powershell
.\os\tools\app.ps1 .\apps\video -Out .\target\card-player
if ($LASTEXITCODE -ne 0) { throw 'Ошибка сборки Video.app' }
```

Сборщик создаст `target/card-player/video.app/program.elf`. Скопируйте папку приложения на карту под именем `APPS/Video.app`. Переводы и графика уже входят в исполняемый файл.

В [module.txt](../module.txt) и [Cargo.toml](../Cargo.toml) задано внутреннее имя `videocard`. Служба [programs](../../../os/modules/programs/src/loader.rs) резервирует имя `video` за встроенным плеером. При копировании его исполняемого файла на карту запуск завершится с `OS_E_EXISTS`. Ключи параметров внешней версии начинаются с `videocard.`.

Сборщик помещает проект рядом с [SDK](../../../os/sdk/rust/) в рабочей копии ОС. Поэтому пути в исходниках разрешаются при вызове `app.ps1`. Проект использует файлы [V31](../../../os/formats/v31/src/), [AVI](../../../os/formats/mjpeg/src/), [MP3](../../../os/formats/mp3/src/), [работы с дорожками](../../../os/formats/common/track.rs) и [элементов управления](../../../os/apps/music/src/depth.rs) из того же репозитория.

## Проверки на Windows

Сценарии рассчитаны на стенд OS31 с Microsoft C++ и Rust. Выполняйте команды из корня репозитория. Для последней проверки укажите путь к `video.elf` из сборки встроенных приложений. Если каталог сборки изменён, замените путь в переменной `$system`.

```powershell
python -B -X utf8 apps/video/tests/test_playback.py
$system = 'E:\zx\cache\tmp\s31os\modules\video.elf'
python -B -X utf8 apps/video/tests/test_video_install.py $system apps/video/builds/0.1.0/Video.app/program.elf
```

- [Воспроизведение](../tests/test_playback.py) собирает плеер для Windows, открывает медиатеку и ролик с пробелом в имени, проверяет паузу, полный экран и список файлов. Изображение принимает модель Tang.
- [Установка](../tests/test_video_install.py) передаёт службе ОС оба настоящих ELF, проверяет имя программы, запрос доступа к файлам, параметры запуска и повторный запуск встроенного плеера. Стенд не исполняет машинный код RISC-V.

## Комплект 0.1.0

Сборка `9C3B90B9` для ESP32-S31, ABI 8. Размер `program.elf` составляет 245 968 байт. В ZIP один файл с путём `APPS/Video.app/program.elf`.

| Файл | SHA-256 |
|---|---|
| [program.elf](../builds/0.1.0/Video.app/program.elf) | `5e6769aeeb214bd0e13c6ca3ebc788d0258d4c390da6e661857ca3a51be2d41e` |
| [Video-0.1.0.zip](../builds/0.1.0/Video-0.1.0.zip) | `b4ab6b9ba85f6f0ac8a5a1c0abde1967780a3afe982e8f89f4f5bbf4d90be157` |
