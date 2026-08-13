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
# Workspace build includes the cdylib example + vis plugins. cargo writes its
# progress to stderr; under $ErrorActionPreference='Stop' that would be promoted
# to a terminating error, so drop to 'Continue' for the build and gate on the
# real exit code instead.
$prevEAP = $ErrorActionPreference
$ErrorActionPreference = 'Continue'
if ($flag) { cargo build $flag --workspace } else { cargo build --workspace }
$code = $LASTEXITCODE
$ErrorActionPreference = $prevEAP
if ($code -ne 0) { Write-Error "cargo build failed ($code)" }

Write-Host ''
Write-Host 'built:'
Write-Host "  binary:      target\$profile\wac.exe"
Write-Host "  vis plugins: target\$profile\avs.dll, target\$profile\milkdrop.dll"
Write-Host ''
Write-Host 'To load the visualizers, copy the plugin DLLs into %APPDATA%\wac\vis\:'
Write-Host "  Copy-Item target\$profile\avs.dll,target\$profile\milkdrop.dll `"`$env:APPDATA\wac\vis\`""
Write-Host ''
Write-Host 'AVS presets live in avs\presets\ (committed). They self-seed into'
Write-Host '%APPDATA%\wac\vis\avs\presets\ on first run; regenerate them after'
Write-Host 'editing avs\src\builtin_presets.rs with:'
Write-Host '  cargo run -p avs --example gen_presets'
