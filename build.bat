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
cargo build --release --bin throttle --bin throttle-uninstaller
if errorlevel 1 exit /b %errorlevel%

copy /y target\release\throttle.exe "%STAGE%\throttle.exe" >nul || exit /b 1
copy /y vendor\WinDivert-2.2.2-A\x64\WinDivert.dll "%STAGE%\WinDivert.dll" >nul || exit /b 1
copy /y vendor\WinDivert-2.2.2-A\x64\WinDivert64.sys "%STAGE%\WinDivert64.sys" >nul || exit /b 1
copy /y vendor\WinDivert-2.2.2-A\LICENSE "%STAGE%\WinDivert-LICENSE.txt" >nul || exit /b 1
copy /y target\release\throttle-uninstaller.exe "%OUT%\Throttle-Uninstall.exe" >nul || exit /b 1

set "ISCC=%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe"
if not exist "%ISCC%" set "ISCC=%ProgramFiles%\Inno Setup 6\ISCC.exe"
if not exist "%ISCC%" (
  echo Install Inno Setup 6 to create the setup and one-click uninstaller.
  echo The release files are staged in "%STAGE%".
  exit /b 2
)

"%ISCC%" installer.iss
if errorlevel 1 exit /b %errorlevel%
echo.
echo Build complete: %CD%\%OUT%
echo Setup: %CD%\%OUT%\Throttle-Setup.exe
echo One-click uninstaller: %CD%\%OUT%\Throttle-Uninstall.exe
