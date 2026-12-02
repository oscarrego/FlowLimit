@echo off
setlocal
cd /d "%~dp0\preview"
if not exist node_modules\vite\bin\vite.js (
  echo Installing preview dependencies...
  call npm install
  if errorlevel 1 (
    pause
    exit /b 1
  )
)
call npm run dev -- --open
