# Builds the release plugin and its on-screen chat program and packs dist\StreamChat-<version>-windows-x64.zip
#   powershell -ExecutionPolicy Bypass -File tools\package.ps1 [-Version 2.0.0]
param([string]$Version = '')
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
if (-not $Version) { $Version = ((Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value) }
cargo build -p streamchat-obs -p streamchat-overlay --release
if ($LASTEXITCODE -ne 0) { throw 'build failed' }
$stage = Join-Path $root "dist\StreamChat-$Version"
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path $stage | Out-Null
Copy-Item target\release\stream_chat.dll, target\release\stream-chat-overlay.exe, packaging\windows\Install.cmd, packaging\windows\Uninstall.cmd, packaging\windows\install.ps1, LICENSE, NOTICE, THIRD-PARTY.md -Destination $stage
Copy-Item packaging\windows\README.txt -Destination $stage -ErrorAction SilentlyContinue
$zip = Join-Path $root "dist\StreamChat-$Version-windows-x64.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path $stage -DestinationPath $zip
$hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
"$hash  $(Split-Path $zip -Leaf)" | Set-Content -Encoding ascii (Join-Path $root 'dist\SHA256SUMS.txt')
Write-Host "$zip`n$hash"
