# Чужой код Z80 в этой папке

Машинный код из исходников Wild Commander — [tslabs/zx-evo](https://github.com/tslabs/zx-evo), папка `pentevo/soft/WC/source/plugins`. Файлы не
изменены. Лицензия там не указана, поэтому лицензия MIT этого репозитория на них **не распространяется**: права — у авторов.

| Файл | Что | Откуда | Размер | SHA-1 |
|---|---|---|---|---|
| `MLZ50F.CDB` | распаковщик MegaLZ для SPG | `file_cr` | 233 | `5ff47db2fea215b98ed66ed71f3eaccbcd0e7f52` |
| `DEHR1M.CDB` | распаковщик Hrust 1 для SPG | `file_cr` | 279 | `4e25490fbeccf478fda3e1187dc68c0544fd0462` |
| `EMU.CCB` | эмулятор контроллера ВГ93 для виртуального дисковода; плагин «TR-DOS Mounter», автор KOSHI | `mounter` | 16384 | `6e94d831ad72c906871146cbe49952b33c0a1c31` |
| `MN3O.CCB` | модуль 2 того же плагина: сектор по дорожке и номеру | `mounter` | 6130 | `c6c3414d3d493d383557140ce9ec6deaaf6587ff` |
| `QC311.CCB` | загрузчик QC 3.11 | `mounter` | 16280 | `2e2664067dc36924921d84c3949bef850a2c19ad` |

`MLZ50F.CDB` и `DEHR1M.CDB` подключает `../spg_load.asm`, остальные кладёт в службу `evorun` сборка `../../build.py`.
