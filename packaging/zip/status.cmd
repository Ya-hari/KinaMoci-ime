@echo off
rem Keep this file ASCII only (cmd reads it in the console code page).
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\windows\status.ps1" %*
echo.
pause
