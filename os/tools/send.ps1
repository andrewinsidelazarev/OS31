# Отправить выпуск ОС на плату VDAC4 по домашней сети. Работает на любом компьютере с Windows: нужны только этот файл и выпуск.
# Так же отправляют и ядро ОС для Tang: .\send.ps1 os_core.bin. Перезапуска после него нет, гаснет и возвращается только экран.
#   .\send.ps1 os-0.2.0.bin              плату найдёт сам
#   .\send.ps1 os-0.2.0.bin -To 192.168.1.50
#   .\send.ps1                           только показать платы в сети
# На плате приём один раз включают командой «update lan on»: она показывает код. Компьютер спросит его и запомнит в файле
# send.codes рядом с собой, зашифрованным под этого пользователя Windows. Порядок разговора — в modules/update/lan.cpp.
param([string]$File='', [string]$To='', [string]$Code='', [int]$Port=5077, [switch]$NoWait)
$ErrorActionPreference='Stop'
$ascii=[Text.Encoding]::ASCII
$store=Join-Path $PSScriptRoot 'send.codes'

function Find-Board {
  $found=@{}
  $ask=$ascii.GetBytes('VDAC4 OS?')
  # У компьютера бывает несколько сетей и адресов. Посылка «всем» уходит только в одну из них, поэтому спросить с каждого адреса.
  $lines=@()
  foreach($card in [Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces()) {
    if($card.OperationalStatus -ne 'Up' -or $card.NetworkInterfaceType -eq 'Loopback') { continue }
    foreach($own in $card.GetIPProperties().UnicastAddresses) {
      if($own.Address.AddressFamily -ne 'InterNetwork') { continue }
      try {
        $udp=New-Object Net.Sockets.UdpClient (New-Object Net.IPEndPoint $own.Address,0)
        $udp.EnableBroadcast=$true
        $lines+=$udp
      } catch {}
    }
  }
  foreach($try in 1..3) {
    foreach($udp in $lines) { try { [void]$udp.Send($ask,$ask.Length,'255.255.255.255',$port) } catch {} }
    foreach($step in 1..10) {
      Start-Sleep -Milliseconds 70
      foreach($udp in $lines) {
        while($udp.Available) {
          $from=New-Object Net.IPEndPoint ([Net.IPAddress]::Any),0
          try { $answer=$ascii.GetString($udp.Receive([ref]$from)).Trim() } catch { continue }
          if($answer -match '^VDAC4 OS (\S*) (\S+) ([0-9A-F]{8}) ([0-9A-F]{12})$') {
            $found[$Matches[4]]=[pscustomobject]@{Address=$from.Address.ToString();Name=$Matches[1];Version=$Matches[2];Build=$Matches[3];Mac=$Matches[4]}
          }
        }
      }
    }
    if($found.Count) { break }
  }
  $lines | ForEach-Object { $_.Close() }
  return @($found.Values)
}

# Соединиться и прочитать приветствие. $null — плата не отвечает.
function Open-Board([string]$address,[int]$wait=5000) {
  $tcp=New-Object Net.Sockets.TcpClient
  try {
    if(-not $tcp.ConnectAsync($address,$port).Wait($wait)) { $tcp.Close(); return $null }
    $tcp.NoDelay=$true
    $stream=$tcp.GetStream()
    $stream.ReadTimeout=10000
    $board=@{Tcp=$tcp;Stream=$stream}
    while($line=Read-Line $stream) {
      $word,$value=$line -split ' ',2
      $board[$word]=$value
    }
    if(-not $board['nonce']) { $tcp.Close(); return $null }
    return $board
  } catch { $tcp.Close(); return $null }
}
function Read-Line($stream) {
  $line=New-Object Text.StringBuilder
  while(($c=$stream.ReadByte()) -ge 0 -and $c -ne 10) { [void]$line.Append([char]$c) }
  return $line.ToString()
}
function Get-Hex([byte[]]$bytes) { return ([BitConverter]::ToString($bytes) -replace '-','').ToLower() }

# Коды по адресам плат: строки «адрес зашифрованный-код».
function Get-Code([string]$board) {
  if(-not (Test-Path $store)) { return '' }
  foreach($line in Get-Content $store) {
    $name,$secret=$line -split ' ',2
    if($name -ne $board) { continue }
    try { return (New-Object Management.Automation.PSCredential 'x',(ConvertTo-SecureString $secret)).GetNetworkCredential().Password } catch { return '' }
  }
  return ''
}
function Save-Code([string]$board,[string]$text) {
  $lines=@(); if(Test-Path $store) { $lines=@(Get-Content $store | Where-Object { ($_ -split ' ',2)[0] -ne $board }) }
  $lines+=$board+' '+(ConvertFrom-SecureString (ConvertTo-SecureString $text -AsPlainText -Force))
  Set-Content -Path $store -Value $lines -Encoding ASCII
}

if(-not $To) {
  Write-Host 'Looking for boards...'
  $boards=@(Find-Board)
  if(-not $boards.Count) { Write-Host 'No board answers. On the board run: update lan on. Or give its address: -To 192.168.1.50'; exit 1 }
  $boards | ForEach-Object { Write-Host ('  {0}  {1}  OS {2}, build {3}' -f $_.Address,$_.Name,$_.Version,$_.Build) }
  if(-not $File) { exit 0 }
  if($boards.Count -gt 1) { Write-Host 'Choose one: -To ADDRESS'; exit 1 }
  $To=$boards[0].Address
}
if(-not $File) { Write-Host 'Give the release file: send.ps1 os-0.2.0.bin'; exit 1 }
$data=[IO.File]::ReadAllBytes((Resolve-Path $File).Path)
# Ядро для Tang узнаём по началу: синхрослово A5C3 и номер микросхемы. Остальное проверит плата.
$core=$data.Length -ge 512 -and [BitConverter]::ToString($data,0,80).Contains('A5-C3-06-00-00-00-00-00-08-1B')
if(-not $core -and ($data.Length -lt 512 -or $ascii.GetString($data,0,7) -ne 'VDAC4OS')) { Write-Host 'This is neither an OS release nor an OS core for Tang.'; exit 1 }
if(-not $core) {
  $version=$ascii.GetString($data,28,24).Trim([char]0)
  $build='{0:X8}' -f [BitConverter]::ToUInt32($data,52)
}
$sum=Get-Hex ([Security.Cryptography.SHA256]::Create().ComputeHash($data))

$board=Open-Board $To
if(-not $board) { Write-Host "The board at $To does not answer. On the board run: update lan on"; exit 1 }
$what=if($core) { 'the core of Tang' } else { "$version, build $build" }
Write-Host ('{0}: OS {1}, build {2}. Sending {3}, {4} KB' -f $To,$board['version'],$board['build'],$what,[int]($data.Length/1024))
if($Code) { $given=$true } else { $Code=Get-Code $To; $given=-not $Code }
if(-not $Code) {
  $Code=Read-Host 'Code of the board (update lan on shows it)'
  $board.Tcp.Close()                       # пока человек набирал, плата устала ждать
  $board=Open-Board $To
  if(-not $board) { Write-Host 'The board does not answer.'; exit 1 }
}
$Code=($Code -replace '[^A-Za-z0-9]','').ToUpper()
$hmac=New-Object Security.Cryptography.HMACSHA256 (,$ascii.GetBytes($Code))
$sign=Get-Hex ($hmac.ComputeHash($ascii.GetBytes("VDAC4 OS install`n$($board['nonce'])`n$($data.Length)`n$sum`n")))
$stream=$board.Stream
$stream.ReadTimeout=60000
$stream.WriteTimeout=60000
$order=$ascii.GetBytes("install $($data.Length) $sum $sign`n")
$stream.Write($order,0,$order.Length)
$answer=Read-Line $stream
if($answer -ne 'send') { Write-Host ('Refused: '+($answer -replace '^error ','')); exit 1 }
if($given) { Save-Code $To $Code }

$clock=[Diagnostics.Stopwatch]::StartNew()
try {
  for($at=0; $at -lt $data.Length; $at+=65536) {
    if($stream.DataAvailable) { break }    # плата отказалась, не дослушав
    $stream.Write($data,$at,[Math]::Min(65536,$data.Length-$at))
    Write-Progress -Activity 'Sending' -PercentComplete (100*$at/$data.Length)
  }
} catch {}                                 # почему — плата скажет ниже
Write-Progress -Activity 'Sending' -Completed
if($core) { $stream.ReadTimeout=300000 }   # плата пишет ядро и пробует его; не заработает — вернёт прежнее
try { $answer=Read-Line $stream } catch { $answer='' }
$board.Tcp.Close()
if($answer -ne 'done') { Write-Host ('Failed: '+$(if($answer) { $answer -replace '^error ','' } else { 'the connection was cut' })); exit 1 }
if($core) { Write-Host ('The core is written and checked in {0:0.0} s.' -f $clock.Elapsed.TotalSeconds); exit 0 }
Write-Host ('Written and checked in {0:0.0} s. The board restarts.' -f $clock.Elapsed.TotalSeconds)
if($NoWait) { exit 0 }

# Новая версия работает на пробу: дождаться, чем кончится.
$said=''
$clock.Restart()
Start-Sleep -Seconds 3
while($clock.Elapsed.TotalSeconds -lt 300) {
  $now=Open-Board $To 3000
  if($now) {
    $now.Tcp.Close()
    $last=[string]$now['last'] -split ' ',4
    if($now['trial'] -eq '1') {
      if($said -ne 'trial') { $said='trial'; Write-Host ('Version {0} has started and is on trial...' -f $now['version']) }
    } elseif($last.Count -ge 3 -and $last[2] -eq $build) {
      if($last[0] -eq 'kept') { Write-Host ('Version {0}, build {1} works and stays. {2:0} s' -f $now['version'],$now['build'],$clock.Elapsed.TotalSeconds); exit 0 }
      if($now['build'] -eq $build) { continue }   # проба не удалась, но прежняя версия ещё не вернулась
      Write-Host ('Version {0} did not pass the trial: {1}. The board returned to {2}, build {3}.' -f $last[1],$last[3],$now['version'],$now['build']); exit 2
    }
  }
  Start-Sleep -Seconds 1
}
Write-Host 'The board has not come back to the network in 5 minutes.'
exit 1
