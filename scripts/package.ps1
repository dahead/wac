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
# Example DSP plugin under plugins\ (NOT auto-loaded — see plugins\README.txt).
$plugin = 'target\release\wac_plugin_tremolo.dll'
if (Test-Path $plugin) {
    New-Item -ItemType Directory -Force -Path "$stage\plugins" | Out-Null
    Copy-Item $plugin "$stage\plugins\"
    @"
Example external DSP plugin (a tremolo / volume LFO). It is NOT loaded
automatically. To try it, copy it into the DSP-plugins folder and enable it in
the app's DSP Plugins panel:

  Copy-Item plugins\wac_plugin_tremolo.dll "`$env:APPDATA\wac\plugins\"

(create the folder first if needed:
  New-Item -ItemType Directory -Force "`$env:APPDATA\wac\plugins")

It's a reference for writing your own DSP plugins (the dsp crate's DspPlugin
trait + export_plugin! macro). wac already has ~16 built-in DSP effects.
"@ | Set-Content -Encoding UTF8 "$stage\plugins\README.txt"
}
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
# The two skins WAC ships with (cyber is the default; wac is the branded skin).
foreach ($s in 'cyber.wsz', 'wac.wsz') {
    if (Test-Path "skins\$s") { Copy-Item "skins\$s" "$stage\skins\" }
    else { Write-Warning "skins\$s not found - release will be missing it" }
}
# Bundled demo track: loaded automatically on a fresh launch (empty playlist).
if (Test-Path assets\demo.mp3) { Copy-Item assets\demo.mp3 $stage\ }
if (Test-Path README.md) { Copy-Item README.md $stage\ }

@"
wac $version - Winamp clone (Windows build)

Run in place (double-click wac.exe, or):
  .\wac.exe skins\cyber.wsz

On first launch (empty playlist) the bundled demo.mp3 is queued automatically —
just press play to test audio + the visualizer. Play your own files with
  .\wac.exe --play "C:\path\to\song.mp3"

The AVS visualizer plugin in vis\ is auto-loaded from beside wac.exe — just open
the AVS window from the main window. In it: <- -> cycle presets, r = random,
Tab = picker, Enter = load. Presets self-seed into %APPDATA%\wac\vis\avs\presets\.

Config is stored in %APPDATA%\wac\config.toml. Drop extra .wsz skins in skins\,
DSP plugin .dll files in %APPDATA%\wac\plugins\, and AVS presets (.avs) in
%APPDATA%\wac\vis\avs\presets\.
"@ | Set-Content -Encoding UTF8 "$stage\INSTALL.txt"

$zip = "dist\$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path $stage -DestinationPath $zip
Remove-Item -Recurse -Force $stage

Write-Host ''
Write-Host "packaged: $zip"
Get-Item $zip | Format-List Name, Length
