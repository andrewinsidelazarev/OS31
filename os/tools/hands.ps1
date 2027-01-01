# Клавиатура и мышь этого компьютера — для ОС на плате, по домашней сети. Что умеет — без слов: .\hands.ps1
#   .\hands.ps1 -To OS31 "click 640 360" "text Привет" "key enter"
# Код платы — тот же, что у консоли: один раз открыть .\console.ps1 -To OS31.
param([string]$To='', [Parameter(ValueFromRemainingArguments)][string[]]$Steps)
$env:TMP='E:\zx\cache\tmp'; $env:TEMP='E:\zx\cache\tmp'
$more=@(); if($To) { $more+=$To }; if($Steps) { $more+=$Steps }
& 'E:\zx\esp\pio-venv\Scripts\python.exe' -B -X utf8 (Join-Path $PSScriptRoot 'hands.py') @more
