<#
.SYNOPSIS
    Builds the files of a release into dist\ (or -OutDir). Files of the same version there are replaced.
.DESCRIPTION
    Stream-Chat-Setup-<version>.exe        the installer, with everything inside
    StreamChat-<version>-windows-x64.zip   the same files for copying by hand
    SHA256SUMS.txt                         the hashes of both

    The version is the one in Cargo.toml. The build has a folder of its own, because the flags
    below differ from those of a normal build:
        powershell -ExecutionPolicy Bypass -File tools\package.ps1 [-TargetDir target\dist-build] [-OutDir dist] [-Jobs 4]
#>
param([string]$TargetDir = 'target\dist-build', [string]$OutDir = 'dist', [int]$Jobs = 0)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
if (-not [IO.Path]::IsPathRooted($TargetDir)) { $TargetDir = Join-Path $root $TargetDir }
if (-not [IO.Path]::IsPathRooted($OutDir)) { $OutDir = Join-Path $root $OutDir }
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
Write-Host "Stream Chat $version"

# The folders of the computer it was built on are nobody's business: they are replaced in every
# message the programs contain. The C runtime goes into the programs, so that they start on a
# Windows where nothing else has installed it.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
$rustHome = (& rustc --print sysroot).Trim()
$flags = @('-Ctarget-feature=+crt-static', "--remap-path-prefix=$root=streamchat", "--remap-path-prefix=$cargoHome=cargo",
    "--remap-path-prefix=$rustHome=rust")
$before = $env:CARGO_ENCODED_RUSTFLAGS
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1F
$options = @('build', '--release', '--locked', '--target-dir', $TargetDir)
if ($Jobs -gt 0) { $options += @('-j', "$Jobs") }
try {
    cargo @options -p streamchat-obs
    if ($LASTEXITCODE -ne 0) { throw 'The plugin was not built.' }
    cargo @options -p streamchat-setup --bins --example pack
    if ($LASTEXITCODE -ne 0) { throw 'The installer was not built.' }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $before
}
$built = Join-Path $TargetDir 'release'
$plugin = Join-Path $built 'stream_chat.dll'
$setup = Join-Path $built 'stream-chat-setup.exe'

# One byte is one letter in Latin-1, so this finds a path both as plain text and, with the zeros
# between its letters, as the text of Windows.
$latin = [Text.Encoding]::GetEncoding(28591)
foreach ($file in $plugin, $setup) {
    $text = $latin.GetString([IO.File]::ReadAllBytes($file))
    foreach ($place in $root, $cargoHome, $rustHome, $HOME) {
        foreach ($form in $place, $place.Replace('\', '/')) {
            $wide = $latin.GetString([Text.Encoding]::Unicode.GetBytes($form))
            if ($text.IndexOf($form, [StringComparison]::OrdinalIgnoreCase) -ge 0 -or $text.Contains($wide)) {
                throw "$(Split-Path $file -Leaf) contains the path $form"
            }
        }
    }
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$installer = Join-Path $OutDir "Stream-Chat-Setup-$version.exe"
& (Join-Path $built 'examples\pack.exe') $setup $installer "stream_chat.dll=$plugin"
if ($LASTEXITCODE -ne 0) { throw 'The plugin was not added to the installer.' }

# The zip has the folders of OBS, so that "obs-plugins" only has to be dragged into the OBS folder.
$stage = Join-Path $TargetDir "StreamChat-$version"
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
$modules = Join-Path $stage 'obs-plugins\64bit'
New-Item -ItemType Directory -Force -Path $modules | Out-Null
Copy-Item $plugin -Destination $modules
Copy-Item packaging\windows\README.txt -Destination $stage
Copy-Item LICENSE (Join-Path $stage 'LICENSE.txt')
Copy-Item NOTICE (Join-Path $stage 'NOTICE.txt')
Copy-Item THIRD-PARTY.md (Join-Path $stage 'THIRD-PARTY.txt')
Copy-Item THIRD-PARTY-LICENSES.txt -Destination $stage
$zip = Join-Path $OutDir "StreamChat-$version-windows-x64.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path $stage -DestinationPath $zip
Remove-Item $stage -Recurse -Force

$sums = foreach ($file in $installer, $zip) { "$((Get-FileHash $file -Algorithm SHA256).Hash.ToLower())  $(Split-Path $file -Leaf)" }
# Unix line ends, so that "sha256sum -c" reads the file too.
[IO.File]::WriteAllText((Join-Path $OutDir 'SHA256SUMS.txt'), ($sums -join "`n") + "`n", [Text.Encoding]::ASCII)
foreach ($file in $installer, $zip) { '{0,8:N1} MB  {1}' -f ((Get-Item $file).Length / 1MB), $file }
$sums
