@echo off
setlocal
cd /d "%~dp0"
cargo build --release
if errorlevel 1 (
  pause
  exit /b 1
)
echo.
echo Built: %~dp0target\release\seshat-native.exe
pause
