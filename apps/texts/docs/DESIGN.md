# Устройство «Текстов»

В [module.txt](../module.txt) описаны имя, версия, права, расширения файлов и зависимости. Сборщик сохраняет технические поля и версию ABI в секции ELF `.osmodule`, а название на трёх языках, значок, теги, расширения, дату и номер сборки в `.osabout`.

## Исходники

| Папка или файл | Назначение |
|---|---|
| [engine/src](../engine/src/) | Независимое от OS31 ядро с `core` и `alloc` |
| [src](../src/) | Окно редактора, обработка ввода, файловые и сетевые операции |
| [words](../words/) | Тексты интерфейса на русском, английском и итальянском |
| [fonts.txt](../fonts.txt) | Встроенный каталог шрифтов |
| [design/export](../design/export/) | Исходные контуры значков, размеры и цвета |
| [tools](../tools/) | Генераторы ресурсов и средства проверки документов |

Модули `plain`, `rtf` и `docx` переводят данные файла в представление документа. В `doc` хранятся абзацы, оформление и история правок. Модули `places` и `table` обрабатывают вложенные области документа. Для чтения DOCX в ядре есть собственные модули разбора ZIP и XML.

В режиме документа `layout` делит абзацы на строки, `flow` распределяет их по страницам, `paint` рисует нужный фрагмент. Для простого текста `mesh` строит сетку с постоянным шагом символов. За растеризацию шрифтов отвечают `ttf` и `raster`. Окно редактора передаёт изображение службе экрана полосами.

Таблицы кодировок и значки уже входят в исходники. При изменении кодировок используйте [tables.py](../tools/tables.py), при изменении контуров значков — [icons.py](../tools/icons.py).

## Проверки на ПК

Команды выполняются из папки `apps/texts` в Windows. Для тестов ядра нужны Rust с поддержкой редакции 2024 и установленные шрифты Liberation Serif, Sans и Mono. Для Python нужны NumPy, Pillow и шрифты, перечисленные в [test_fonts.py](../tests/test_fonts.py).

```powershell
cargo test --manifest-path engine/Cargo.toml --target-dir target
python -B -X utf8 -m unittest discover -s tests -v
```

Для сравнения отрисовки и геометрии страниц Python собирает [probe](../tools/probe/) через Cargo. Две проверки каталога пропускаются, если в `target/catalog` нет файлов шрифтов. Эти данные в комплект не входят. Для создания образцов DOCX и RTF вручную запустите отдельный тест с переменной окружения `SAMPLE_OUT`, указывающей на существующую папку.

```powershell
$env:SAMPLE_OUT = (Resolve-Path .\target).Path
cargo test --manifest-path engine/Cargo.toml --target-dir target sample_files -- --ignored
python -B -X utf8 tools/check_docx.py target/our_sample.docx
```

Для расширенных проверок интерфейса используется [стенд OS31](../../../os/tests/host/) с имитацией дисков в памяти ПК. Требуются его окружение сборки и `target/release/probe.exe`. Пример запуска одного набора

```powershell
cargo build --release --manifest-path tools/probe/Cargo.toml --target-dir target
python -B -X utf8 tests/bench/test_texts.py
```
