<#
.SYNOPSIS
    Build a release and assemble a distributable Windows zip under dist\.
.DESCRIPTION
    Produces dist\wac-<version>-<arch>-windows.zip containing wac.exe, the
    bundled skins, the demo track, the AVS + MilkDrop visualizer plugins with
    both preset sets, the fetch-presets.ps1 preset downloader, and a README.
    Updates this artifact's line in dist\SHA256SUMS (other platforms' lines
    are kept).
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
# them from vis\. Every platform's archive ships *both* plugins and *both*
# preset sets, so a missing piece is a hard error: silently skipping one is how
# a release went out without MilkDrop in it.
foreach ($p in 'avs', 'milkdrop') {
    $lib = "target\release\$p.dll"
    if (-not (Test-Path $lib)) { Write-Error "$lib not built - run scripts\build.ps1" }
    Copy-Item $lib $stage\vis\
}
# Bundled presets for both vis plugins (the app also self-seeds these on first
# run, but shipping them makes the files visible and editable).
foreach ($p in @{ crate = 'avs'; ext = '*.avs' }, @{ crate = 'milkdrop'; ext = '*.milk' }) {
    $src = Join-Path $p.crate 'presets'
    if (-not (Test-Path (Join-Path $src $p.ext))) { Write-Error "no $($p.ext) presets in $src\" }
    New-Item -ItemType Directory -Force -Path "$stage\vis\$($p.crate)\presets" | Out-Null
    Copy-Item (Join-Path $src $p.ext) "$stage\vis\$($p.crate)\presets\"
}
# The two skins WAC ships with (cyber is the default; wac is the branded skin).
foreach ($s in 'cyber.wsz', 'wac.wsz') {
    if (-not (Test-Path "skins\$s")) { Write-Error "skins\$s not found" }
    Copy-Item "skins\$s" "$stage\skins\"
}
# Bundled demo track: loaded automatically on a fresh launch (empty playlist).
if (Test-Path assets\demo.mp3) { Copy-Item assets\demo.mp3 $stage\ }
if (Test-Path README.md) { Copy-Item README.md $stage\ }
# The classic MilkDrop preset packs are third-party copyrighted work and are
# never bundled; ship the standalone downloader instead (it defaults to
# %APPDATA%\wac, so it works from inside the unpacked archive).
Copy-Item scripts\fetch-presets.ps1 $stage\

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

The ~550 classic MilkDrop presets are copyrighted by their authors and not
bundled; run
  powershell -ExecutionPolicy Bypass -File fetch-presets.ps1
to download them (plus the texture pack) into %APPDATA%\wac\vis\milkdrop\.
Add -Cream for the ~9700-preset community pack.

Config is stored in %APPDATA%\wac\config.toml. Drop extra .wsz skins in skins\,
DSP plugin .dll files in %APPDATA%\wac\plugins\, and extra presets (.avs/.milk)
in the vis preset folders above.
"@ | Set-Content -Encoding UTF8 "$stage\INSTALL.txt"

$zip = "dist\$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
# Not Compress-Archive: on Windows PowerShell 5.1 it writes backslash path
# separators, which the ZIP spec forbids (APPNOTE 4.4.17). Windows tolerates it,
# but `unzip` warns and Python's zipfile / macOS Archive Utility create files
# with literal backslashes in their names. Build the archive entry by entry with
# explicit forward-slash names instead.
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$zipFull = Join-Path (Get-Location) $zip
$stageFull = (Resolve-Path $stage).Path
$fs = [System.IO.File]::Open($zipFull, [System.IO.FileMode]::CreateNew)
try {
    $ar = New-Object System.IO.Compression.ZipArchive($fs, [System.IO.Compression.ZipArchiveMode]::Create)
    try {
        foreach ($f in Get-ChildItem -Recurse -File $stageFull | Sort-Object FullName) {
            $rel = $f.FullName.Substring($stageFull.Length).TrimStart('\') -replace '\\', '/'
            [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                $ar, $f.FullName, "$name/$rel",
                [System.IO.Compression.CompressionLevel]::Optimal)
        }
    } finally { $ar.Dispose() }
} finally { $fs.Dispose() }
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
