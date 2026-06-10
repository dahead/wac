<#
.SYNOPSIS
    Download real-world AVS presets from visbot/vis_avs for LOCAL testing only.
.DESCRIPTION
    Fetches the classic .avs presets from
    https://github.com/visbot/vis_avs/tree/main/avs/vis_avs/presets into
    avs/presets-test/ (gitignored) and copies them into the runtime vis-presets
    directory (%APPDATA%\wac\vis\avs\presets) so the running app can load them.

    These are third-party presets used only to exercise the AVS parser/engine
    against real content — they are NOT bundled and NOT deployed (package.ps1 /
    install.sh ship only the in-house presets in avs/presets/).
.EXAMPLE
    pwsh scripts/fetch-avs-presets.ps1
#>
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$dest = Join-Path $root 'avs\presets-test'
New-Item -ItemType Directory -Force -Path $dest | Out-Null

$api = 'https://api.github.com/repos/visbot/vis_avs/contents/avs/vis_avs/presets'
$headers = @{ 'User-Agent' = 'wac-fetch-avs-presets' }
Write-Host ">> listing $api"
$items = Invoke-RestMethod -Uri $api -Headers $headers
$files = @($items | Where-Object { $_.type -eq 'file' -and $_.name -like '*.avs' })
Write-Host ">> downloading $($files.Count) presets to $dest"
foreach ($f in $files) {
    $out = Join-Path $dest $f.name
    Invoke-WebRequest -Uri $f.download_url -OutFile $out -Headers $headers
}

# Copy into the runtime presets dir so the app picks them up alongside the
# bundled in-house presets.
$runtime = Join-Path $env:APPDATA 'wac\vis\avs\presets'
New-Item -ItemType Directory -Force -Path $runtime | Out-Null
Copy-Item (Join-Path $dest '*.avs') $runtime -Force

Write-Host ''
Write-Host "fetched $($files.Count) presets:"
Write-Host "  repo (gitignored): $dest"
Write-Host "  runtime (loaded):  $runtime"
