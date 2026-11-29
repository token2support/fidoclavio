@echo off
rem Builds FidoClavio. Arguments are passed to build.ps1: -Installer, -Dev
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0build.ps1" %*
