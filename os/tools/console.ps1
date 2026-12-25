# Консоль ОС на экране компьютера. Выход — Ctrl+].
#   .\console.ps1                        плата подключена кабелем USB
#   .\console.ps1 -To 192.168.1.50       плата в домашней сети; код, один раз, — тот же, что для обновлений: update lan on
# -Journal — показать и прежние строки журнала, а не только новые; -NewCode — спросить код заново.
param([string]$Port='COM15', [string]$To='', [switch]$Journal, [switch]$NewCode)
$env:TMP='E:\zx\cache\tmp'; $env:TEMP='E:\zx\cache\tmp'
$more=@(); if($Journal) { $more+='--journal' }; if($NewCode) { $more+='--new-code' }
& 'E:\zx\esp\pio-venv\Scripts\python.exe' -B -X utf8 (Join-Path $PSScriptRoot 'console.py') $(if($To) { $To } else { $Port }) @more
