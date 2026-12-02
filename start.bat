@echo off
setlocal
cd /d "%~dp0preview"
if not exist node_modules\vite\bin\vite.js (
  echo Installing preview dependencies...
  call npm install
  if errorlevel 1 exit /b %errorlevel%
)
call npm run dev -- --host 127.0.0.1 --open
