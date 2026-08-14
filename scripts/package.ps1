<#
.SYNOPSIS
    Build a release and assemble a distributable Windows zip under dist\.
.DESCRIPTION
    Produces dist\wac-<version>-<arch>-windows.zip containing wac.exe, the
    bundled skins, the demo track, the AVS + MilkDrop visualizer plugins with
    both preset sets, and a README. Updates this artifact's line in
    dist\SHA256SUMS (other platforms' lines are kept).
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
# Visualizer plugins (AVS + MilkDrop) — beside the binary so the app auto-loads
# them from vis\.
$vis = 'target\release\avs.dll'
if (Test-Path $vis) { Copy-Item $vis $stage\vis\ }
$vis2 = 'target\release\milkdrop.dll'
if (Test-Path $vis2) { Copy-Item $vis2 $stage\vis\ }
# Bundled presets for both vis plugins (the app also self-seeds these on first
# run, but shipping them makes the files visible and editable).
if (Test-Path avs\presets) {
    New-Item -ItemType Directory -Force -Path "$stage\vis\avs\presets" | Out-Null
    Copy-Item avs\presets\*.avs "$stage\vis\avs\presets\"
}
if (Test-Path milkdrop\presets) {
    New-Item -ItemType Directory -Force -Path "$stage\vis\milkdrop\presets" | Out-Null
    Copy-Item milkdrop\presets\*.milk "$stage\vis\milkdrop\presets\"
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

The AVS and MilkDrop visualizer plugins in vis\ are auto-loaded from beside
wac.exe — just open the vis window from the main window (the settings panel's
VIS PLUGIN row switches between them). In it: <- -> cycle presets, r = random,
Tab = picker, Enter = load. Presets self-seed into
%APPDATA%\wac\vis\avs\presets\ and %APPDATA%\wac\vis\milkdrop\presets\.

Config is stored in %APPDATA%\wac\config.toml. Drop extra .wsz skins in skins\,
DSP plugin .dll files in %APPDATA%\wac\plugins\, and extra presets (.avs/.milk)
in the vis preset folders above.
"@ | Set-Content -Encoding UTF8 "$stage\INSTALL.txt"

$zip = "dist\$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path $stage -DestinationPath $zip
Remove-Item -Recurse -Force $stage

# Refresh this artifact's line in dist\SHA256SUMS, keeping other platforms'
# lines (each platform's package script maintains its own entry).
Write-Host '>> updating dist\SHA256SUMS...'
$sums = 'dist\SHA256SUMS'
$hash = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLowerInvariant()
$lines = @()
if (Test-Path $sums) {
    # @(...) matters: a single-line SHA256SUMS makes Get-Content return one
    # String, and `+=` would then concatenate instead of appending an element.
    $lines = @(Get-Content $sums | Where-Object { $_ -notmatch [regex]::Escape("$name.zip") + '$' })
}
$lines += "$hash  $name.zip"
# LF-only, sorted by file name — matches what sha256sum writes on Linux/macOS.
($lines | Sort-Object { ($_ -split '  ', 2)[1] }) -join "`n" | Set-Content -NoNewline -Encoding ascii $sums
Add-Content -NoNewline -Encoding ascii $sums "`n"

Write-Host ''
Write-Host "packaged: $zip"
Get-Item $zip | Format-List Name, Length
