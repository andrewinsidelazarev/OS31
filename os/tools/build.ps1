# Собрать ОС: ядро, модули и пакет модулей. Прошить: -Flash. Новой плате ещё и её описание: -Board waveshare-s31-zero. Проверка на плате: -Test -Flash -Run 60. Выпуск для GitHub: -Publish.
param([switch]$Test,[switch]$Flash,[int]$Run=0,[string]$Stop='=== DONE',[string]$Port='COM15',[string]$Extra='',[string]$Without='',[string]$Board='',[string]$Version='',[switch]$Publish)
$ErrorActionPreference='Continue'
$env:TMP='E:\zx\cache\tmp'; $env:TEMP='E:\zx\cache\tmp'
$env:IDF_COMPONENT_CACHE_PATH='E:\zx\cache\idf-components'; $env:PYTHONIOENCODING='utf-8'
. 'E:\zx\esp\idf-env-611.ps1' | Out-Null
$env:RUSTUP_HOME='E:\zx\rust\rustup'; $env:CARGO_HOME='E:\zx\rust\cargo'; $env:RUSTUP_TOOLCHAIN='1.100.1-x86_64-pc-windows-gnu'
$list=@("$PSScriptRoot\build.py","--port",$Port)
if($Test) { $list+='--test' }
if($Publish) { $list+='--publish' }
if($Extra) { $list+=@('--extra',$Extra) }
if($Without) { $list+=@('--without',$Without) }
if($Version) { $list+=@('--version',$Version) }
if($Board) { $list+=@('--board',$Board) }
if($Flash) { $list+='--flash' }
if($Run) { $list+=@('--run',"$Run",'--stop',$Stop) }
& (Join-Path $env:IDF_PYTHON_ENV_PATH 'Scripts\python.exe') -B -X utf8 @list 2>&1 | ForEach-Object { "$_" }
exit $LASTEXITCODE
