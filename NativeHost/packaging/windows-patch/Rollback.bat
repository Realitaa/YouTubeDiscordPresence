@echo off
setlocal
title YouTubeDiscordPresence Patch - Rollback to Node Host

REM Relaunch PowerShell elevated if needed (target folder is in Program Files).
net session >nul 2>&1
if %errorlevel% neq 0 (
    echo Requesting administrator rights...
    powershell -NoProfile -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
    exit /b
)

cd /d "%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0Rollback.ps1" %*
set RC=%errorlevel%
echo.
pause
exit /b %RC%
