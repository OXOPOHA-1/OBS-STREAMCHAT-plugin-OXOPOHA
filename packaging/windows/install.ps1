# Installs Stream Chat into OBS Studio (Windows). Run Install.cmd, or:
#   powershell -ExecutionPolicy Bypass -File install.ps1 [-Uninstall] [-ObsDir "C:\Program Files\obs-studio"]
param([switch]$Uninstall, [string]$ObsDir = '')
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$ru = (Get-UICulture).TwoLetterISOLanguageName -in @('ru', 'uk', 'be', 'kk')
function Say([string]$en, [string]$rus) { if ($ru) { Write-Host $rus } else { Write-Host $en } }
function Fail([string]$en, [string]$rus) { Say $en $rus; Write-Host ''; Read-Host ($(if ($ru) { 'Нажмите Enter, чтобы закрыть' } else { 'Press Enter to close' })) | Out-Null; exit 1 }

# Where OBS is: the argument, the installer's registry entry, then the usual folders.
if (-not $ObsDir) {
  foreach ($key in 'HKLM:\SOFTWARE\OBS Studio', 'HKLM:\SOFTWARE\WOW6432Node\OBS Studio') {
    try { $v = (Get-ItemProperty $key -ErrorAction Stop).'(default)'; if ($v -and (Test-Path "$v\bin\64bit\obs64.exe")) { $ObsDir = $v; break } } catch {}
  }
}
if (-not $ObsDir) {
  foreach ($c in "$env:ProgramFiles\obs-studio", "${env:ProgramFiles(x86)}\obs-studio") { if (Test-Path "$c\bin\64bit\obs64.exe") { $ObsDir = $c; break } }
}
if (-not $ObsDir -or -not (Test-Path "$ObsDir\bin\64bit\obs64.exe")) {
  Fail 'OBS Studio was not found. Run: install.ps1 -ObsDir "<the OBS folder>"' 'OBS Studio не найден. Запустите: install.ps1 -ObsDir "<папка OBS>"'
}

$target = Join-Path $ObsDir 'obs-plugins\64bit'
$dll = Join-Path $target 'stream_chat.dll'
# The "chat on top of the screen" program lives next to the plugin (like obs-browser's own helper).
$overlayName = 'stream-chat-overlay.exe'
$overlay = Join-Path $target $overlayName

# The DLL is locked while OBS runs.
if (Get-Process obs64 -ErrorAction SilentlyContinue) {
  Fail 'Close OBS Studio first, then run the installer again.' 'Сначала закройте OBS Studio, затем запустите установку снова.'
}

# Program Files needs administrator rights: ask for them once.
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
$probe = Join-Path $target ('.write-test-' + [guid]::NewGuid())
$canWrite = $true
try { New-Item -ItemType File -Path $probe -Force -ErrorAction Stop | Out-Null; Remove-Item $probe -Force } catch { $canWrite = $false }
if (-not $canWrite -and -not $admin) {
  $argList = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$($MyInvocation.MyCommand.Path)`"", '-ObsDir', "`"$ObsDir`"")
  if ($Uninstall) { $argList += '-Uninstall' }
  Start-Process powershell -Verb RunAs -ArgumentList $argList
  exit 0
}

# A chat window left on screen would keep its file locked.
Get-Process stream-chat-overlay -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue

if ($Uninstall) {
  if (Test-Path $dll) { Remove-Item $dll -Force }
  if (Test-Path $overlay) { Remove-Item $overlay -Force }
  Say "Stream Chat was removed from $ObsDir. Your settings stay in %APPDATA%\obs-studio\plugin_config\stream_chat." "Stream Chat удалён из $ObsDir. Настройки остались в %APPDATA%\obs-studio\plugin_config\stream_chat."
} else {
  $src = Join-Path $here 'stream_chat.dll'
  if (-not (Test-Path $src)) { Fail 'stream_chat.dll is missing next to the installer. Unpack the whole archive first.' 'Рядом с установщиком нет stream_chat.dll. Сначала распакуйте архив целиком.' }
  New-Item -ItemType Directory -Force -Path $target | Out-Null
  Copy-Item $src $dll -Force
  $overlaySrc = Join-Path $here $overlayName
  if (Test-Path $overlaySrc) { Copy-Item $overlaySrc $overlay -Force }
  Say "Stream Chat is installed into $ObsDir. Start OBS: the Stream Chat panel opens on the right." "Stream Chat установлен в $ObsDir. Запустите OBS: справа откроется панель Stream Chat."
}
Write-Host ''
Read-Host ($(if ($ru) { 'Нажмите Enter, чтобы закрыть' } else { 'Press Enter to close' })) | Out-Null
