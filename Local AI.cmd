@echo off
rem Opens the Local AI menu. (cd to TEMP so Uninstall can delete this folder.)
set "MENU=%~dp0app\scripts\menu.ps1"
cd /d "%TEMP%"
powershell -NoProfile -ExecutionPolicy Bypass -File "%MENU%" || pause & exit /b
