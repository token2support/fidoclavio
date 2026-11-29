<#
.SYNOPSIS
  Builds FidoClavio.

.DESCRIPTION
  Default: release build -> a portable folder dist\FidoClavio (FidoClavio.exe + README).
  -Installer : also builds installer\Output\FidoClavio-Setup-<version>.exe (needs Inno Setup 6).
  -Dev       : debug build with a console window (shows log output), no packaging.

.EXAMPLE
  .\build.ps1
  .\build.ps1 -Installer
  .\build.ps1 -Dev
#>
param(
    [switch] $Installer,
    [switch] $Dev
)

$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw "Rust is not installed. Install it: winget install Rustlang.Rustup (and Visual Studio Build Tools with C++)."
}

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"(.+)"').Matches[0].Groups[1].Value

if ($Dev) {
    cargo build
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed." }
    Write-Host "`nDebug build: target\debug\fidoclavio.exe (run it as administrator)" -ForegroundColor Green
    return
}

Write-Host "Building FidoClavio $version..." -ForegroundColor Cyan
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "cargo build failed." }

$dist = Join-Path $PSScriptRoot 'dist\FidoClavio'
if (Test-Path $dist) { Remove-Item $dist -Recurse -Force }
New-Item -ItemType Directory -Path $dist | Out-Null
Copy-Item 'target\release\fidoclavio.exe' (Join-Path $dist 'FidoClavio.exe')
Copy-Item 'README.md' $dist
Write-Host "Portable folder: $dist" -ForegroundColor Green

if ($Installer) {
    & (Join-Path $PSScriptRoot 'installer\build-installer.ps1') -Version $version
}
