<#
.SYNOPSIS
    Build wac (release) and the example DSP plugin on Windows.
.DESCRIPTION
    Native Windows build. cpal uses WASAPI and wgpu uses DX12/Vulkan, so no
    ALSA / pkg-config is needed (unlike the Linux build.sh). Run from any
    directory; the script locates the repo root itself.
.PARAMETER Debug
    Build the debug profile instead of release.
.EXAMPLE
    pwsh scripts/build.ps1
    pwsh scripts/build.ps1 -Debug
#>
param([switch]$Debug)

$ErrorActionPreference = 'Stop'

# Repo root = parent of this script's directory.
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$profile = 'release'
$flag = '--release'
if ($Debug) {
    $profile = 'debug'
    $flag = ''
}

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Write-Error 'cargo not found - install Rust (https://rustup.rs) and the MSVC toolchain.'
}

Write-Host ">> building workspace ($profile)..."
# Workspace build includes the cdylib example plugin.
if ($flag) { cargo build $flag --workspace } else { cargo build --workspace }
if ($LASTEXITCODE -ne 0) { Write-Error "cargo build failed ($LASTEXITCODE)" }

Write-Host ''
Write-Host 'built:'
Write-Host "  binary:      target\$profile\wac.exe"
Write-Host "  dsp plugin:  target\$profile\wac_plugin_tremolo.dll"
Write-Host "  vis plugin:  target\$profile\avs.dll"
Write-Host ''
Write-Host 'To load the visualizer, copy avs.dll into %APPDATA%\wac\vis\:'
Write-Host "  Copy-Item target\$profile\avs.dll `"`$env:APPDATA\wac\vis\`""
Write-Host ''
Write-Host 'AVS presets live in avs\presets\ (committed). They self-seed into'
Write-Host '%APPDATA%\wac\vis\avs\presets\ on first run; regenerate them after'
Write-Host 'editing avs\src\builtin_presets.rs with:'
Write-Host '  cargo run -p avs --example gen_presets'
