@echo off
setlocal
cd /d "%~dp0"

for /f %%i in ('powershell -NoProfile -Command "Get-Date -Format yyyy-MM-dd_HH-mm-ss-fff"') do set "STAMP=%%i"
set "OUT=outputs\%STAMP%"
set "STAGE=%OUT%\app"
set "THROTTLE_STAGE=%CD%\%STAGE%"
for /f "tokens=3" %%v in ('findstr /b "version =" Cargo.toml') do set "THROTTLE_VERSION=%%~v"

if not defined THROTTLE_VERSION (
  echo Could not read the app version from Cargo.toml.
  exit /b 1
)
if not exist "%STAGE%" mkdir "%STAGE%"

echo Building Throttle %THROTTLE_VERSION%...
cargo build --release --bin throttle
if errorlevel 1 (
  set "ERR=%errorlevel%"
  echo.
  echo Build failed with exit code %ERR%.
  echo Press any key to close, or this window will close automatically in 50 seconds.
  timeout /t 50
  exit /b %ERR%
)

copy /y target\release\throttle.exe "%STAGE%\throttle.exe" >nul || goto :copy_fail
copy /y vendor\WinDivert-2.2.2-A\x64\WinDivert.dll "%STAGE%\WinDivert.dll" >nul || goto :copy_fail
copy /y vendor\WinDivert-2.2.2-A\x64\WinDivert64.sys "%STAGE%\WinDivert64.sys" >nul || goto :copy_fail
copy /y vendor\WinDivert-2.2.2-A\LICENSE "%STAGE%\WinDivert-LICENSE.txt" >nul || goto :copy_fail
goto :copy_ok

:copy_fail
echo.
echo Failed to copy release files to "%STAGE%".
echo Press any key to close, or this window will close automatically in 50 seconds.
timeout /t 50
exit /b 1

:copy_ok
set "ISCC=%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe"
if not exist "%ISCC%" set "ISCC=%ProgramFiles%\Inno Setup 6\ISCC.exe"
if not exist "%ISCC%" (
  echo.
  echo Build is successful!
  echo Release files staged in: %CD%\%STAGE%
  echo (Inno Setup 6 not found, skipping Setup installer.)
  echo.
  echo Press any key to continue, or this window will close automatically in 50 seconds.
  timeout /t 50
  exit /b 0
)

"%ISCC%" installer.iss
if errorlevel 1 (
  set "ERR=%errorlevel%"
  echo.
  echo Installer build failed with exit code %ERR%.
  echo Press any key to close, or this window will close automatically in 50 seconds.
  timeout /t 50
  exit /b %ERR%
)
echo.
echo Build is successful!
echo Build output: %CD%\%OUT%
echo Setup: %CD%\%OUT%\Throttle-Setup.exe
echo.
echo Press any key to continue, or this window will close automatically in 50 seconds.
timeout /t 50
exit /b 0
