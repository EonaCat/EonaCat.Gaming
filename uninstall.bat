@echo off
setlocal
net session >nul 2>&1 || (echo Right-click this file and choose "Run as administrator". & pause & exit /b 1)
set "DIR=%ProgramFiles%\EonaCat.Gaming"

rem Ask the app to close cleanly, then force it if needed
taskkill /im EonaCat.Gaming.exe >nul 2>&1
timeout /t 3 /nobreak >nul
taskkill /im EonaCat.Gaming.exe /f >nul 2>&1
schtasks /delete /tn EonaCat.Gaming /f >nul 2>&1
logman stop EonaCat.GamingTrace -ets >nul 2>&1

if exist "%DIR%\registry-backup.txt" for /f "usebackq delims=" %%L in ("%DIR%\registry-backup.txt") do reg %%L >nul 2>&1
if exist "%DIR%\gpu-added.txt" for /f "usebackq delims=" %%G in ("%DIR%\gpu-added.txt") do reg delete "HKCU\Software\Microsoft\DirectX\UserGpuPreferences" /v "%%G" /f >nul 2>&1
set "PLAN="
if exist "%DIR%\plan.txt" set /p PLAN=<"%DIR%\plan.txt"
if defined PLAN powercfg /setactive %PLAN%

rmdir /s /q "%DIR%"
echo Uninstalled and previous settings restored.
pause
