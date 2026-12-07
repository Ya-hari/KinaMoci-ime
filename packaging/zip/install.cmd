@echo off
rem Keep this file ASCII only (cmd reads it in the console code page).
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\windows\install.ps1" -Dll "%~dp0bin\kinamoci_tsf.dll" -Server "%~dp0bin\kinamoci-server.exe" -Ctl "%~dp0bin\kinamoci-ctl.exe" -DataDir "%~dp0data" %*
echo.
pause
