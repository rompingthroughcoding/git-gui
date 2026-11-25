@echo off
rem Copilot session: 8a4f04e0-6200-41d7-9dce-1cf11c9649c5; title: Build and run scripts
setlocal

where cargo >nul 2>&1
if errorlevel 1 goto missing_cargo

cargo build --manifest-path "%~dp0rust\Cargo.toml" --bin git-gui-rust %*
if errorlevel 1 exit /b 1

echo.
echo Built "%~dp0rust\target\debug\git-gui-rust.exe"
exit /b 0

:missing_cargo
echo Cargo was not found on PATH.
echo Install Rust from https://rustup.rs/ and reopen this terminal.
exit /b 1
