@echo off
rem Copilot session: 8a4f04e0-6200-41d7-9dce-1cf11c9649c5; title: Build and run scripts
setlocal

where cargo >nul 2>&1
if errorlevel 1 goto install_cargo
goto build

:install_cargo
echo Cargo was not found on PATH.
choice /C YN /N /M "Install Rust using the official rustup installer? [Y/N] "
if errorlevel 2 goto install_cancelled

set "RUSTUP_HOST="
if /I "%PROCESSOR_ARCHITECTURE%"=="ARM64" set "RUSTUP_HOST=aarch64-pc-windows-msvc"
if /I "%PROCESSOR_ARCHITECTURE%"=="AMD64" set "RUSTUP_HOST=x86_64-pc-windows-msvc"
if /I "%PROCESSOR_ARCHITECTURE%"=="x86" set "RUSTUP_HOST=i686-pc-windows-msvc"
if defined PROCESSOR_ARCHITEW6432 (
   if /I "%PROCESSOR_ARCHITEW6432%"=="ARM64" set "RUSTUP_HOST=aarch64-pc-windows-msvc"
   if /I "%PROCESSOR_ARCHITEW6432%"=="AMD64" set "RUSTUP_HOST=x86_64-pc-windows-msvc"
)
if not defined RUSTUP_HOST goto unsupported_architecture
where curl.exe >nul 2>&1
if errorlevel 1 goto missing_curl

set "RUSTUP_INIT=%TEMP%\rustup-init-%RANDOM%-%RANDOM%.exe"
curl.exe --fail --location --silent --show-error --output "%RUSTUP_INIT%" "https://static.rust-lang.org/rustup/dist/%RUSTUP_HOST%/rustup-init.exe"
if errorlevel 1 goto installer_download_failed

"%RUSTUP_INIT%" -y --default-toolchain stable --profile minimal
if errorlevel 1 goto installer_failed
del "%RUSTUP_INIT%" >nul 2>&1

if not defined CARGO_HOME set "CARGO_HOME=%USERPROFILE%\.cargo"
set "PATH=%CARGO_HOME%\bin;%PATH%"
where cargo >nul 2>&1
if errorlevel 1 goto cargo_not_on_path
goto build

:build
cargo build --manifest-path "%~dp0rust\Cargo.toml" --bin git-gui-rust %*
if errorlevel 1 exit /b 1

echo.
echo Built "%~dp0rust\target\debug\git-gui-rust.exe"
exit /b 0

:install_cancelled
echo Rust installation cancelled.
exit /b 1

:unsupported_architecture
echo Rust installation is not configured for this processor architecture.
exit /b 1

:missing_curl
echo curl.exe is required to download the official Rust installer.
exit /b 1

:installer_download_failed
echo Failed to download the official Rust installer.
if exist "%RUSTUP_INIT%" del "%RUSTUP_INIT%" >nul 2>&1
exit /b 1

:installer_failed
echo Rust installation failed.
if exist "%RUSTUP_INIT%" del "%RUSTUP_INIT%" >nul 2>&1
exit /b 1

:cargo_not_on_path
echo Rust installed, but Cargo was not found in "%CARGO_HOME%\bin".
exit /b 1
