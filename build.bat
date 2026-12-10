@echo off
rem Copilot session: 8a4f04e0-6200-41d7-9dce-1cf11c9649c5; title: Build and run scripts
setlocal

if not defined CARGO_HOME set "CARGO_HOME=%USERPROFILE%\.cargo"
where cargo >nul 2>&1
if not errorlevel 1 goto check_toolchain
if exist "%CARGO_HOME%\bin\cargo.exe" set "PATH=%CARGO_HOME%\bin;%PATH%"
where cargo >nul 2>&1
if errorlevel 1 goto install_cargo
goto check_toolchain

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

set "PATH=%CARGO_HOME%\bin;%PATH%"
where cargo >nul 2>&1
if errorlevel 1 goto cargo_not_on_path

:check_toolchain
set "RUST_HOST="
for /f "tokens=2" %%H in ('rustc -vV ^| findstr /b /c:"host:"') do set "RUST_HOST=%%H"
if not defined RUST_HOST goto rust_toolchain_error
if /I not "%RUST_HOST:~-5%"=="-msvc" goto build

set "VC_ARCH="
if /I "%RUST_HOST%"=="x86_64-pc-windows-msvc" set "VC_ARCH=amd64"
if /I "%RUST_HOST%"=="i686-pc-windows-msvc" set "VC_ARCH=x86"
if /I "%RUST_HOST%"=="aarch64-pc-windows-msvc" set "VC_ARCH=amd64_arm64"
if not defined VC_ARCH goto unsupported_msvc_host
call :configure_msvc
if not errorlevel 1 goto build

echo Microsoft C++ build tools and a Windows SDK are required for Rust's MSVC toolchain.
choice /C YN /N /M "Install Visual Studio 2022 Build Tools using winget? [Y/N] "
if errorlevel 2 goto msvc_install_cancelled
where winget.exe >nul 2>&1
if errorlevel 1 goto missing_winget

set "VC_COMPONENTS=--add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
if /I "%RUST_HOST%"=="aarch64-pc-windows-msvc" set "VC_COMPONENTS=%VC_COMPONENTS% --add Microsoft.VisualStudio.Component.VC.Tools.ARM64"
winget.exe install --id Microsoft.VisualStudio.2022.BuildTools --exact --source winget --accept-package-agreements --accept-source-agreements --override "--quiet --wait --norestart %VC_COMPONENTS%"
if errorlevel 1 goto msvc_install_failed
call :configure_msvc
if errorlevel 1 goto msvc_not_configured
goto build

:configure_msvc
set "VSWHERE=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
set "VS_PATH="
if not exist "%VSWHERE%" exit /b 1
for /f "usebackq delims=" %%I in (`"%VSWHERE%" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VS_PATH=%%I"
if not defined VS_PATH exit /b 1
if not exist "%VS_PATH%\VC\Auxiliary\Build\vcvarsall.bat" exit /b 1
call "%VS_PATH%\VC\Auxiliary\Build\vcvarsall.bat" %VC_ARCH% >nul
if errorlevel 1 exit /b 1
where link.exe >nul 2>&1
if errorlevel 1 exit /b 1
where rc.exe >nul 2>&1
if errorlevel 1 exit /b 1
exit /b 0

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

:rust_toolchain_error
echo Could not determine the Rust compiler host. Check that rustc is installed and configured.
exit /b 1

:unsupported_msvc_host
echo Unsupported Rust MSVC host: %RUST_HOST%
exit /b 1

:msvc_install_cancelled
echo C++ build tools installation cancelled.
exit /b 1

:missing_winget
echo winget is required for automatic installation. Install Visual Studio 2022 Build Tools with the C++ build tools workload and a Windows SDK.
exit /b 1

:msvc_install_failed
echo Visual Studio Build Tools installation failed. Check the installer output and retry after correcting the error.
exit /b 1

:msvc_not_configured
echo Visual Studio Build Tools were installed, but the C++ tools and Windows SDK could not be configured.
echo A restart may be required. Check the Visual Studio Installer for the C++ build tools workload and Windows SDK.
exit /b 1
