@echo off
rem Builds the release version and puts it into dist\NightRun.exe
rem Usage: build.bat [patch^|minor^|major^|nobump] [nopause]
rem The version in Cargo.toml is raised first (patch by default) and put back if the build fails.
setlocal
set "BUMP=patch"
set "NOPAUSE="
for %%a in (%*) do (
    if /i "%%a"=="nopause" (set "NOPAUSE=1") else set "BUMP=%%a"
)
cd /d "%~dp0"
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"

where cargo >nul 2>nul
if errorlevel 1 (
    echo ERROR: Rust ^(cargo^) not found. Install it from https://rustup.rs
    goto :fail
)

copy /y Cargo.toml "%TEMP%\nightrun-Cargo.toml.bak" >nul
if exist Cargo.lock copy /y Cargo.lock "%TEMP%\nightrun-Cargo.lock.bak" >nul
powershell -NoProfile -ExecutionPolicy Bypass -File tools\bump-version.ps1 %BUMP%
if errorlevel 1 goto :fail

cargo build --release -p nightrun-app
if errorlevel 1 goto :restore

if not exist dist mkdir dist
copy /y target\release\nightrun-app.exe dist\NightRun.exe >nul
if errorlevel 1 (
    echo ERROR: could not overwrite dist\NightRun.exe - close the running NightRun and try again.
    goto :restore
)

echo.
echo DONE: %~dp0dist\NightRun.exe
if not defined NOPAUSE pause
exit /b 0

:restore
copy /y "%TEMP%\nightrun-Cargo.toml.bak" Cargo.toml >nul
if exist "%TEMP%\nightrun-Cargo.lock.bak" copy /y "%TEMP%\nightrun-Cargo.lock.bak" Cargo.lock >nul

:fail
echo.
echo BUILD FAILED
if not defined NOPAUSE pause
exit /b 1
