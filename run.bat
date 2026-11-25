@echo off
setlocal

set "PATH=%ProgramFiles%\Git\cmd;%ProgramFiles%\Git\usr\bin;%ProgramFiles%\Git\ucrt64\bin;%PATH%"
set "APP=%~dp0rust\target\debug\git-gui-rust.exe"
if not exist "%APP%" goto missing
if not "%~1"=="" goto launch_args
pushd "%~dp0."
start "" "%APP%"
popd
exit /b

:launch_args
start "" "%APP%" %*
exit /b

:missing
echo Git GUI Rust was not found at:
echo "%APP%"
echo.
echo Build it with "%~dp0build.bat"
exit /b 1
