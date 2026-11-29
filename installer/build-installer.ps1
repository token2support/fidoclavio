<#
.SYNOPSIS
  Builds FidoClavio (Rust) and the installer FidoClavio-Setup-<version>.exe.

.DESCRIPTION
  1. cargo build --release (target x86_64-pc-windows-msvc) -> a single FidoClavio.exe, no DLLs.
  2. Inno Setup 6 (ISCC) -> installer\Output\FidoClavio-Setup-<version>.exe

  Requires: Rust (rustup, MSVC toolchain + Visual Studio Build Tools), Inno Setup 6
  (winget install Rustlang.Rustup Microsoft.VisualStudio.2022.BuildTools JRSoftware.InnoSetup).

.EXAMPLE
  pwsh .\installer\build-installer.ps1 -Version 0.1.0
#>
param([string] $Version = '0.2.1')

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Push-Location $root
try {
    Write-Host "cargo build --release..." -ForegroundColor Cyan
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed." }

    $exe = Join-Path $root 'target\release\fidoclavio.exe'
    if (-not (Test-Path $exe)) { throw "Not found: $exe" }

    $stage = Join-Path $root 'publish'
    if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
    New-Item -ItemType Directory -Path $stage | Out-Null
    Copy-Item $exe (Join-Path $stage 'FidoClavio.exe')
    Copy-Item (Join-Path $root 'README.md') $stage -ErrorAction SilentlyContinue

    $cmd  = Get-Command iscc.exe -ErrorAction SilentlyContinue
    $iscc = if ($cmd) { $cmd.Source } else {
        @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe") |
            Where-Object { Test-Path $_ } | Select-Object -First 1
    }
    if (-not $iscc) { throw "Inno Setup 6 not found. Install it: winget install JRSoftware.InnoSetup" }

    Write-Host "Inno Setup: $iscc" -ForegroundColor Cyan
    & $iscc "/DAppVersion=$Version" "/DSourceDir=$stage" (Join-Path $PSScriptRoot 'FidoClavio.iss')
    if ($LASTEXITCODE -ne 0) { throw "ISCC failed." }

    Get-ChildItem (Join-Path $PSScriptRoot 'Output') -Filter *.exe |
        ForEach-Object { Write-Host "`nDone: $($_.FullName)" -ForegroundColor Green }
}
finally {
    Pop-Location
}
