@echo off
rem Keep this file ASCII only (cmd reads it in the console code page).
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\windows\uninstall.ps1" -Clean %*
echo.
pause
