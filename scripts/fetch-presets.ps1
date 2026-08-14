<#
.SYNOPSIS
    Download real-world MilkDrop preset packs for the milkdrop vis plugin.
.DESCRIPTION
    Windows counterpart of scripts/fetch-presets.sh (macOS uses the .sh).

    Presets are copyrighted by their authors and not committed to this repo.
    This fetches from the projectM preset mirrors on GitHub:
      presets-milkdrop-original     (~550 presets shipped with classic MilkDrop)
      presets-milkdrop-texture-pack (images used by presets via sampler_<name>)
      presets-cream-of-the-crop     (~9700 community presets - only with -Cream)

    Files land where the plugin scans at startup:
      <Dest>\presets\<pack>\**.milk   (recursive scan)
      <Dest>\textures\                (custom-texture lookup dir)

    Idempotent: a pack whose target directory already has files is skipped.
.PARAMETER Cream
    Also fetch the ~9700-preset community pack (large download).
.PARAMETER Dest
    Target directory. Defaults to %APPDATA%\wac\vis\milkdrop.
.EXAMPLE
    pwsh scripts/fetch-presets.ps1
    pwsh scripts/fetch-presets.ps1 -Cream
#>
param(
    [switch]$Cream,
    [string]$Dest = (Join-Path $env:APPDATA 'wac\vis\milkdrop')
)

$ErrorActionPreference = 'Stop'
# Windows PowerShell 5.1 renders a progress bar per chunk, which dominates the
# runtime of a multi-MB download. Silencing it is worth minutes on the packs.
$ProgressPreference = 'SilentlyContinue'

function Fetch-Pack {
    param(
        [string]$Repo,
        [string]$Subdir,
        [string]$Target,
        [string[]]$Extensions
    )
    if ((Test-Path $Target) -and (Get-ChildItem -Force $Target -ErrorAction SilentlyContinue)) {
        Write-Host ">> $(Split-Path -Leaf $Target) already present - skipping"
        return
    }
    Write-Host ">> fetching $Repo"
    $tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("wac-" + [System.Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $tmp | Out-Null
    try {
        $zip = Join-Path $tmp 'pack.zip'
        $uri = "https://codeload.github.com/projectM-visualizer/$Repo/zip/refs/heads/master"
        # codeload's zip endpoint: no tar dependency, and Expand-Archive is built in.
        # Retry by hand — Invoke-WebRequest gained -MaximumRetryCount only in
        # PowerShell 6, and Windows PowerShell 5.1 is what ships with Windows.
        for ($try = 1; ; $try++) {
            try {
                Invoke-WebRequest -UseBasicParsing -Uri $uri -OutFile $zip
                break
            } catch {
                if ($try -ge 3) { throw }
                Write-Host "   download failed (attempt $try), retrying..."
                Start-Sleep -Seconds (2 * $try)
            }
        }
        Expand-Archive -Path $zip -DestinationPath $tmp -Force
        $src = Join-Path (Join-Path $tmp "$Repo-master") $Subdir
        if (-not (Test-Path $src)) { Write-Error "expected $src in the downloaded pack" }
        New-Item -ItemType Directory -Force -Path $Target | Out-Null
        $files = Get-ChildItem -Recurse -File $src |
            Where-Object { $Extensions -contains $_.Extension.ToLowerInvariant() }
        # -LiteralPath is required, not stylistic: PowerShell treats [ ] in a
        # -Path as a character-class wildcard, and ~40 MilkDrop presets have
        # bracketed names like "mushroom rainbows[acid Storm].milk". With -Path
        # they silently fail to copy — no error, just a short preset list.
        foreach ($f in $files) { Copy-Item -LiteralPath $f.FullName -Destination $Target }
        Write-Host "   $($files.Count) files -> $Target"
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }
}

Fetch-Pack -Repo 'presets-milkdrop-original' -Subdir 'Milkdrop-Original' `
    -Target (Join-Path $Dest 'presets\milkdrop-original') -Extensions '.milk'
Fetch-Pack -Repo 'presets-milkdrop-texture-pack' -Subdir 'textures' `
    -Target (Join-Path $Dest 'textures') -Extensions '.jpg', '.png', '.tga', '.bmp'
if ($Cream) {
    Fetch-Pack -Repo 'presets-cream-of-the-crop' -Subdir '' `
        -Target (Join-Path $Dest 'presets\cream-of-the-crop') -Extensions '.milk'
}

Write-Host ''
$n = (Get-ChildItem -Recurse -File -Filter *.milk (Join-Path $Dest 'presets')).Count
Write-Host "presets under $Dest\presets\: $n"
