# Собрать приложение для ОС: папку «Имя.app», которую кладут на карту и запускают командой run.
#   .\app.ps1 "D:\Мои программы\Hello World"               готовое — в E:\zx\cache\tmp\s31os\apps
#   .\app.ps1 "D:\Мои программы\Hello World" -Out D:\Games
# Что лежит в папке: module.txt — описание (имя, версия, права), исходники на C, C++ или пакет Cargo на Rust.
# Подпапка app попадает в приложение как есть: картинки, звуки, уровни. Программа увидит их в /app.
param([Parameter(Mandatory=$true)][string]$Folder,[string]$Out='')
$ErrorActionPreference='Continue'
$env:TMP='E:\zx\cache\tmp'; $env:TEMP='E:\zx\cache\tmp'
$env:IDF_COMPONENT_CACHE_PATH='E:\zx\cache\idf-components'; $env:PYTHONIOENCODING='utf-8'
. 'E:\zx\esp\idf-env-611.ps1' | Out-Null
$env:RUSTUP_HOME='E:\zx\rust\rustup'; $env:CARGO_HOME='E:\zx\rust\cargo'; $env:RUSTUP_TOOLCHAIN='1.100.1-x86_64-pc-windows-gnu'
$list=@("$PSScriptRoot\build.py",'--app',$Folder)
if($Out) { $list+=@('--out',$Out) }
& (Join-Path $env:IDF_PYTHON_ENV_PATH 'Scripts\python.exe') -B -X utf8 @list 2>&1 | ForEach-Object { "$_" }
exit $LASTEXITCODE
