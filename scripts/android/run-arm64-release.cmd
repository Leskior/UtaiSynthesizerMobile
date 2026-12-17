@echo off
setlocal
if "%~1"=="" exit /b 2
if "%~2"=="" exit /b 2
set "UTAI_RVC_MOBILE_ASSET_REPO=%~1"
set "LOG_DIR=%~dp0..\..\releases"
if not exist "%LOG_DIR%\" mkdir "%LOG_DIR%" || exit /b 3
set "LOG=%LOG_DIR%\arm64-release-%~2"
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0build-arm64.ps1" -Configuration Release > "%LOG%.log" 2>&1
set "BUILD_EXIT=%ERRORLEVEL%"
> "%LOG%.exit" echo %BUILD_EXIT%
exit /b %BUILD_EXIT%
