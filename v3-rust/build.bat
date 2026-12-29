@echo off
REM Builds dist\IPChanger.exe. See README.md for the required tools.
setlocal
cd /d "%~dp0"

where cargo >nul 2>nul
if errorlevel 1 (
    echo ERROR: cargo was not found. Install Rust from https://rustup.rs and open a new window.
    goto :fail
)

cargo build --release --locked --bin IPChanger --target-dir target
if errorlevel 1 goto :fail

if not exist dist mkdir dist
copy /y target\release\IPChanger.exe dist\IPChanger.exe >nul
if errorlevel 1 (
    echo ERROR: dist\IPChanger.exe could not be replaced. Quit IP Changer from the tray and try again.
    goto :fail
)

echo.
echo Done: %~dp0dist\IPChanger.exe
pause
exit /b 0

:fail
echo.
echo Build failed.
pause
exit /b 1
