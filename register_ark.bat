@echo off
setlocal
cd /d "%~dp0"

set "ARK=%~dp0target\debug\ark.exe"
if not exist "%ARK%" set "ARK=%~dp0target\release\ark.exe"
if not exist "%ARK%" (
    echo No se encontro ark.exe. Compila primero con: cargo build
    pause
    exit /b 1
)

echo Registrando la asociacion de archivos .ark con AutoRustKey...
echo (Esto solo afecta a tu usuario, no requiere administrador)
echo.

:: ProgId
reg add "HKCU\Software\Classes\AutoRustKeyScript" /ve /d "AutoRustKey Script" /f >nul
reg add "HKCU\Software\Classes\AutoRustKeyScript\DefaultIcon" /ve /d "\"%ARK%\",0" /f >nul
reg add "HKCU\Software\Classes\AutoRustKeyScript\shell\open\command" /ve /d "\"%ARK%\" \"%%1\"" /f >nul

:: Extension
reg add "HKCU\Software\Classes\.ark" /ve /d "AutoRustKeyScript" /f >nul

:: Notificar al shell
powershell -NoProfile -Command "[void][System.Runtime.InteropServices.Marshal]::ReleaseComObject((New-Object -ComObject Shell.Application))" >nul 2>&1

echo Listo. Los archivos .ark se abriran con AutoRustKey.
echo (Puede que necesites cerrar y reabrir el Explorador para ver el icono.)
echo.
pause