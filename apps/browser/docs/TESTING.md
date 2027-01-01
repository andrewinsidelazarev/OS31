# Проверки TSafari на ПК

## Результаты для 0.1.42

На стенде Windows прошли все 38 сценариев браузера, включая семь проверок работы при нехватке памяти. Отдельно прошли 98 тестов движков JavaScript и веб-страниц и 16 сценариев остановки скриптов при исчерпании памяти.

При сравнении расположения и размеров элементов с эталоном 473 из 485 элементов уложились в допуск 0,6 CSS-пикселя. Остались 10 расхождений в группе `inline` и по одному в `flex` и `place`. В частности, ширина поля `textarea` отличалась на 13 пикселей. В группах `block`, `grid` и `table` расхождений за пределами допуска не было.

## Запуск тестов

В каталоге `js/` находится движок JavaScript. В `web/` выполняются разбор HTML и CSS, раскладка и рисование. Оба пакета можно проверить без SDK платы. Код в `src/` связывает их со службами OS31. Отдельный поток страницы реализован в `src/engine.rs`, окно и ввод — в `src/lib.rs`, сеть и кэш — в `src/net.rs` и `src/cache.rs`.

## Движки и ресурсы

Запускайте команды в PowerShell из `apps/browser`. Нужны Cargo и Rust с поддержкой редакции 2024. В окружении OS31 используется Rust 1.100.1 для Windows GNU. Cargo читает манифест родительского пакета с опцией `profile-rustflags`, поэтому для этой сессии используется тот же `RUSTC_BOOTSTRAP`, что и в сборщике ОС.

```powershell
$env:RUSTC_BOOTSTRAP = '1'
$env:CARGO_TARGET_DIR = Join-Path $PWD 'target'
cargo test --offline --manifest-path js/Cargo.toml
cargo test --offline --manifest-path web/Cargo.toml
python -B tools/skin.py --check
```

Данные в [look.json](../design/look.json) определяют цвета интерфейса. После их изменения запустите `python -B tools/skin.py` и повторите проверку. Шрифт дополнительных символов создаёт `tools/signs.py`. Файлы для сборки уже находятся в дереве исходников.

## Дополнительные проверки

```powershell
cargo build --offline --release --manifest-path tools/run/Cargo.toml
cargo build --offline --release --manifest-path tools/probe/Cargo.toml
.\target\release\run.exe tests/js/objects.js
python -B tests/eat.py .\target\release\run.exe
```

Утилита `run` исполняет файлы JavaScript. Проверка `eat.py` запускает отдельные процессы с лимитом 24 МиБ и проверяет, как движок останавливает скрипт при исчерпании памяти.

Утилита `probe` проверяет страницы из `tests/pages`. Для сравнения геометрии нужны файлы Liberation Sans, Serif и Mono в `C:\Windows\Fonts` в начертаниях Regular, Bold, Italic и BoldItalic. Установите Pillow и NumPy в окружение Python для проверок ОС. В отдельном окне из той же папки запустите локальный сервер.

```powershell
python -B tools/webcache.py target/webcache --offline
```

Сервер слушает `127.0.0.1` на портах 8737 и 8738. В этом режиме он отдаёт локальные страницы и не загружает сайты из интернета. Если порты заняты, передайте серверу `--port 28641` и установите `$env:TSAFARI_TEST_PORT = '28641'` в окне проверок. Вторая служба займёт следующий порт. В первом окне выполните проверки.

```powershell
python -B tests/layout.py
python -B -m unittest discover -s tests/bench
```

Проверка раскладки сравнивает координаты с образцами из `tests/pages/layout/expect`. Проверки в `tests/bench` используют [стенд ОС для Windows](../../../os/tests/host/host.py) и требуют его окружения, в том числе MSVC. Стенд собирает отдельную копию браузера без профиля платы в `target/hostsrc/browser`. Снимки при сбоях сохраняются в `target/shots`. После проверки остановите сервер в его окне.
