<#
.SYNOPSIS
    Download the public default skins from the Winamp Skin Museum.
.DESCRIPTION
    Skins are copyrighted by their authors and not committed to this repo, so a
    fresh clone has none. This fetches the two public defaults the app ships with:
      base-2.91.wsz               (Winamp 2 style - the default skin)
      Winamp3_Classified_v5.5.wsz (Winamp 3 style - alternate, 's' to hot-swap)

    Idempotent: skips files already present, verifies each download's MD5.
.PARAMETER Dest
    Destination directory (default: skins).
.EXAMPLE
    pwsh scripts/fetch-skins.ps1
    pwsh scripts/fetch-skins.ps1 -Dest C:\path\to\skins
#>
param([string]$Dest = 'skins')

$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

# Museum serves raw archives at https://r2.webampskins.org/skins/<md5>.wsz.
$baseUrl = 'https://r2.webampskins.org/skins'

$skins = @(
    @{ Name = 'base-2.91.wsz';               Md5 = '5e4f10275dcb1fb211d4a8b4f1bda236' }
    @{ Name = 'Winamp3_Classified_v5.5.wsz'; Md5 = 'cd251187a5e6ff54ce938d26f1f2de02' }
)

New-Item -ItemType Directory -Force -Path $Dest | Out-Null

foreach ($skin in $skins) {
    $out = Join-Path $Dest $skin.Name

    if (Test-Path $out) {
        Write-Host ">> $($skin.Name) already present - skipping"
        continue
    }

    Write-Host ">> fetching $($skin.Name)"
    Invoke-WebRequest -Uri "$baseUrl/$($skin.Md5).wsz" -OutFile $out

    $got = (Get-FileHash -Path $out -Algorithm MD5).Hash.ToLower()
    if ($got -ne $skin.Md5) {
        Remove-Item -Force $out
        Write-Error "$($skin.Name) checksum mismatch (got $got, want $($skin.Md5))"
    }
    Write-Host "   ok ($($skin.Md5))"
}

Write-Host ''
Write-Host "skins in $Dest\:"
Get-ChildItem -Path $Dest -Filter *.wsz | ForEach-Object { Write-Host "  $($_.Name)" }
