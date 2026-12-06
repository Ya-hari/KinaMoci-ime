@echo off
rem Double-click to run the KinaMoci recovery. This only shows the state first; nothing is changed until you choose a step.
rem See docs\recovery.md. Keep this file ASCII only (cmd reads it in the console code page).
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0recover.ps1" %*
echo.
pause
