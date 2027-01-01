@echo off
set "SELF=%~f0"
net session >nul 2>&1 || (powershell -NoProfile -Command "Start-Process -FilePath $env:SELF -Verb RunAs" & exit /b)
start "" powershell -NoProfile -STA -WindowStyle Hidden -ExecutionPolicy Bypass -File "%~dp0setup.ps1"
