@echo off
setlocal
cd /d "%~dp0"
cargo build --release
if errorlevel 1 (
  echo Build failed.
  pause
  exit /b 1
)
echo Build complete: target\release\throttle.exe
pause
