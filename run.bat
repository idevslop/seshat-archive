@echo off
setlocal
cd /d "%~dp0"

if not exist "target\release\SeshatArchive.exe" (
  echo Building Seshat Archive...
  cargo build --release
  if errorlevel 1 (
    pause
    exit /b 1
  )
)

start "" "target\release\SeshatArchive.exe"
