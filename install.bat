@echo off
setlocal
net session >nul 2>&1 || (echo Right-click this file and choose "Run as administrator". & pause & exit /b 1)
cd /d "%~dp0"
set "DIR=%ProgramFiles%\EonaCat.Gaming"
set "BK=%DIR%\registry-backup.txt"

rem Install from a prebuilt release binary. End users do not need Rust or Cargo.
set "SOURCE=%~dp0EonaCat.Gaming.exe"
if not exist "%SOURCE%" set "SOURCE=%~dp0bin\EonaCat.Gaming.exe"
if not exist "%SOURCE%" (
  echo EonaCat.Gaming.exe was not found.
  echo Place the prebuilt Windows release executable beside install.bat
  echo or in the bin folder, then run Setup.bat again.
  echo This source archive does not contain a compiled executable.
  pause
  exit /b 1
)

schtasks /end /tn EonaCat.Gaming >nul 2>&1
taskkill /im EonaCat.Gaming.exe /f >nul 2>&1
if exist "%DIR%\plan.txt" for /f "usebackq" %%P in ("%DIR%\plan.txt") do powercfg /setactive %%P
if not exist "%DIR%" mkdir "%DIR%"
copy /y "%SOURCE%" "%DIR%\EonaCat.Gaming.exe" >nul || (echo Copy failed. & pause & exit /b 1)

rem Back up current settings (first install only)
if not exist "%DIR%\plan.txt" powershell -NoProfile -Command "[regex]::Match((powercfg /getactivescheme),'[0-9a-f-]{36}').Value" > "%DIR%\plan.txt"
if not exist "%BK%" (
  call :save "HKCU\System\GameConfigStore" GameDVR_Enabled
  call :save "HKCU\Software\Microsoft\Windows\CurrentVersion\GameDVR" AppCaptureEnabled
  call :save "HKCU\Software\Microsoft\GameBar" AutoGameModeEnabled
)

rem Turn off background recording, turn on Game Mode
reg add "HKCU\System\GameConfigStore" /v GameDVR_Enabled /t REG_DWORD /d 0 /f >nul
reg add "HKCU\Software\Microsoft\Windows\CurrentVersion\GameDVR" /v AppCaptureEnabled /t REG_DWORD /d 0 /f >nul
reg add "HKCU\Software\Microsoft\GameBar" /v AutoGameModeEnabled /t REG_DWORD /d 1 /f >nul

powershell -NoProfile -Command "$u=\"$env:USERDOMAIN\$env:USERNAME\"; $a=New-ScheduledTaskAction -Execute \"$env:DIR\EonaCat.Gaming.exe\"; $t=New-ScheduledTaskTrigger -AtLogOn -User $u; $p=New-ScheduledTaskPrincipal -UserId $u -LogonType Interactive -RunLevel Highest; $s=New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit 0; Register-ScheduledTask EonaCat.Gaming -Action $a -Trigger $t -Principal $p -Settings $s -Force -ErrorAction Stop | Out-Null" || (echo Could not create the startup task. & pause & exit /b 1)
schtasks /run /tn EonaCat.Gaming >nul
echo Installed. Press Alt+F12 to show the FPS overlay.
pause
exit /b 0

:save
set "old="
for /f "tokens=3" %%A in ('reg query "%~1" /v %2 2^>nul ^| find "REG_DWORD"') do set "old=%%A"
if defined old (>>"%BK%" echo add "%~1" /v %2 /t REG_DWORD /d %old% /f) else (>>"%BK%" echo delete "%~1" /v %2 /f)
exit /b 0
