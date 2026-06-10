<#
.SYNOPSIS
    Build a release and assemble a distributable Windows zip under dist\.
.DESCRIPTION
    Produces dist\wac-<version>-<arch>-windows.zip containing wac.exe, the
    bundled skins, the example plugin DLL, and a README.
.EXAMPLE
    pwsh scripts/package.ps1
#>
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

# Version from the workspace Cargo.toml (first `version = "x.y.z"`).
$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' |
    Select-Object -First 1).Matches.Groups[1].Value
if (-not $version) { $version = '0.0.0' }
$arch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'aarch64' } else { 'x86_64' }
$name = "wac-$version-$arch-windows"
$stage = "dist\$name"

Write-Host '>> building release...'
& "$PSScriptRoot\build.ps1"
if ($LASTEXITCODE -ne 0) { Write-Error "build failed ($LASTEXITCODE)" }

Write-Host ">> staging $stage..."
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path "$stage\skins" | Out-Null
New-Item -ItemType Directory -Force -Path "$stage\vis" | Out-Null

Copy-Item target\release\wac.exe $stage\
$plugin = 'target\release\wac_plugin_tremolo.dll'
if (Test-Path $plugin) { Copy-Item $plugin $stage\ }
# Visualizer plugin (AVS). Shipped under vis\ so the installer/user can drop it
# into %APPDATA%\wac\vis\ where the app loads vis plugins from.
$vis = 'target\release\avs.dll'
if (Test-Path $vis) { Copy-Item $vis $stage\vis\ }
# Bundled AVS presets -> vis\avs\presets\ (the app also self-seeds these on first
# run, but shipping them makes the files visible and editable).
if (Test-Path avs\presets) {
    New-Item -ItemType Directory -Force -Path "$stage\vis\avs\presets" | Out-Null
    Copy-Item avs\presets\*.avs "$stage\vis\avs\presets\"
}
# Only the public default skins (fetched on demand) - not the user's local skins.
& "$PSScriptRoot\fetch-skins.ps1" -Dest "$stage\skins"
# Bundled demo track: loaded automatically on a fresh launch (empty playlist).
if (Test-Path assets\demo.mp3) { Copy-Item assets\demo.mp3 $stage\ }
if (Test-Path ROADMAP.md) { Copy-Item ROADMAP.md $stage\ }
if (Test-Path README.md)  { Copy-Item README.md  $stage\ }

@"
wac $version - Winamp clone (Windows build)

Run in place (double-click wac.exe, or):
  .\wac.exe skins\base-2.91.wsz

On first launch (empty playlist) the bundled demo.mp3 is queued automatically —
just press play to test audio + the visualizer. Play your own files with
  .\wac.exe --play "C:\path\to\song.mp3"

For the visualizer (the AVS window, opened from the main window), copy the
bundled vis plugin into place once:
  Copy-Item vis\avs.dll "`$env:APPDATA\wac\vis\"
(create the folder first if needed: New-Item -ItemType Directory -Force "`$env:APPDATA\wac\vis")

The bundled AVS presets in vis\avs\presets\ are seeded automatically on first
run; to install them up front: Copy-Item vis\avs\presets\*.avs "`$env:APPDATA\wac\vis\avs\presets\".
In the AVS window: <- -> cycle presets, r = random, Tab = picker, Enter = load.

Config is stored in %APPDATA%\wac\config.toml. Drop extra .wsz skins in
skins\, DSP plugin .dll files in %APPDATA%\wac\plugins\, vis plugin .dll files
in %APPDATA%\wac\vis\, and AVS presets (.avs) in %APPDATA%\wac\vis\avs\presets\.
"@ | Set-Content -Encoding UTF8 "$stage\INSTALL.txt"

$zip = "dist\$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path $stage -DestinationPath $zip
Remove-Item -Recurse -Force $stage

Write-Host ''
Write-Host "packaged: $zip"
Get-Item $zip | Format-List Name, Length
